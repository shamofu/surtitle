// SPDX-License-Identifier: GPL-3.0-or-later
//! Guarded dialog close and handoff after GPUI removes the window.
use gpui_kit::{App, Global, Subscription, Window, WindowId};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

type Guard = Box<dyn FnMut(&mut Window, &mut App) -> bool>;
type AfterClose = Box<dyn FnOnce(&mut App)>;
#[derive(Default)]
struct Hosts(HashMap<WindowId, Rc<RefCell<Host>>>);
impl Global for Hosts {}
struct Host {
    closing: bool,
    guard: Option<Guard>,
    after_close: Option<AfterClose>,
    closed_callbacks: Vec<AfterClose>,
    pending_close: bool,
    request_serial: u64,
    closed_subscription: Option<Subscription>,
}
fn host(window: &Window, cx: &App) -> Option<Rc<RefCell<Host>>> {
    cx.try_global::<Hosts>()?
        .0
        .get(&window.window_handle().window_id())
        .cloned()
}
#[cfg(test)]
pub(crate) fn set_close_guard(
    window: &Window,
    cx: &App,
    guard: impl FnMut(&mut Window, &mut App) -> bool + 'static,
) {
    if let Some(shared) = host(window, cx) {
        shared.borrow_mut().guard = Some(Box::new(guard));
    }
}
pub(crate) fn on_closed(window: &Window, cx: &App, callback: impl FnOnce(&mut App) + 'static) {
    if let Some(shared) = host(window, cx) {
        shared
            .borrow_mut()
            .closed_callbacks
            .push(Box::new(callback));
    }
}

pub(crate) fn install(
    window: &mut Window,
    cx: &mut App,
    guard: impl FnMut(&mut Window, &mut App) -> bool + 'static,
) {
    assert!(host(window, cx).is_none(), "dialog host already installed");
    let shared = Rc::new(RefCell::new(Host {
        closing: false,
        guard: Some(Box::new(guard)),
        after_close: None,
        closed_callbacks: Vec::new(),
        pending_close: false,
        request_serial: 0,
        closed_subscription: None,
    }));
    let id = window.window_handle().window_id();
    if cx.try_global::<Hosts>().is_none() {
        cx.set_global(Hosts::default());
    }
    cx.global_mut::<Hosts>().0.insert(id, shared.clone());
    window.on_window_should_close(cx, |window, cx| {
        request_close(window, cx);
        false
    });
    let weak = Rc::downgrade(&shared);
    shared.borrow_mut().closed_subscription = Some(cx.on_window_closed(move |cx, closed_id| {
        if closed_id == id
            && let Some(shared) = weak.upgrade()
        {
            destroyed(id, &shared, cx);
        }
    }));
}

