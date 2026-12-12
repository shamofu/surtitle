//! Desktop Duplication readback shared by the composition tests and the E2E observer.
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use windows::{
    Win32::{
        Foundation::{HMODULE, RECT},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::Interface,
};

pub(crate) struct DesktopCrop {
    duplication: IDXGIOutputDuplication,
    staging: ID3D11Texture2D,
    context: ID3D11DeviceContext,
    region: D3D11_BOX,
}

impl DesktopCrop {
    /// `rect` is in physical desktop coordinates and must fit on this output.
    pub(crate) fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        output: &IDXGIOutput1,
        rect: RECT,
    ) -> Result<Self> {
        let desc = unsafe { output.GetDesc() }?;
        let monitor = desc.DesktopCoordinates;
        ensure!(
            desc.AttachedToDesktop.as_bool() && desc.Rotation == DXGI_MODE_ROTATION_IDENTITY,
            "capture requires an attached, unrotated output"
        );
        ensure!(
            rect.left < rect.right
                && rect.top < rect.bottom
                && rect.left >= monitor.left
                && rect.top >= monitor.top
                && rect.right <= monitor.right
                && rect.bottom <= monitor.bottom,
            "client rectangle is not fully inside the target output"
        );
        let region = D3D11_BOX {
            left: (rect.left - monitor.left) as u32,
            top: (rect.top - monitor.top) as u32,
            front: 0,
            right: (rect.right - monitor.left) as u32,
            bottom: (rect.bottom - monitor.top) as u32,
            back: 1,
        };
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: region.right - region.left,
            Height: region.bottom - region.top,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let duplication = unsafe { output.DuplicateOutput(device) }.context("DuplicateOutput")?;
        let mut staging = None;
        unsafe { device.CreateTexture2D(&staging_desc, None, Some(&mut staging)) }?;
        Ok(Self {
            duplication,
            staging: staging.context("missing capture texture")?,
            context: context.clone(),
            region,
        })
    }

    pub(crate) fn next(
        &self,
        timeout_ms: u32,
        accept: impl FnOnce(&DXGI_OUTDUPL_FRAME_INFO) -> bool,
    ) -> Result<Option<RgbaImage>> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        match unsafe {
            self.duplication
                .AcquireNextFrame(timeout_ms, &mut info, &mut resource)
        } {
            Ok(()) => {}
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            Err(error) => return Err(error).context("AcquireNextFrame"),
        }
        let result = if accept(&info) {
            self.read_crop(resource).map(Some)
        } else {
            Ok(None)
        };
        unsafe { self.duplication.ReleaseFrame() }.context("ReleaseFrame")?;
        result
    }

    fn read_crop(&self, resource: Option<IDXGIResource>) -> Result<RgbaImage> {
        let texture: ID3D11Texture2D = resource.context("missing desktop texture")?.cast()?;
        let width = self.region.right - self.region.left;
        let height = self.region.bottom - self.region.top;
        let mut image = RgbaImage::new(width, height);
        // Only the client's region is copied to the CPU-readable staging texture.
        unsafe {
            self.context.CopySubresourceRegion(
                &self.staging,
                0,
                0,
                0,
                0,
                &texture,
                0,
                Some(&self.region),
            );
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for (y, row) in image.chunks_exact_mut(width as usize * 4).enumerate() {
                let src = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                std::ptr::copy_nonoverlapping(src, row.as_mut_ptr(), row.len());
            }
            self.context.Unmap(&self.staging, 0);
        }
        for pixel in image.pixels_mut() {
            pixel.0.swap(0, 2);
            // The desktop surface is opaque. Its fourth byte is not window alpha.
            pixel.0[3] = 255;
        }
        Ok(image)
    }
}

pub(crate) struct CaptureDevice {
    pub(crate) adapter: IDXGIAdapter1,
    pub(crate) device: ID3D11Device,
    pub(crate) device_context: ID3D11DeviceContext,
}

impl CaptureDevice {
    pub(crate) fn for_monitor(monitor: windows::Win32::Graphics::Gdi::HMONITOR) -> Result<Self> {
        // Desktop Duplication requires a device on the adapter driving the monitor.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let adapter = (0..)
                .map_while(|i| factory.EnumAdapters1(i).ok())
                .find(|adapter| {
                    (0..)
                        .map_while(|i| adapter.EnumOutputs(i).ok())
                        .any(|o| o.GetDesc().is_ok_and(|d| d.Monitor == monitor))
                })
                .context("no DXGI adapter for fixture monitor")?;
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            Ok(Self {
                adapter,
                device: device.context("missing capture device")?,
                device_context: context.context("missing capture context")?,
            })
        }
    }
}
