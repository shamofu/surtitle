//! The public libmpv D3D11 rendering API.

use super::super::video::Pixels;
use super::{Handle, Library};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{c_int, c_void},
    ptr,
    sync::{Arc, Condvar, Mutex, mpsc},
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            Dxgi::Common::*,
        },
    },
    core::Interface,
};

// Types and constants from the pinned include/mpv/render{,_d3d11}.h.
const API_TYPE: c_int = 1;
const ADVANCED_CONTROL: c_int = 10;
const SKIP_RENDERING: c_int = 13;
const D3D11_INIT_PARAMS: c_int = 21;
const D3D11_FBO: c_int = 22;
const RENDERER: c_int = 23;
const UPDATE_FRAME: u64 = 1;

pub(super) fn available(lib: &Library) -> Result<bool> {
    type Version = unsafe extern "C" fn() -> std::ffi::c_ulong;
    // SAFETY: the client API version query takes no arguments or handle.
    let version = unsafe { lib.get::<Version>(b"mpv_client_api_version\0")?() };
    Ok(version >> 16 == 2 && version & 0xffff >= 7)
}
#[repr(C)]
struct Param {
    kind: c_int,
    data: *mut c_void,
}
impl Param {
    fn new<T>(kind: c_int, value: &mut T) -> Self {
        Self {
            kind,
            data: ptr::from_mut(value).cast(),
        }
    }
    fn text(kind: c_int, value: &'static std::ffi::CStr) -> Self {
        Self {
            kind,
            data: value.as_ptr().cast_mut().cast(),
        }
    }
    const END: Self = Self {
        kind: 0,
        data: ptr::null_mut(),
    };
}

type ContextCreate = unsafe extern "C" fn(*mut Handle, Handle, *mut Param) -> c_int;
type Callback = unsafe extern "C" fn(*mut c_void);
struct Api {
    create: ContextCreate,
    set_callback: unsafe extern "C" fn(Handle, Option<Callback>, *mut c_void),
    update: unsafe extern "C" fn(Handle) -> u64,
    render: unsafe extern "C" fn(Handle, *mut Param) -> c_int,
    free: unsafe extern "C" fn(Handle),
}
impl Api {
    fn load(lib: &Library) -> Result<Self> {
        // SAFETY: these functions are part of the bundled client API 2.7.
        unsafe {
            Ok(Self {
                create: *lib.get(b"mpv_render_context_create\0")?,
                set_callback: *lib.get(b"mpv_render_context_set_update_callback\0")?,
                update: *lib.get(b"mpv_render_context_update\0")?,
                render: *lib.get(b"mpv_render_context_render\0")?,
                free: *lib.get(b"mpv_render_context_free\0")?,
            })
        }
    }
}

struct Publication<T> {
    epoch: u64,
    confirmed: bool,
    surface: Option<T>,
}
impl<T> Default for Publication<T> {
    fn default() -> Self {
        Self {
            epoch: 0,
            confirmed: false,
            surface: None,
        }
    }
}
impl<T> Publication<T> {
    fn confirm(&mut self) {
        self.confirmed = true;
    }
    fn retire(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.confirmed = false;
        self.surface = None;
    }
    fn complete(&mut self, epoch: u64, surface: T) -> Option<T> {
        if self.epoch == epoch && self.confirmed {
            self.surface.replace(surface)
        } else {
            None
        }
    }
}

#[derive(Default)]
struct State {
    published: Publication<Arc<Pixels>>,
    size: [u32; 2],
    wake: bool,
    stop: bool,
    recovery: Recovery,
    failure: Option<String>,
    #[cfg(all(test, feature = "e2e-test"))]
    simulate_removal: bool,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Recovery {
    #[default]
    Healthy,
    Detach,
    WaitingForDetach,
    Recreate,
    Attach,
}
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    ready: Arc<tokio::sync::Notify>,
}
impl Shared {
    fn wake(&self) {
        self.state.lock().unwrap().wake = true;
        self.changed.notify_one();
    }
}
unsafe extern "C" fn wake(ctx: *mut c_void) {
    // SAFETY: the worker keeps its Arc alive until it unregisters the callback.
    unsafe { &*ctx.cast::<Shared>() }.wake();
}

// Pick the smallest monitor subdivision that covers the viewport. This
// bounds readback and upload costs without reallocating on every animation tick.
fn backing_size(mut size: [u32; 2], viewport: [u32; 2]) -> [u32; 2] {
    while size[0] / 2 >= viewport[0].max(1) && size[1] / 2 >= viewport[1].max(1) {
        size = size.map(|length| length / 2);
    }
    size
}