/// Returns whether a request was queued (false for duplicate/closed requests).
/// Guard evaluation is deferred out of the caller's entity borrow. Refused
/// continuations are discarded, never retained for an unrelated later close.
#[cfg(test)]
fn close_then(window: &mut Window, cx: &mut App, after: impl FnOnce(&mut App) + 'static) -> bool {
    queue_close(window, cx, Some(Box::new(after)))
}
pub(crate) fn request_close(window: &mut Window, cx: &mut App) -> bool {
    queue_close(window, cx, None)
}
fn queue_close(window: &mut Window, cx: &mut App, after: Option<AfterClose>) -> bool {
    let Some(shared) = host(window, cx) else {
        return false;
    };
    let mut state = shared.borrow_mut();
    if state.pending_close || state.closing {
        return false;
    }
    state.pending_close = true;
    state.request_serial = state.request_serial.wrapping_add(1);
    let serial = state.request_serial;
    drop(state);
    window.defer(cx, move |window, cx| {
        let mut state = shared.borrow_mut();
        if state.request_serial != serial || !state.pending_close {
            return;
        }
        state.pending_close = false;
        drop(state);
        close(window, cx, after);
    });
    true
}
fn close(window: &mut Window, cx: &mut App, after: Option<AfterClose>) -> bool {
    let Some(shared) = host(window, cx) else {
        return false;
    };
    let mut state = shared.borrow_mut();
    if state.closing {
        return false;
    }
    let Some(mut guard) = state.guard.take() else {
        return false;
    };
    drop(state);
    let accepted = guard(window, cx);
    let mut state = shared.borrow_mut();
    state.guard = Some(guard);
    if !accepted {
        return false;
    }
    state.closing = true;
    state.after_close = after;
    drop(state);
    window.remove_window();
    true
}
/// Cancel a queued close before its guard accepts it.
#[cfg(test)]
fn activate(window: &mut Window, cx: &mut App) {
    if let Some(shared) = host(window, cx) {
        let mut state = shared.borrow_mut();
        state.pending_close = false;
        state.request_serial = state.request_serial.wrapping_add(1);
        if state.closing {
            return;
        }
    }
    window.activate_window();
}
fn destroyed(id: WindowId, shared: &Rc<RefCell<Host>>, cx: &mut App) {
    let mut state = shared.borrow_mut();
    state.closing = true;
    let after = state.after_close.take();
    let callbacks = std::mem::take(&mut state.closed_callbacks);
    drop(state);
    if let Some(hosts) = cx.try_global::<Hosts>()
        && hosts
            .0
            .get(&id)
            .is_some_and(|current| Rc::ptr_eq(current, shared))
    {
        cx.global_mut::<Hosts>().0.remove(&id);
    }
    for callback in callbacks {
        callback(cx);
    }
    if let Some(after) = after {
        after(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Context, IntoElement, Render, TestAppContext, div};
    use std::cell::Cell;
    struct Empty;
    impl Render for Empty {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }
    #[gpui_kit::test]
    fn refusal_drops_continuation_and_accepted_handoff_waits_for_removal(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let busy = Rc::new(Cell::new(true));
        let preparations = Rc::new(Cell::new(0));
        let observed = Rc::new(Cell::new(0));
        let window = cx.add_window({
            let busy = busy.clone();
            let preparations = preparations.clone();
            move |window, cx| {
                install(window, cx, move |_, _| {
                    if busy.get() {
                        return false;
                    }
                    preparations.set(preparations.get() + 1);
                    true
                });
                Empty
            }
        });
        window
            .update(cx, |_, window, cx| {
                let refused = observed.clone();
                assert!(close_then(window, cx, move |_| refused.set(100)));
            })
            .unwrap();
        assert_eq!(preparations.get(), 0);
        busy.set(false);
        window
            .update(cx, |_, native, cx| {
                let completed = observed.clone();
                assert!(close_then(native, cx, move |cx| {
                    assert!(
                        window.update(cx, |_, _, _| ()).is_err(),
                        "handoff must not see previous window"
                    );
                    completed.set(1);
                }));
                assert!(!request_close(native, cx));
                assert_eq!(
                    observed.get(),
                    0,
                    "callback cannot run inside accepted request"
                );
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(preparations.get(), 1);
        assert_eq!(observed.get(), 1);
        cx.update(|cx| assert!(cx.global::<Hosts>().0.is_empty()));
    }
    #[gpui_kit::test]
    fn reactivation_cancels_pending_handoff(cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| {
            install(window, cx, |_, _| true);
            Empty
        });
        let calls = Rc::new(Cell::new(0));
        window
            .update(cx, |_, native, cx| {
                let calls = calls.clone();
                assert!(close_then(native, cx, move |_| calls.set(1)));
                activate(native, cx);
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(calls.get(), 0);
        assert!(window.update(cx, |_, _, _| ()).is_ok());
        window
            .update(cx, |_, native, cx| {
                assert!(request_close(native, cx));
            })
            .unwrap();
        cx.run_until_parked();
        assert_eq!(calls.get(), 0);
    }
}
