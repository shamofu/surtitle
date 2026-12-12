use crate::desktop_crop::{CaptureDevice, DesktopCrop};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::OsString,
    os::windows::{
        ffi::OsStringExt,
        io::{FromRawHandle, OwnedHandle},
    },
    path::Path,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::{
            Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmFlush, DwmGetWindowAttribute},
            Dxgi::IDXGIOutput1,
            Gdi::{ClientToScreen, MONITOR_DEFAULTTONULL, MonitorFromWindow},
        },
        System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, PWSTR},
};

fn fixture_process(pid: u32, expected: &Path) -> Result<OwnedHandle> {
    ensure!(
        expected.is_absolute()
            && expected
                .file_name()
                .is_some_and(|n| n == "surtitle-ui-test.exe"),
        "capture requires the UI E2E fixture executable"
    );
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }?;
    let owner = unsafe { OwnedHandle::from_raw_handle(process.0) };
    let mut buffer = vec![0; 32768];
    let mut len = buffer.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    }?;
    let actual = OsString::from_wide(&buffer[..len as usize]);
    ensure!(
        std::fs::canonicalize(actual)? == std::fs::canonicalize(expected)?,
        "window process does not match the isolated fixture"
    );
    Ok(owner)
}

fn fixture_client(hwnd: HWND, pid: u32) -> Result<RECT> {
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) };
    ensure!(
        owner == pid
            && unsafe {
                IsWindowVisible(hwnd).as_bool()
                    && !IsIconic(hwnd).as_bool()
                    && GetForegroundWindow() == hwnd
            },
        "fixture is not the visible foreground window"
    );
    let mut title = [0; 32];
    let title_len = unsafe { GetWindowTextW(hwnd, &mut title) } as usize;
    ensure!(
        title[..title_len]
            .iter()
            .copied()
            .eq("Surtitle".encode_utf16()),
        "refusing to capture a window other than the fixture main window"
    );
    let mut rect = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rect) }?;
    let mut origin = POINT::default();
    unsafe { ClientToScreen(hwnd, &mut origin).ok() }?;
    let width = rect.right;
    let height = rect.bottom;
    ensure!(
        (1..=8192).contains(&width) && (1..=8192).contains(&height),
        "invalid fixture client size"
    );
    Ok(RECT {
        left: origin.x,
        top: origin.y,
        right: origin.x + width,
        bottom: origin.y + height,
    })
}

// GPUI Fast gives a popup separate visual and input windows. Raising the
// main window above them would change the very pixels we want to capture.
fn fixture_popup(window: HWND, main: HWND, pid: u32) -> bool {
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut owner)) };
    if owner != pid || unsafe { GetAncestor(window, GA_ROOTOWNER) } != main {
        return false;
    }
    let mut class = [0; 64];
    let len = unsafe { GetClassNameW(window, &mut class) } as usize;
    ["GpuiFast::Popup", "GpuiFast::PopupInput"]
        .iter()
        .any(|name| class[..len].iter().copied().eq(name.encode_utf16()))
}

fn visible_client(hwnd: HWND, pid: u32) -> Result<RECT> {
    let rect = fixture_client(hwnd, pid)?;

    // Reject even a small overlay in the middle of the crop. A foreground HWND
    // or corner hit-test alone doesn't exclude an unrelated topmost window.
    let mut above = unsafe { GetTopWindow(None) }?;
    for _ in 0..4096 {
        if above == hwnd {
            break;
        }
        if unsafe { IsWindowVisible(above).as_bool() && !IsIconic(above).as_bool() }
            && !fixture_popup(above, hwnd, pid)
        {
            let mut bounds = RECT::default();
            // GetWindowRect can include an invisible resize border. DWM's
            // physical frame bounds describe the visible window on this output.
            let frame = unsafe {
                DwmGetWindowAttribute(
                    above,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    (&raw mut bounds).cast(),
                    size_of::<RECT>() as u32,
                )
            };
            if frame.is_err() || bounds.left >= bounds.right || bounds.top >= bounds.bottom {
                unsafe { GetWindowRect(above, &mut bounds) }?;
            }
            if bounds.left < rect.right
                && bounds.right > rect.left
                && bounds.top < rect.bottom
                && bounds.bottom > rect.top
                && bounds.left < bounds.right
                && bounds.top < bounds.bottom
            {
                let mut cloaked = 0u32;
                unsafe {
                    DwmGetWindowAttribute(
                        above,
                        DWMWA_CLOAKED,
                        (&raw mut cloaked).cast(),
                        size_of::<u32>() as u32,
                    )
                }?;
                ensure!(
                    cloaked != 0,
                    "another visible window overlaps fixture pixels at ({}, {})..({}, {})",
                    bounds.left.max(rect.left) - rect.left,
                    bounds.top.max(rect.top) - rect.top,
                    bounds.right.min(rect.right) - rect.left,
                    bounds.bottom.min(rect.bottom) - rect.top,
                );
            }
        }
        above = unsafe { GetWindow(above, GW_HWNDNEXT) }
            .context("fixture not found in window z-order")?;
    }
    ensure!(above == hwnd, "could not establish fixture z-order");
    for x in [rect.left, rect.right - 1] {
        for y in [rect.top, rect.bottom - 1] {
            let hit = unsafe { WindowFromPhysicalPoint(POINT { x, y }) };
            ensure!(
                unsafe { GetAncestor(hit, GA_ROOT) } == hwnd || fixture_popup(hit, hwnd, pid),
                "fixture does not cover its corner ({}, {})",
                x - rect.left,
                y - rect.top
            );
        }
    }
    Ok(rect)
}