pub(super) struct Host {
    monitor: [u32; 2],
    shared: Arc<Shared>,
    stopped: mpsc::Receiver<()>,
}
impl Host {
    pub(super) fn start(handle: Handle, lib: Arc<Library>, size: [u32; 2]) -> Result<Self> {
        let api = Api::load(&lib)?;
        let runtime = tokio::runtime::Handle::try_current().context("missing playback runtime")?;
        let shared = Arc::<Shared>::default();
        shared.state.lock().unwrap().size = size;
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (stopped_tx, stopped) = mpsc::channel();
        let worker = shared.clone();
        // The core handle remains alive until Drop joins this worker. Only its
        // dedicated worker uses the render context and its D3D immediate context.
        let handle = handle.expose_provenance();
        runtime.spawn_blocking(move || {
            let mut started = Some(started_tx);
            if let Err(error) = run(
                ptr::with_exposed_provenance_mut(handle),
                &api,
                &worker,
                &mut started,
            ) {
                if let Some(started) = started {
                    let _ = started.send(Err(error));
                } else {
                    let mut state = worker.state.lock().unwrap();
                    state.published.retire();
                    state.failure = Some(format!("Video renderer failed: {error:#}"));
                }
            }
            drop(lib);
            let _ = stopped_tx.send(());
        });
        started_rx
            .recv()
            .context("video renderer exited during startup")??;
        Ok(Self {
            monitor: size,
            shared,
            stopped,
        })
    }
    pub(super) fn retire(&self) {
        let mut state = self.shared.state.lock().unwrap();
        state.published.retire();
        state.wake = true;
        self.shared.changed.notify_one();
    }
    pub(super) fn media_boundary(&self) {
        let mut state = self.shared.state.lock().unwrap();
        // loadfile/stop already retired their source before calling mpv. Do
        // not discard a new paused frame received while its GUI events waited.
        if state.published.confirmed {
            state.published.retire();
            state.wake = true;
            self.shared.changed.notify_one();
        }
    }
    pub(super) fn confirm(&self) {
        let mut state = self.shared.state.lock().unwrap();
        if state.recovery == Recovery::Healthy && !state.published.confirmed {
            state.published.confirm();
            state.wake = true;
            self.shared.changed.notify_one();
        }
    }
    pub(super) fn ready(&self) -> Arc<tokio::sync::Notify> {
        self.shared.ready.clone()
    }
    pub(super) fn resize(&self, viewport: [u32; 2]) {
        let size = backing_size(self.monitor, viewport);
        let mut state = self.shared.state.lock().unwrap();
        if state.size != size {
            state.size = size;
            state.wake = true;
            self.shared.changed.notify_one();
        }
    }
    pub(super) fn surface(&self) -> Option<Arc<Pixels>> {
        self.shared.state.lock().unwrap().published.surface.clone()
    }
    pub(super) fn recovery(&self) -> Recovery {
        self.shared.state.lock().unwrap().recovery
    }
    pub(super) fn advance(&self, recovery: Recovery) {
        let mut state = self.shared.state.lock().unwrap();
        state.recovery = recovery;
        state.wake = true;
        self.shared.changed.notify_one();
    }
    pub(super) fn fail(&self, error: String) {
        let mut state = self.shared.state.lock().unwrap();
        state.failure = Some(error);
        state.stop = true;
        state.published.retire();
        self.shared.changed.notify_one();
    }
    #[cfg(all(test, feature = "e2e-test"))]
    pub(super) fn simulate_device_removal(&self) {
        self.shared.state.lock().unwrap().simulate_removal = true;
        self.shared.wake();
    }
    pub(super) fn take_failure(&self) -> Option<String> {
        self.shared.state.lock().unwrap().failure.take()
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().stop = true;
        self.shared.changed.notify_one();
        let _ = self.stopped.recv();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DriverMode {
    Auto,
    Hardware,
    Warp,
}

impl DriverMode {
    pub(super) fn current() -> Self {
        if !cfg!(feature = "e2e-test") {
            return Self::Auto;
        }
        Self::for_test(std::env::var("SURTITLE_E2E_REAL_RENDERER").as_deref().ok())
    }

    fn for_test(setting: Option<&str>) -> Self {
        match setting {
            Some("1") => Self::Hardware,
            Some("auto") => Self::Auto,
            _ => Self::Warp,
        }
    }

    fn create<T>(self, create_device: impl Fn(D3D_DRIVER_TYPE) -> Result<T>) -> Result<T> {
        match self {
            Self::Warp => create_device(D3D_DRIVER_TYPE_WARP),
            Self::Hardware => create_device(D3D_DRIVER_TYPE_HARDWARE)
                .context("SURTITLE_E2E_REAL_RENDERER=1 requires a hardware D3D11 device"),
            Self::Auto => create_device(D3D_DRIVER_TYPE_HARDWARE)
                .or_else(|_| create_device(D3D_DRIVER_TYPE_WARP)),
        }
    }
}

struct Renderer<'a> {
    api: &'a Api,
    ctx: Handle,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}
impl<'a> Renderer<'a> {
    fn new(handle: Handle, api: &'a Api, shared: &Arc<Shared>) -> Result<Self> {
        // SAFETY: all out parameters are initialized; device and render context
        // are created, used and released on this worker.
        unsafe {
            let create_device = |driver| {
                let mut device = None;
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )?;
                device.context("D3D11CreateDevice returned no device")
            };
            let mode = DriverMode::current();
            let device = mode.create(create_device)?;
            #[cfg(feature = "e2e-test")]
            if mode == DriverMode::Hardware {
                use windows::Win32::Graphics::Dxgi::{
                    DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIDevice,
                };
                let adapter: IDXGIAdapter1 = device.cast::<IDXGIDevice>()?.GetAdapter()?.cast()?;
                let desc = adapter.GetDesc1()?;
                ensure!(
                    desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0,
                    "SURTITLE_E2E_REAL_RENDERER=1 selected a software adapter"
                );
                let name = String::from_utf16_lossy(&desc.Description);
                eprintln!("D3D11 hardware adapter: {}", name.trim_end_matches('\0'));
            }
            let context = device.GetImmediateContext()?;
            // mpv_d3d11_init_params contains a single ID3D11Device* field.
            let mut device_ptr = device.as_raw();
            let mut advanced: c_int = 1;
            let mut params = [
                Param::text(API_TYPE, c"d3d11"),
                Param::new(D3D11_INIT_PARAMS, &mut device_ptr),
                Param::text(RENDERER, c"gpu-next"),
                Param::new(ADVANCED_CONTROL, &mut advanced),
                Param::END,
            ];
            let mut ctx = ptr::null_mut();
            let result = (api.create)(&mut ctx, handle, params.as_mut_ptr());
            ensure!(
                result >= 0 && !ctx.is_null(),
                "mpv D3D11 gpu-next render context: {result}"
            );
            (api.set_callback)(ctx, Some(wake), Arc::as_ptr(shared).cast_mut().cast());
            Ok(Self {
                api,
                ctx,
                device,
                context,
            })
        }
    }
    fn target(&self, [width, height]: [u32; 2]) -> Result<Target> {
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            ..Default::default()
        };
        let (mut color, mut staging) = (None, None);
        unsafe {
            self.device.CreateTexture2D(&desc, None, Some(&mut color))?;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            self.device
                .CreateTexture2D(&desc, None, Some(&mut staging))?;
        }
        Ok(Target {
            color: color.context("missing video render target")?,
            staging: staging.context("missing video readback texture")?,
            size: [width, height],
        })
    }

    fn draw(&self, target: Option<&Target>) -> Result<()> {
        // mpv_d3d11_fbo contains one ID3D11Texture2D* kept alive until render returns.
        unsafe {
            let texture = target.map(|t| &t.color);
            let mut texture_ptr = texture.map_or(ptr::null_mut(), Interface::as_raw);
            let mut skip: c_int = 1;
            let param = if texture.is_some() {
                Param::new(D3D11_FBO, &mut texture_ptr)
            } else {
                Param::new(SKIP_RENDERING, &mut skip)
            };
            let mut params = [param, Param::END];
            let result = (self.api.render)(self.ctx, params.as_mut_ptr());
            ensure!(result >= 0, "mpv_render_context_render failed ({result})");
        }
        Ok(())
    }
}

