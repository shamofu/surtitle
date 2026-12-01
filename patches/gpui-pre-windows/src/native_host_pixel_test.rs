use super::*;
use std::{path::Path, process::Child};
use windows::{
    Win32::Foundation::{LPARAM, WPARAM},
    Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow},
    core::HSTRING,
};

struct Host(Child);

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct ObserverDpi(DPI_AWARENESS_CONTEXT);

impl Drop for ObserverDpi {
    fn drop(&mut self) {
        unsafe { SetThreadDpiAwarenessContext(self.0) };
    }
}

#[::core::prelude::v1::test]
#[ignore = "requires the native host, a real libmpv, FFmpeg and an interactive desktop"]
fn native_host_player_keeps_video_and_ui_markers_together() {
    let artifact_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../work/test-results/native-host-pixels")
        .join(std::process::id().to_string());
    std::fs::create_dir_all(&artifact_dir).unwrap();
    let clip = artifact_dir.join("centerline.mkv");
    assert!(
        Command::new(std::env::var_os("SURTITLE_TEST_FFMPEG").expect("FFmpeg executable"))
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=0x00cf00:s=160x90:r=24:d=45",
                "-vf",
                "format=bgr0,drawbox=x=78:y=0:w=4:h=ih:color=white:t=fill",
                "-c:v",
                "ffv1",
                "-y"
            ])
            .arg(&clip)
            .status()
            .unwrap()
            .success()
    );
    let log = File::create(artifact_dir.join("host.log")).unwrap();
    let mut host = Host(
        Command::new(std::env::var_os("SURTITLE_NATIVE_HOST").expect("native_host executable"))
            .arg(std::env::var_os("SURTITLE_RESOURCE_DIR").expect("native resource directory"))
            .arg(&clip)
            .arg("--composition-fixture")
            .stdout(Stdio::from(log.try_clone().unwrap()))
            .stderr(Stdio::from(log))
            .spawn()
            .unwrap(),
    );
    let title = HSTRING::from(format!("Surtitle composition fixture {}", host.0.id()));
    let _dpi = ObserverDpi(unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
    });
    let deadline = Instant::now() + Duration::from_secs(35);
    let hwnd = loop {
        if let Ok(hwnd) = unsafe { FindWindowW(None, &title) } {
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            if pid == host.0.id() && unsafe { IsWindowVisible(hwnd).as_bool() } {
                break hwnd;
            }
        }
        assert!(
            host.0.try_wait().unwrap().is_none() && Instant::now() < deadline,
            "native host did not open its window; see {}",
            artifact_dir.display()
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    // Keep the fixture's own client area unobscured during the bounded capture.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )
        .unwrap()
    };
    let devices = DirectXDevices::new().unwrap();
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let output: IDXGIOutput1 = (0..)
        .map_while(|i| unsafe { devices.adapter.EnumOutputs(i) }.ok())
        .find(|output| unsafe { output.GetDesc() }.is_ok_and(|desc| desc.Monitor == monitor))
        .expect("monitor hosting the test window must support desktop capture")
        .cast()
        .unwrap();
    measure(hwnd, &devices, &output, true, &artifact_dir);
    if std::env::var("SURTITLE_TEST_MOVE_MONITOR").as_deref() == Ok("1") {
        let other: IDXGIOutput1 = (0..)
            .map_while(|i| unsafe { devices.adapter.EnumOutputs(i) }.ok())
            .find(|o| {
                unsafe { o.GetDesc() }
                    .is_ok_and(|d| d.AttachedToDesktop.as_bool() && d.Monitor != monitor)
            })
            .expect("a second desktop output is required for the monitor transition")
            .cast()
            .unwrap();
        let desc = unsafe { other.GetDesc() }.unwrap();
        unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                desc.DesktopCoordinates.left + 40,
                desc.DesktopCoordinates.top + 40,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE,
            )
            .unwrap();
            DwmFlush().unwrap();
            assert_eq!(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                desc.Monitor
            );
        }
        measure(hwnd, &devices, &other, false, &artifact_dir);
    }
    unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap() };
    let shutdown = Instant::now() + Duration::from_secs(12);
    loop {
        if let Some(status) = host.0.try_wait().unwrap() {
            assert!(status.success(), "native host shutdown failed: {status}");
            break;
        }
        assert!(Instant::now() < shutdown, "timed out closing native player");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn measure(
    hwnd: HWND,
    devices: &DirectXDevices,
    output: &IDXGIOutput1,
    calibrate: bool,
    artifact_dir: &Path,
) {
    let deadline = Instant::now() + Duration::from_secs(18);
    let capture = OwnedCapture::new(devices, output, hwnd);
    let mut split_error = None;
    let mut samples = 0;
    let mut poses = BTreeSet::new();
    let mut green_sample = None;
    while Instant::now() < deadline && (samples < 24 || poses.len() < 6) {
        let Some(image) = capture.next(100) else {
            continue;
        };
        if !owned(&image) {
            assert_eq!(samples, 0, "fixture became obscured during capture");
            continue;
        }
        let mode = image.get_pixel(11, 8).0;
        if mode[0] > 240 && mode[1] < 12 {
            if (4..WIDTH - 4).any(|x| image.get_pixel(x, 60).0[..3].iter().all(|c| *c > 240)) {
                let error = center(&image, 60) - center(&image, 120);
                if error.abs() >= 30 {
                    split_error = Some(error);
                }
            }
        } else if mode[1] > 240 && mode[2] > 240 {
            assert!(
                !calibrate || split_error.is_some(),
                "fixture did not expose its known position error"
            );
            let x = assert_coherent(&image);
            let [r, g, b, _] = image.get_pixel((x - 24) as u32, 60).0;
            assert!(
                r <= 12 && g.abs_diff(207) <= 12 && b <= 12,
                "unexpected color for the decoded green patch: [{r}, {g}, {b}]"
            );
            green_sample = Some([r, g, b]);
            poses.insert(x);
            samples += 1;
        }
    }
    assert!(
        samples >= 24 && poses.len() >= 6,
        "insufficient native host frames: {samples}, poses={poses:?}, split={split_error:?}; see {}",
        artifact_dir.display()
    );
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    eprintln!(
        "native host DWM dpi={dpi} samples={samples}; coherent centers={poses:?}; positive control={split_error:?}px; decoded green RGB={green_sample:?}"
    );
}
