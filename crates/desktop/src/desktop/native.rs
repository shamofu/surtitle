//! Window subclasses for accessibility cleanup and main-window drag snapping.
//! Keep GPUI's window procedure and window user data intact.
use super::geometry::{Environment, Insets, PhysicalPosition, PhysicalSize, plan};
use super::snapping;
use std::cell::Cell;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect},
    },
    UI::{
        Accessibility::UiaReturnRawElementProvider,
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, GetCapture, ReleaseCapture, VK_LBUTTON, VK_RBUTTON,
        },
        Shell::{DefSubclassProc, GetWindowSubclass, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            DefWindowProcW, GetClientRect, GetCursorPos, GetSystemMetrics, GetWindowRect,
            HTCAPTION, IsIconic, IsZoomed, MINMAXINFO, SM_CXDRAG, SM_CYDRAG, SM_SWAPBUTTON,
            WM_CANCELMODE, WM_CAPTURECHANGED, WM_DESTROY, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE,
            WM_GETMINMAXINFO, WM_GETOBJECT, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOVING, WM_NCDESTROY,
            WM_NCLBUTTONDOWN,
        },
    },
};

const SUBCLASS_ID: usize = 0x5355_5254;

struct DragState {
    // DWM updates may trail the current drag rectangle. Cache resize borders
    // within one DPI so animation/compositor latency cannot move the snap edge.
    measured: Cell<Option<(u32, Insets)>>,
    // Cache the normal non-client frame size (`outer - client`) per DPI so
    // WM_GETMINMAXINFO stays accurate if queried while minimized or maximized.
    normal_frame: Cell<Option<(u32, PhysicalSize<u32>)>>,
    drag: Cell<Option<snapping::Drag>>,
    pointer_drag: Cell<bool>,
    caption_press: Cell<Option<CaptionPress>>,
}

#[derive(Clone, Copy)]
struct CaptionPress {
    origin: PhysicalPosition<i32>,
    tolerance: PhysicalSize<u32>,
}

impl CaptionPress {
    fn moved(self, point: PhysicalPosition<i32>) -> bool {
        self.origin.x.abs_diff(point.x) > self.tolerance.width
            || self.origin.y.abs_diff(point.y) > self.tolerance.height
    }
}

// Only live client-area presses routed through the title bar by GPUI can arm
// this gesture. Native caption buttons, modal scrims and UIA Invoke bypass it.
pub(super) fn arm_caption_drag(hwnd: HWND, origin: PhysicalPosition<i32>) {
    let mut data = 0;
    unsafe {
        if GetCapture() != hwnd
            || GetWindowSubclass(hwnd, Some(window_proc), SUBCLASS_ID, &mut data) == 0
        {
            return;
        }
        let dpi = GetDpiForWindow(hwnd);
        let tolerance = PhysicalSize::new(
            GetSystemMetricsForDpi(SM_CXDRAG, dpi).unsigned_abs(),
            GetSystemMetricsForDpi(SM_CYDRAG, dpi).unsigned_abs(),
        );
        // The subclass owns this allocation until WM_NCDESTROY on this thread.
        let state = &*(data as *const DragState);
        state
            .caption_press
            .set(Some(CaptionPress { origin, tolerance }));
    }
}

