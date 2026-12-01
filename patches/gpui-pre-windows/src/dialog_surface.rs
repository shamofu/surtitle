//! Opt-in hidden-first-present barrier for owned native dialogs.
use crate::{
    WM_GPUI_FORCE_UPDATE_WINDOW,
    window::{WindowsWindowInner, window_from_hwnd},
};
use anyhow::{Result, anyhow, ensure};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};

type Reveal = Box<dyn FnOnce(Result<()>)>;
#[derive(Default)]
pub(crate) struct SurfaceState {
    active: Cell<bool>,
    destroyed: Cell<bool>,
    applying_placement: Cell<bool>,
    reveal: RefCell<Option<Reveal>>,
    destroyed_callback: RefCell<Option<Box<dyn FnOnce()>>>,
}
impl SurfaceState {
    pub(crate) fn applying_placement(&self) -> bool {
        self.applying_placement.get()
    }
    pub(crate) fn needs_first_present(&self) -> bool {
        self.reveal.borrow().is_some()
    }
    fn finish_first_frame(&self, result: &Result<bool>) -> Option<(Reveal, Result<()>)> {
        if !self.active.get() || self.destroyed.get() || matches!(result, Ok(false)) {
            return None;
        }
        let callback = self.reveal.borrow_mut().take()?;
        let outcome = result
            .as_ref()
            .map(|_| ())
            .map_err(|error| anyhow!("first dialog frame failed: {error:#}"));
        Some((callback, outcome))
    }
}
/// Weak identity of one GPUI window generation; never retains a recycled HWND.
#[derive(Clone)]
pub struct DialogSurface(Weak<WindowsWindowInner>);
/// Apply final placement while the dialog is still hidden.
///
/// # Safety
/// `hwnd` must be the live raw handle of a GPUI Windows backend window on the
/// calling GUI thread. It must not be a foreign window or a retained old HWND.
pub unsafe fn prepare_hidden_dialog(hwnd: isize) -> Result<DialogSurface> {
    let inner =
        window_from_hwnd(HWND(hwnd as *mut _)).ok_or_else(|| anyhow!("not a live GPUI window"))?;
    ensure!(
        !inner.state.dialog_surface.active.replace(true),
        "dialog surface already installed"
    );
    inner.state.dialog_surface.applying_placement.set(true);
    let placement = inner.apply_hidden_placement();
    inner.state.dialog_surface.applying_placement.set(false);
    placement?;
    Ok(DialogSurface(Rc::downgrade(&inner)))
}
impl DialogSurface {
    fn inner(&self) -> Result<Rc<WindowsWindowInner>> {
        self.0
            .upgrade()
            .filter(|inner| !inner.state.dialog_surface.destroyed.get())
            .ok_or_else(|| anyhow!("dialog destroyed"))
    }
    pub fn reveal_after_present(
        &self,
        callback: impl FnOnce(Result<()>) + 'static,
    ) -> Result<()> {
        let inner = self.inner()?;
        *inner.state.dialog_surface.reveal.borrow_mut() = Some(Box::new(callback));
        // Start on the foreground executor after construction/App borrows unwind,
        // then queue the platform's validated forced-frame message. The task
        // retains a weak generation, never a bare HWND across the delay.
        let weak = self.0.clone();
        inner
            .executor
            .spawn(async move {
                if let Some(inner) = weak.upgrade() {
                    if !inner.state.dialog_surface.destroyed.get()
                        && inner.state.dialog_surface.needs_first_present()
                    {
                        if let Err(error) = inner.request_dialog_frame() {
                            if let Some(callback) =
                                inner.state.dialog_surface.reveal.borrow_mut().take()
                            {
                                callback(Err(error));
                            }
                        }
                    }
                }
            })
            .detach();
        Ok(())
    }
    pub fn cancel_reveal(&self) {
        if let Ok(inner) = self.inner() {
            inner.state.dialog_surface.reveal.borrow_mut().take();
        }
    }
    pub fn on_destroyed(&self, callback: impl FnOnce() + 'static) -> Result<()> {
        let inner = self.inner()?;
        *inner.state.dialog_surface.destroyed_callback.borrow_mut() = Some(Box::new(callback));
        Ok(())
    }
}
impl WindowsWindowInner {
    pub(crate) fn request_dialog_frame(&self) -> Result<()> {
        unsafe {
            PostMessageW(
                Some(self.native_hwnd()),
                WM_GPUI_FORCE_UPDATE_WINDOW,
                WPARAM(self.validation_number),
                LPARAM(0),
            )?;
        }
        Ok(())
    }
    pub(crate) fn dialog_frame_result(&self, result: &Result<bool>) {
        if let Some((callback, result)) = self.state.dialog_surface.finish_first_frame(result) {
            if let Err(error) = result {
                callback(Err(error));
                return;
            }
            unsafe {
                let _ = ShowWindow(self.native_hwnd(), SW_SHOWNOACTIVATE);
                let _ = SetForegroundWindow(self.native_hwnd());
            }
            callback(Ok(()));
        }
    }
    pub(crate) fn dialog_destroyed(&self) {
        let state = &self.state.dialog_surface;
        state.destroyed.set(true);
        state.reveal.borrow_mut().take();
        if let Some(callback) = state.destroyed_callback.borrow_mut().take() {
            callback();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pending() -> SurfaceState {
        let state = SurfaceState::default();
        state.active.set(true);
        *state.reveal.borrow_mut() = Some(Box::new(|_| {}));
        state
    }
    #[test]
    fn skipped_renderer_frame_keeps_window_hidden_until_one_submission() {
        let state = pending();
        assert!(state.finish_first_frame(&Ok(false)).is_none());
        assert!(state.needs_first_present());
        let (_, outcome) = state
            .finish_first_frame(&Ok(true))
            .expect("submission unlocks reveal");
        assert!(outcome.is_ok());
        assert!(
            state.finish_first_frame(&Ok(true)).is_none(),
            "activate only once"
        );
    }
    #[test]
    fn renderer_failure_propagates_without_unlocking_visibility() {
        let state = pending();
        let (_, outcome) = state
            .finish_first_frame(&Err(anyhow!("device failure")))
            .unwrap();
        assert!(outcome.unwrap_err().to_string().contains("device failure"));
        assert!(!state.needs_first_present());
    }
    #[test]
    fn retired_window_cannot_consume_a_late_submission() {
        let state = pending();
        state.reveal.borrow_mut().take();
        assert!(state.finish_first_frame(&Ok(true)).is_none());
        let state = pending();
        state.destroyed.set(true);
        assert!(state.finish_first_frame(&Ok(true)).is_none());
    }
}
