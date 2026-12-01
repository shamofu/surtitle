//! The public libmpv D3D11 rendering API.

use super::{Handle, Library};
use anyhow::{Context, Result, ensure};
use gpui_windows::CompositionSwapChain;
use std::{
    ffi::{c_int, c_void},
    ptr,
    sync::{Arc, Condvar, Mutex, mpsc},
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            Dxgi::{Common::*, *},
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
    fn complete(&mut self, epoch: u64, surface: T) {
        if self.epoch == epoch && self.confirmed {
            self.surface = Some(surface);
        }
    }
}

#[derive(Default)]
struct State {
    published: Publication<CompositionSwapChain>,
    wake: bool,
    stop: bool,
    recovery: Recovery,
    failure: Option<String>,
    #[cfg(test)]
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

pub(super) struct Host {
    shared: Arc<Shared>,
    stopped: mpsc::Receiver<()>,
}
impl Host {
    pub(super) fn start(handle: Handle, lib: Arc<Library>, size: [u32; 2]) -> Result<Self> {
        let api = Api::load(&lib)?;
        let runtime = tokio::runtime::Handle::try_current().context("missing playback runtime")?;
        let shared = Arc::<Shared>::default();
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
                &lib,
                &worker,
                size,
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
            let _ = stopped_tx.send(());
        });
        started_rx
            .recv()
            .context("video renderer exited during startup")??;
        Ok(Self { shared, stopped })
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
    pub(super) fn surface(&self) -> Option<CompositionSwapChain> {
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
    #[cfg(test)]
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

struct Renderer<'a> {
    api: &'a Api,
    ctx: Handle,
    device: ID3D11Device,
    factory: IDXGIFactory2,
}
impl<'a> Renderer<'a> {
    fn new(handle: Handle, api: &'a Api, shared: &Arc<Shared>) -> Result<Self> {
        #[cfg(feature = "e2e-test")]
        let warp = std::env::var("SURTITLE_E2E_REAL_RENDERER").as_deref() != Ok("1");
        #[cfg(not(feature = "e2e-test"))]
        let warp = false;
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
            let device = if warp {
                create_device(D3D_DRIVER_TYPE_WARP)?
            } else {
                create_device(D3D_DRIVER_TYPE_HARDWARE)
                    .or_else(|_| create_device(D3D_DRIVER_TYPE_WARP))?
            };
            let dxgi: IDXGIDevice = device.cast()?;
            let factory = dxgi.GetAdapter()?.GetParent()?;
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
                factory,
            })
        }
    }
    fn chain(&self, [width, height]: [u32; 2]) -> Result<IDXGISwapChain1> {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        // SAFETY: this device belongs to this factory's adapter.
        Ok(unsafe {
            self.factory
                .CreateSwapChainForComposition(&self.device, &desc, None)?
        })
    }
    fn draw(&self, target: Option<&IDXGISwapChain1>) -> Result<()> {
        // SAFETY: mpv_d3d11_fbo contains one ID3D11Texture2D* kept alive
        // until render returns. Only this worker touches the immediate context.
        unsafe {
            let texture: Option<ID3D11Texture2D> = target.map(|c| c.GetBuffer(0)).transpose()?;
            let mut texture_ptr = texture.as_ref().map_or(ptr::null_mut(), Interface::as_raw);
            let mut skip: c_int = 1;
            let param = if texture.is_some() {
                Param::new(D3D11_FBO, &mut texture_ptr)
            } else {
                Param::new(SKIP_RENDERING, &mut skip)
            };
            let mut params = [param, Param::END];
            let result = (self.api.render)(self.ctx, params.as_mut_ptr());
            ensure!(result >= 0, "mpv_render_context_render failed ({result})");
            if let Some(target) = target {
                target.Present(1, DXGI_PRESENT(0)).ok()?;
            }
        }
        Ok(())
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
    lib: &Arc<Library>,
    shared: &Arc<Shared>,
    size: [u32; 2],
    started: &mut Option<mpsc::SyncSender<Result<()>>>,
) -> Result<()> {
    let mut renderer = Renderer::new(handle, api, shared)?;
    if let Some(tx) = started.take() {
        let _ = tx.send(Ok(()));
    }
    let mut target: Option<(u64, IDXGISwapChain1)> = None;
    let mut frame_epoch = None;
    loop {
        let (epoch, confirmed, recovery) = {
            let state = shared.state.lock().unwrap();
            let mut s = shared
                .changed
                .wait_while(state, |s| !s.stop && !s.wake)
                .unwrap();
            if s.stop {
                return Ok(());
            }
            s.wake = false;
            #[cfg(test)]
            if std::mem::take(&mut s.simulate_removal) {
                s.published.retire();
                s.recovery = Recovery::Detach;
            }
            (s.published.epoch, s.published.confirmed, s.recovery)
        };
        if recovery == Recovery::Recreate {
            target = None;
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
        let needs_target = confirmed && target.as_ref().is_none_or(|(id, _)| *id != epoch);
        if update & UPDATE_FRAME == 0 && !needs_target {
            continue;
        }
        let result = (|| -> Result<()> {
            if needs_target {
                target = Some((epoch, renderer.chain(size)?));
            }
            let current = target.as_ref().filter(|(id, _)| confirmed && *id == epoch);
            renderer.draw(current.map(|(_, chain)| chain))?;
            if needs_target && let Some((_, chain)) = current {
                // SAFETY: clone transfers precisely one owned reference.
                let surface = unsafe {
                    CompositionSwapChain::from_owned_raw(
                        chain.clone().into_raw(),
                        lib.clone(),
                        size,
                    )?
                };
                shared
                    .state
                    .lock()
                    .unwrap()
                    .published
                    .complete(epoch, surface);
            }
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