// GPUI opens the clipboard only once. Give clipboard listeners time to finish
// before dispatching the action, especially Cut, which deletes even on failure.
pub(super) fn clipboard_ready(hwnd: HWND) -> bool {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::{
        Foundation::{ERROR_ACCESS_DENIED, GetLastError},
        System::DataExchange::{CloseClipboard, OpenClipboard},
    };

    let deadline = Instant::now() + Duration::from_millis(24);
    loop {
        if unsafe { OpenClipboard(hwnd) } != 0 {
            // Leave ownership and all formats intact for GPUI's operation.
            return unsafe { CloseClipboard() } != 0;
        }
        if unsafe { GetLastError() } != ERROR_ACCESS_DENIED || Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn primary_button_down() -> bool {
    let button = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } == 0 {
        VK_LBUTTON
    } else {
        VK_RBUTTON
    };
    unsafe { GetAsyncKeyState(i32::from(button)) < 0 }
}

fn cursor_position() -> Option<PhysicalPosition<i32>> {
    let mut point = POINT::default();
    (unsafe { GetCursorPos(&mut point) } != 0).then(|| PhysicalPosition::new(point.x, point.y))
}

fn geometry(hwnd: HWND, rectangle: &RECT, state: &DragState) -> Option<snapping::Geometry> {
    let width = i64::from(rectangle.right) - i64::from(rectangle.left);
    let height = i64::from(rectangle.bottom) - i64::from(rectangle.top);
    if width <= 0 || height <= 0 || width > i64::from(i32::MAX) || height > i64::from(i32::MAX) {
        return None;
    }
    let monitor = unsafe { MonitorFromRect(rectangle, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let insets = match state.measured.get() {
        Some((old, insets)) if old == dpi => insets,
        previous => measured_insets(hwnd).unwrap_or_else(|| {
            previous
                .map(|(old, insets)| insets.scaled(f64::from(dpi) / f64::from(old)))
                .unwrap_or_default()
        }),
    };
    state.measured.set(Some((dpi, insets)));
    Some(snapping::Geometry {
        environment: Environment {
            origin: PhysicalPosition::new(info.rcWork.left, info.rcWork.top),
            size: PhysicalSize::new(
                (info.rcWork.right - info.rcWork.left) as u32,
                (info.rcWork.bottom - info.rcWork.top) as u32,
            ),
            scale: f64::from(dpi) / 96.0,
        },
        outer: PhysicalSize::new(width as u32, height as u32),
        insets,
    })
}

fn measured_insets(hwnd: HWND) -> Option<Insets> {
    let mut outer = RECT::default();
    let mut visible = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut outer) == 0
            || DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut visible as *mut RECT).cast(),
                std::mem::size_of::<RECT>() as u32,
            ) < 0
        {
            return None;
        }
    }
    if visible.right <= visible.left
        || visible.bottom <= visible.top
        || visible.left < outer.left
        || visible.top < outer.top
        || visible.right > outer.right
        || visible.bottom > outer.bottom
    {
        return None;
    }
    Some(Insets {
        left: (i64::from(visible.left) - i64::from(outer.left)) as u32,
        top: (i64::from(visible.top) - i64::from(outer.top)) as u32,
        right: (i64::from(outer.right) - i64::from(visible.right)) as u32,
        bottom: (i64::from(outer.bottom) - i64::from(visible.bottom)) as u32,
    })
}

pub(super) fn insets(hwnd: HWND) -> Insets {
    measured_insets(hwnd).unwrap_or_default()
}

fn frame_size(outer: &RECT, client: &RECT) -> Option<PhysicalSize<u32>> {
    let outer_w = i64::from(outer.right) - i64::from(outer.left);
    let outer_h = i64::from(outer.bottom) - i64::from(outer.top);
    let client_w = i64::from(client.right) - i64::from(client.left);
    let client_h = i64::from(client.bottom) - i64::from(client.top);
    if outer_w <= 0 || outer_h <= 0 || client_w <= 0 || client_h <= 0 {
        return None;
    }
    Some(PhysicalSize::new(
        u32::try_from(outer_w.saturating_sub(client_w).max(0)).ok()?,
        u32::try_from(outer_h.saturating_sub(client_h).max(0)).ok()?,
    ))
}

fn scale_frame(frame: PhysicalSize<u32>, from_dpi: u32, to_dpi: u32) -> PhysicalSize<u32> {
    let scale = f64::from(to_dpi.max(96)) / f64::from(from_dpi.max(96));
    PhysicalSize::new(
        (f64::from(frame.width) * scale).round() as u32,
        (f64::from(frame.height) * scale).round() as u32,
    )
}

fn min_track_size(
    environment: Environment,
    inner: PhysicalSize<u32>,
    frame: PhysicalSize<u32>,
    position: PhysicalPosition<i32>,
    insets: Insets,
) -> PhysicalSize<i32> {
    let outer = PhysicalSize::new(
        inner.width.saturating_add(frame.width),
        inner.height.saturating_add(frame.height),
    );
    let fit = plan(environment, inner, outer, position, insets);
    PhysicalSize::new(
        fit.minimum
            .width
            .saturating_add(frame.width)
            .min(i32::MAX as u32) as i32,
        fit.minimum
            .height
            .saturating_add(frame.height)
            .min(i32::MAX as u32) as i32,
    )
}