struct Target {
    color: ID3D11Texture2D,
    staging: ID3D11Texture2D,
    size: [u32; 2],
}

impl Target {
    fn read(&self, context: &ID3D11DeviceContext, mut bytes: Vec<u8>) -> Result<Pixels> {
        let [width, height] = self.size;
        let row = width as usize * 4;
        bytes.clear();
        bytes.reserve(row * height as usize);
        // Only this worker uses the immediate context. Never publish mapped
        // memory: GPUI can paint a frame while the next one is being decoded.
        unsafe {
            context.CopyResource(&self.staging, &self.color);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let src = mapped.pData.cast::<u8>();
            let pitch = mapped.RowPitch as usize;
            if pitch == row {
                bytes.extend_from_slice(std::slice::from_raw_parts(src, row * height as usize));
            } else {
                for y in 0..height as usize {
                    bytes.extend_from_slice(std::slice::from_raw_parts(src.add(y * pitch), row));
                }
            }
            context.Unmap(&self.staging, 0);
        }
        Ok(Pixels {
            size: self.size,
            bytes,
        })
    }
}

impl Drop for Renderer<'_> {
    fn drop(&mut self) {
        // SAFETY: unregister synchronizes with any in-flight callback in mpv.
        // The core and callback state both outlive this render context.
        unsafe {
            (self.api.set_callback)(self.ctx, None, ptr::null_mut());
            (self.api.free)(self.ctx);
        }
    }
}