struct TopmostGuard {
    hwnd: HWND,
    pid: u32,
}

impl TopmostGuard {
    fn raise_if_needed(hwnd: HWND, pid: u32) -> Result<Option<Self>> {
        // A hung but unobscured fixture can be observed without posting it a message.
        if Self::is_topmost(hwnd) {
            return Ok(None);
        }
        let Err(obstruction) = visible_client(hwnd, pid) else {
            return Ok(None);
        };
        fixture_client(hwnd, pid)?;
        let guard = Self { hwnd, pid };
        guard.set_band(HWND_TOPMOST)?;
        let deadline = Instant::now() + Duration::from_millis(750);
        while !Self::is_topmost(hwnd) {
            ensure!(
                Instant::now() < deadline,
                "fixture did not process the asynchronous topmost request after: {obstruction:#}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(Some(guard))
    }

    fn is_topmost(hwnd: HWND) -> bool {
        unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
    }

    fn set_band(&self, band: HWND) -> Result<()> {
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(self.hwnd, Some(&mut owner)) };
        ensure!(owner == self.pid, "fixture window ownership changed");
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(band),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE
                    | SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOOWNERZORDER
                    | SWP_NOSENDCHANGING
                    | SWP_ASYNCWINDOWPOS,
            )
        }
        .context("requesting fixture z-order change")
    }
}

impl Drop for TopmostGuard {
    fn drop(&mut self) {
        // Queue restoration even if the target was hung during the raise. Both
        // requests then arrive in order when it starts pumping messages again.
        if let Err(error) = self.set_band(HWND_NOTOPMOST) {
            eprintln!("Could not restore the fixture's previous z-order band: {error:#}");
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while Self::is_topmost(self.hwnd) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if Self::is_topmost(self.hwnd) {
            eprintln!("Fixture z-order restoration is still queued.");
        }
    }
}

pub(super) fn run() -> Result<()> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let [handle, pid, expected, output_path] = args.as_slice() else {
        anyhow::bail!("expected decimal HWND, PID, fixture exe and output PNG");
    };
    let hwnd = HWND(handle.to_str().context("invalid HWND")?.parse::<usize>()? as *mut _);
    let pid = pid.to_str().context("invalid PID")?.parse()?;
    let _process = fixture_process(pid, Path::new(expected))?;
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    ensure!(
        !previous.0.is_null(),
        "could not set physical-coordinate DPI awareness"
    );

    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
    let devices = CaptureDevice::for_monitor(monitor)?;
    let output: IDXGIOutput1 = (0..)
        .map_while(|index| unsafe { devices.adapter.EnumOutputs(index) }.ok())
        .find(|output| unsafe { output.GetDesc() }.is_ok_and(|desc| desc.Monitor == monitor))
        .context("fixture monitor is unavailable on the capture adapter")?
        .cast()?;
    let topmost = TopmostGuard::raise_if_needed(hwnd, pid)?;
    unsafe { DwmFlush() }?;
    let rect = visible_client(hwnd, pid)?;
    let capture = DesktopCrop::new(&devices.device, &devices.device_context, &output, rect)?;
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut last_uniform = None;
    let mut presented = 0;
    while Instant::now() < deadline {
        ensure!(
            visible_client(hwnd, pid)? == rect,
            "fixture moved before capture"
        );
        // LastPresentTime is zero when DXGI only reports a pointer update.
        if let Some(image) = capture.next(100, |info| info.LastPresentTime != 0)? {
            ensure!(
                visible_client(hwnd, pid)? == rect,
                "fixture moved during capture"
            );
            presented += 1;
            if has_visible_detail(&image) {
                drop(topmost);
                return image
                    .save_with_format(output_path, image::ImageFormat::Png)
                    .context("saving fixture client PNG");
            }
            last_uniform = Some(image);
        }
    }
    drop(topmost);
    let image = last_uniform.context("no presented desktop frame before the capture deadline")?;
    let [r, g, b, _] = image.get_pixel(0, 0).0;
    image
        .save_with_format(output_path, image::ImageFormat::Png)
        .context("saving the last uniform fixture frame")?;
    anyhow::bail!(
        "all {presented} presented frames had a uniform fixture client; saved the last frame (RGB {r}, {g}, {b})"
    )
}

fn has_visible_detail(image: &image::RgbaImage) -> bool {
    let first = image.get_pixel(0, 0);
    image.pixels().any(|pixel| pixel.0[..3] != first.0[..3])
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn uniform_frames_wait_for_visible_rgb_detail() {
        let mut image = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 255]));
        assert!(!has_visible_detail(&image));
        image.put_pixel(13, 15, Rgba([0, 0, 0, 0]));
        assert!(!has_visible_detail(&image));
        image.put_pixel(13, 15, Rgba([0, 10, 0, 255]));
        assert!(has_visible_detail(&image));
    }
}