pub(crate) fn install_accessibility_cleanup(hwnd: HWND) -> anyhow::Result<()> {
    anyhow::ensure!(
        unsafe { SetWindowSubclass(hwnd, Some(accessibility_proc), SUBCLASS_ID, 0) } != 0,
        "Could not install UI Automation cleanup"
    );
    Ok(())
}

unsafe extern "system" fn accessibility_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    retiring: usize,
) -> LRESULT {
    match message {
        WM_DESTROY if retiring == 0 => unsafe {
            // UIA may request the provider again while releasing it. Mark this
            // HWND first, before entering COM or forwarding to GPUI.
            SetWindowSubclass(hwnd, Some(accessibility_proc), id, 1);
            UiaReturnRawElementProvider(hwnd, 0, 0, std::ptr::null_mut());
        },
        WM_GETOBJECT if retiring != 0 => return 0,
        WM_NCDESTROY => unsafe {
            RemoveWindowSubclass(hwnd, Some(accessibility_proc), id);
        },
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

pub(super) fn install_hwnd(hwnd: HWND) -> anyhow::Result<()> {
    install_accessibility_cleanup(hwnd)?;
    let state = Box::into_raw(Box::new(DragState {
        measured: Cell::new(None),
        normal_frame: Cell::new(None),
        drag: Cell::new(None),
        pointer_drag: Cell::new(false),
        caption_press: Cell::new(None),
    }));
    // Called during setup on the owning GUI thread; comctl subclass helpers
    // cannot cross threads. Pair the allocation with WM_NCDESTROY cleanup.
    if unsafe { SetWindowSubclass(hwnd, Some(window_proc), SUBCLASS_ID, state as usize) } == 0 {
        unsafe {
            drop(Box::from_raw(state));
        }
        anyhow::bail!("Could not install window edge snapping");
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    let state = unsafe { &*(data as *const DragState) };
    match message {
        WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE => state.caption_press.set(None),
        WM_MOUSEMOVE => {
            if let Some(press) = state.caption_press.get() {
                let point =
                    PhysicalPosition::new(lparam as i16 as i32, (lparam >> 16) as i16 as i32);
                if !primary_button_down() || unsafe { GetCapture() } != hwnd {
                    state.caption_press.set(None);
                } else if press.moved(point)
                    && let Some(cursor) = cursor_position()
                {
                    state.caption_press.set(None);
                    // Cancel GPUI's click outside the client. GPUI Fast retains
                    // capture while the physical button is down, so release it
                    // before handing the gesture to the native move loop.
                    let screen = (cursor.x as u16 as isize) | ((cursor.y as u16 as isize) << 16);
                    unsafe {
                        DefSubclassProc(hwnd, WM_LBUTTONUP, 0, -1);
                        if GetCapture() == hwnd {
                            ReleaseCapture();
                        }
                        return DefWindowProcW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, screen);
                    }
                }
            }
        }
        WM_GETMINMAXINFO if lparam != 0 => {
            let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
            let mut outer = RECT::default();
            let mut client = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut outer) } != 0
                && unsafe { GetClientRect(hwnd, &mut client) } != 0
                && let Some(geometry) = geometry(hwnd, &outer, state)
            {
                let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
                let normal = unsafe { IsIconic(hwnd) == 0 && IsZoomed(hwnd) == 0 };
                let measured = normal.then(|| frame_size(&outer, &client)).flatten();
                if let Some(frame) = measured {
                    state.normal_frame.set(Some((dpi, frame)));
                }
                let frame = measured
                    .or_else(|| {
                        state
                            .normal_frame
                            .get()
                            .map(|(old_dpi, frame)| scale_frame(frame, old_dpi, dpi))
                    })
                    .unwrap_or_else(|| {
                        PhysicalSize::new(
                            geometry.insets.left.saturating_add(geometry.insets.right),
                            geometry.insets.top.saturating_add(geometry.insets.bottom),
                        )
                    });
                let inner = if normal {
                    PhysicalSize::new(
                        (client.right - client.left).max(1) as u32,
                        (client.bottom - client.top).max(1) as u32,
                    )
                } else {
                    PhysicalSize::new(
                        geometry.outer.width.saturating_sub(frame.width).max(1),
                        geometry.outer.height.saturating_sub(frame.height).max(1),
                    )
                };
                let min_track = min_track_size(
                    geometry.environment,
                    inner,
                    frame,
                    (outer.left, outer.top).into(),
                    geometry.insets,
                );
                let limits = unsafe { &mut *(lparam as *mut MINMAXINFO) };
                limits.ptMinTrackSize.x = min_track.width;
                limits.ptMinTrackSize.y = min_track.height;
            }
            return result;
        }
        WM_ENTERSIZEMOVE => {
            state.measured.set(None);
            state.drag.set(None);
            // Fix the input policy for this loop. Keyboard/system moves must
            // retain the OS proposal even if Windows relocates the cursor.
            state.pointer_drag.set(primary_button_down());
            let mut rectangle = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut rectangle) } != 0
                && let Some(geometry) = geometry(hwnd, &rectangle, state)
            {
                state.drag.set(Some(snapping::Drag::new(
                    geometry,
                    PhysicalPosition::new(rectangle.left, rectangle.top),
                    state.pointer_drag.get().then(cursor_position).flatten(),
                )));
            }
        }
        WM_EXITSIZEMOVE => {
            state.measured.set(None);
            state.drag.set(None);
            state.pointer_drag.set(false);
        }
        WM_MOVING if lparam != 0 && unsafe { IsIconic(hwnd) == 0 && IsZoomed(hwnd) == 0 } => {
            let rectangle = unsafe { &mut *(lparam as *mut RECT) };
            if let Some(mut drag) = state.drag.get()
                && let Some(geometry) = geometry(hwnd, rectangle, state)
            {
                let position = drag.position(
                    geometry,
                    PhysicalPosition::new(rectangle.left, rectangle.top),
                    state.pointer_drag.get().then(cursor_position).flatten(),
                );
                state.drag.set(Some(drag));
                // Keep the system's dimensions, including during DPI changes.
                if let (Some(right), Some(bottom)) = (
                    position.x.checked_add(geometry.outer.width as i32),
                    position.y.checked_add(geometry.outer.height as i32),
                ) {
                    *rectangle = RECT {
                        left: position.x,
                        top: position.y,
                        right,
                        bottom,
                    };
                    return 1;
                }
            } else {
                state.drag.set(None);
            }
        }
        WM_NCDESTROY => unsafe {
            RemoveWindowSubclass(hwnd, Some(window_proc), id);
            drop(Box::from_raw(data as *mut DragState));
        },
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SendMessageW, SetWindowPos, WS_OVERLAPPEDWINDOW,
    };

    #[test]
    fn accessibility_queries_stop_before_gpui_handles_destroy() {
        unsafe extern "system" fn provider(
            hwnd: HWND,
            message: u32,
            wparam: WPARAM,
            lparam: LPARAM,
            id: usize,
            data: usize,
        ) -> LRESULT {
            match message {
                WM_GETOBJECT => return 42,
                WM_DESTROY => unsafe {
                    let result = SendMessageW(hwnd, WM_GETOBJECT, 0, 0);
                    (*(data as *const Cell<LRESULT>)).set(result);
                },
                WM_NCDESTROY => unsafe {
                    RemoveWindowSubclass(hwnd, Some(provider), id);
                },
                _ => {}
            }
            unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
        }

        let during_destroy = Cell::<LRESULT>::new(-1);
        unsafe {
            let class: Vec<_> = "STATIC\0".encode_utf16().collect();
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                100,
                100,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            // The hidden window and the Cell belong to this thread until DestroyWindow returns.
            assert_ne!(
                SetWindowSubclass(
                    hwnd,
                    Some(provider),
                    0,
                    &during_destroy as *const _ as usize
                ),
                0
            );
            install_accessibility_cleanup(hwnd).unwrap();
            assert_eq!(SendMessageW(hwnd, WM_GETOBJECT, 0, 0), 42);
            assert_ne!(DestroyWindow(hwnd), 0);
        }
        assert_eq!(during_destroy.get(), 0);
    }

    #[test]
    fn caption_drag_allows_click_jitter_and_crossing_either_axis() {
        let press = CaptionPress {
            origin: PhysicalPosition::new(12, 8),
            tolerance: PhysicalSize::new(4, 6),
        };
        assert!(!press.moved(PhysicalPosition::new(8, 14)));
        assert!(press.moved(PhysicalPosition::new(17, 8)));
        assert!(press.moved(PhysicalPosition::new(12, -1)));
    }

    #[test]
    fn owned_native_subclass_preserves_alignment_and_clears_finished_drags() {
        unsafe {
            let class: Vec<_> = "STATIC\0".encode_utf16().collect();
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW,
                50,
                50,
                800,
                500,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null(), "Could not create the owned test window");
            install_hwnd(hwnd).unwrap();
            let mut rect = RECT::default();
            assert_ne!(GetWindowRect(hwnd, &mut rect), 0);
            let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            assert_ne!(GetMonitorInfoW(monitor, &mut info), 0);
            let border = insets(hwnd);
            let mut limits = MINMAXINFO::default();
            SendMessageW(
                hwnd,
                WM_GETMINMAXINFO,
                0,
                (&mut limits as *mut MINMAXINFO) as isize,
            );
            assert!(limits.ptMinTrackSize.x > 0 && limits.ptMinTrackSize.y > 0);
            assert!(
                limits.ptMinTrackSize.x
                    <= info.rcWork.right - info.rcWork.left
                        + border.left as i32
                        + border.right as i32
            );
            assert!(
                limits.ptMinTrackSize.y
                    <= info.rcWork.bottom - info.rcWork.top
                        + border.top as i32
                        + border.bottom as i32
            );
            let left = info.rcWork.left - border.left as i32;
            let top = info.rcWork.top - border.top as i32;
            assert_ne!(
                SetWindowPos(hwnd, std::ptr::null_mut(), left, top, 800, 500, 0x0014),
                0
            );
            SendMessageW(hwnd, WM_ENTERSIZEMOVE, 0, 0);
            let mut proposed = RECT {
                left,
                top,
                right: left + 800,
                bottom: top + 500,
            };
            assert_eq!(
                SendMessageW(hwnd, WM_MOVING, 0, (&mut proposed as *mut RECT) as isize),
                1
            );
            assert_eq!(proposed.left + border.left as i32, info.rcWork.left);
            assert_eq!(proposed.top + border.top as i32, info.rcWork.top);
            assert_eq!(
                (
                    proposed.right - proposed.left,
                    proposed.bottom - proposed.top
                ),
                (800, 500)
            );
            SendMessageW(hwnd, WM_EXITSIZEMOVE, 0, 0);
            proposed.left += 4;
            proposed.right += 4;
            SendMessageW(hwnd, WM_MOVING, 0, (&mut proposed as *mut RECT) as isize);
            assert_eq!(
                proposed.left,
                left + 4,
                "Finished drag must not retain its anchor"
            );
            assert_ne!(DestroyWindow(hwnd), 0);
        }
    }

    #[test]
    fn multi_dpi_transparent_titlebar_frame_and_min_track_size() {
        let base_frame = frame_size(
            &RECT {
                left: -8,
                top: 0,
                right: 1288,
                bottom: 728,
            },
            &RECT {
                left: 0,
                top: 0,
                right: 1280,
                bottom: 720,
            },
        )
        .unwrap();
        assert_eq!(base_frame, PhysicalSize::new(16, 8));

        for (scale, dpi, border, inset, expected_min_track) in [
            (1.0_f64, 96, 8_u32, 7_u32, (856, 451)),
            (1.25_f64, 120, 10, 9, (1070, 563)),
            (1.5_f64, 144, 12, 11, (1284, 676)),
            (2.0_f64, 192, 16, 14, (1712, 902)),
        ] {
            let frame = scale_frame(base_frame, 96, dpi);
            assert_eq!(
                frame,
                PhysicalSize::new(border * 2, border),
                "scale {scale}"
            );
            let env = Environment {
                origin: PhysicalPosition::new(0, 0),
                size: PhysicalSize::new(
                    (1920.0_f64 * scale).round() as u32,
                    (1040.0_f64 * scale).round() as u32,
                ),
                scale,
            };
            let insets = Insets {
                left: inset,
                top: 0,
                right: inset,
                bottom: inset,
            };
            let inner = PhysicalSize::new(
                (1440.0_f64 * scale).round() as u32,
                (900.0_f64 * scale).round() as u32,
            );
            let track = min_track_size(env, inner, frame, PhysicalPosition::new(0, 0), insets);
            assert_eq!(
                (track.width, track.height),
                expected_min_track,
                "scale {scale}"
            );
        }

        // Compact work area caps minimum track size within work_area + frame.
        let compact_env = Environment {
            origin: PhysicalPosition::new(0, 0),
            size: PhysicalSize::new(1280, 720),
            scale: 1.5,
        };
        let compact_frame = PhysicalSize::new(24, 12);
        let compact_insets = Insets {
            left: 11,
            top: 0,
            right: 11,
            bottom: 11,
        };
        let compact_track = min_track_size(
            compact_env,
            PhysicalSize::new(1400, 900),
            compact_frame,
            PhysicalPosition::new(0, 0),
            compact_insets,
        );
        assert_eq!((compact_track.width, compact_track.height), (1284, 676));
    }

    #[test]
    fn transparent_nccalcsize_subclass_computes_border_only_min_track_size() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            NCCALCSIZE_PARAMS, SWP_FRAMECHANGED, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
            WM_NCCALCSIZE,
        };

        unsafe extern "system" fn transparent_calc_proc(
            hwnd: HWND,
            message: u32,
            wparam: WPARAM,
            lparam: LPARAM,
            id: usize,
            _data: usize,
        ) -> LRESULT {
            if message == WM_NCCALCSIZE && wparam != 0 {
                let params = unsafe { &mut *(lparam as *mut NCCALCSIZE_PARAMS) };
                let saved_top = params.rgrc[0].top;
                let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
                params.rgrc[0].top = saved_top;
                return result;
            }
            if message == WM_NCDESTROY {
                unsafe {
                    RemoveWindowSubclass(hwnd, Some(transparent_calc_proc), id);
                }
            }
            unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
        }

        unsafe {
            let class: Vec<_> = "STATIC\0".encode_utf16().collect();
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW,
                50,
                50,
                1200,
                800,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null(), "Could not create transparent test window");
            assert_ne!(
                SetWindowSubclass(hwnd, Some(transparent_calc_proc), 0x5452_4E53, 0),
                0
            );
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            );
            install_hwnd(hwnd).unwrap();

            let mut outer = RECT::default();
            let mut client = RECT::default();
            assert_ne!(GetWindowRect(hwnd, &mut outer), 0);
            assert_ne!(GetClientRect(hwnd, &mut client), 0);
            let frame = frame_size(&outer, &client).unwrap();
            // With top caption removed, vertical frame is strictly smaller than
            // combined left+right horizontal resize borders.
            assert!(
                frame.height < frame.width,
                "expected transparent vertical frame ({}) < horizontal borders ({})",
                frame.height,
                frame.width
            );

            let mut limits = MINMAXINFO::default();
            SendMessageW(
                hwnd,
                WM_GETMINMAXINFO,
                0,
                (&mut limits as *mut MINMAXINFO) as isize,
            );
            let dpi = GetDpiForWindow(hwnd).max(96);
            let scale = f64::from(dpi) / 96.0;
            let expected_min_h = (443.0 * scale).floor() as i32 + frame.height as i32;
            assert!(limits.ptMinTrackSize.y <= expected_min_h);
            assert!(limits.ptMinTrackSize.x > 0 && limits.ptMinTrackSize.y > 0);
            assert_ne!(DestroyWindow(hwnd), 0);
        }
    }
}