fn run(
    handle: Handle,
    api: &Api,
    shared: &Arc<Shared>,
    started: &mut Option<mpsc::SyncSender<Result<()>>>,
) -> Result<()> {
    let mut renderer = Renderer::new(handle, api, shared)?;
    if let Some(tx) = started.take() {
        let _ = tx.send(Ok(()));
    }
    let mut target: Option<Target> = None;
    let mut spare = Vec::new();
    let mut published = None;
    let mut frame_epoch = None;
    loop {
        let (epoch, confirmed, recovery, size) = {
            let state = shared.state.lock().unwrap();
            let mut s = shared
                .changed
                .wait_while(state, |s| !s.stop && !s.wake)
                .unwrap();
            if s.stop {
                return Ok(());
            }
            s.wake = false;
            #[cfg(all(test, feature = "e2e-test"))]
            if std::mem::take(&mut s.simulate_removal) {
                s.published.retire();
                s.recovery = Recovery::Detach;
            }
            (s.published.epoch, s.published.confirmed, s.recovery, s.size)
        };
        if recovery == Recovery::Recreate {
            target = None;
            published = None;
            frame_epoch = None;
            drop(renderer);
            renderer = Renderer::new(handle, api, shared)
                .context("recreating removed D3D11 video device")?;
            shared.state.lock().unwrap().recovery = Recovery::Attach;
            continue;
        }
        // SAFETY: the update callback merely wakes this worker, which drains
        // decoder allocation work even without a visible/confirmed surface.
        let update = unsafe { (api.update)(renderer.ctx) };
        if update & UPDATE_FRAME != 0 {
            frame_epoch = Some(epoch);
        }
        // A redraw on a newly created context succeeds with an empty image.
        // Wait until this context has received its first real frame update.
        if frame_epoch != Some(epoch) {
            continue;
        }
        if update & UPDATE_FRAME == 0 && (!confirmed || published == Some((epoch, size))) {
            continue;
        }
        let result = (|| -> Result<()> {
            if !confirmed {
                return renderer.draw(None);
            }
            let target = match &target {
                Some(t) if t.size == size => t,
                _ => target.insert(renderer.target(size)?),
            };
            renderer.draw(Some(target))?;
            let frame = target.read(&renderer.context, std::mem::take(&mut spare))?;
            let previous = shared
                .state
                .lock()
                .unwrap()
                .published
                .complete(epoch, Arc::new(frame));
            if let Some(previous) = previous.and_then(Arc::into_inner) {
                spare = previous.bytes;
            }
            published = Some((epoch, size));
            shared.ready.notify_one();
            Ok(())
        })();
        if let Err(error) = result {
            if unsafe { renderer.device.GetDeviceRemovedReason() }.is_ok() {
                return Err(error);
            }
            let mut state = shared.state.lock().unwrap();
            state.published.retire();
            state.recovery = Recovery::Detach;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_automatic_rendering_can_fall_back_to_warp() {
        let no_gpu = |driver| {
            ensure!(driver != D3D_DRIVER_TYPE_HARDWARE, "no hardware adapter");
            Ok(driver)
        };
        let hardware = DriverMode::for_test(Some("1"));
        assert_eq!(hardware.create(Ok).unwrap(), D3D_DRIVER_TYPE_HARDWARE);
        assert!(hardware.create(no_gpu).is_err());
        let automatic = DriverMode::for_test(Some("auto"));
        assert_eq!(automatic.create(Ok).unwrap(), D3D_DRIVER_TYPE_HARDWARE);
        assert_eq!(automatic.create(no_gpu).unwrap(), D3D_DRIVER_TYPE_WARP);
        assert_eq!(
            DriverMode::for_test(None).create(Ok).unwrap(),
            D3D_DRIVER_TYPE_WARP
        );
    }

    #[test]
    fn backing_covers_the_viewport_and_is_stable_during_small_resizes() {
        let monitor = [3840, 2160];
        assert_eq!(backing_size(monitor, [320, 180]), [480, 270]);
        for width in 1000..=1800 {
            assert_eq!(backing_size(monitor, [width, 720]), [1920, 1080]);
        }
        assert_eq!(backing_size(monitor, [700, 1400]), monitor);
        assert_eq!(backing_size(monitor, [4000, 3000]), monitor);
    }

    #[test]
    fn late_success_cannot_publish_into_a_replacement_media_epoch() {
        let mut state = Publication::<u32>::default();
        let old = state.epoch;
        state.confirm();
        state.retire();
        state.confirm();
        state.complete(old, 10);
        assert!(state.surface.is_none());
        state.complete(state.epoch, 20);
        assert_eq!(state.surface, Some(20));
        state.retire();
        state.complete(state.epoch, 30);
        assert!(state.surface.is_none());
    }
}
