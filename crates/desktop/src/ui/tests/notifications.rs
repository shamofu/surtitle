// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::ui::toasts::ToastKind;
use gpui_kit::accesskit::Role;

#[gpui_kit::test]
fn notifications_arriving_in_fullscreen_wait_in_history_without_opening_an_overlay(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    harness.update(cx, |root, window, cx| {
        root.navigate(Route::Study("ui-media".into()), window, cx);
    });
    cx.run_until_parked();
    cx.update_window(harness.window, |_, window, app| {
        window.click("notifications", app);
        assert!(window.find("notification-history").visible());
        window.toggle_fullscreen();
        window.render_frame(app);
        assert!(window.try_find("notification-history").is_none());
    })
    .unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| {
            session.toast(ToastKind::Warning, None, "Check result", cx)
        });
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("notifications").is_none());
        assert!(window.try_find("notification-history").is_none());
        window.toggle_fullscreen();
        window.render_frame(app);
        assert!(
            window
                .find("notifications")
                .label()
                .unwrap()
                .contains("Check result")
        );
        assert!(window.try_find("notification-history").is_none());
        window.click("notifications", app);
        assert!(
            window
                .find(("notification-item", 0_usize))
                .value()
                .unwrap()
                .contains("Warning")
        );
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn notifications_keep_the_latest_thirty_without_moving_controls_or_stealing_focus(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let controls = ["settings", "activity", "theme-toggle", "close"];
    let (before, bell) = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            keyboard::tab_to(window, app, "theme-toggle");
            assert_eq!(
                window.find("notifications").label(),
                Some("Notification history")
            );
            let bell = window.find("notifications").bounds();
            assert_eq!(bell.size.width, px(36.));
            (controls.map(|id| window.find(id).bounds()), bell)
        })
        .unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| {
            session.toast(ToastKind::Info, None, "Copied", cx)
        });
    });
    let short = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            assert_eq!(before, controls.map(|id| window.find(id).bounds()));
            let short = window.find("notifications").bounds();
            assert_eq!(short.right(), bell.right());
            assert!(
                short.size.width > bell.size.width && short.size.width < px(120.),
                "{short:?}"
            );
            assert_eq!(window.find("title-bar-drag").bounds().right(), short.left());
            short
        })
        .unwrap();
    let long = "長い通知です。".repeat(12);
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| {
            for i in 1..30 {
                session.toast(ToastKind::Success, None, format!("Success {i}"), cx);
            }
            session.toast(ToastKind::Error, Some("Failure".into()), long.clone(), cx);
        });
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(before, controls.map(|id| window.find(id).bounds()));
        assert_eq!(window.find("theme-toggle").focused(), Some(true));
        assert!(window.try_find("notification-history").is_none());
        let button = window.find("notifications");
        assert!(button.label().unwrap().ends_with(&long));
        assert!(button.bounds().size.width > short.size.width);
        assert!(button.bounds().size.width <= px(320.));
        assert_eq!(button.bounds().right(), bell.right());
        assert_eq!(
            window.find("title-bar-drag").bounds().right(),
            button.bounds().left()
        );
        let summary = window.find("notification-summary").bounds();
        assert!(summary.right() <= button.bounds().right());
        assert!(summary.size.height <= button.bounds().size.height);
        assert_eq!(
            window.find(("notification-live", 30_usize)).role(),
            Some(Role::Alert)
        );
        window.click("notifications", app);
        window.render_frame(app);
        let history = window.find("notification-history").bounds();
        assert!(history.top() >= button.bounds().bottom());
        assert!(history.size.height <= px(360.));
        assert!(history.size.width <= px(320.));
        assert!(window.try_find(("notification-item", 0_usize)).is_none());
        for i in 1_usize..=30 {
            let row = window.find(("notification-item", i));
            if i == 30 {
                assert!(row.value().unwrap().ends_with(&long));
            } else {
                assert!(row.value().unwrap().ends_with(&format!("Success {i}")));
                assert!(
                    row.bounds().top() > window.find(("notification-item", i + 1)).bounds().top()
                );
            }
        }
        window.press("end", app);
        window.render_frame(app);
        assert!(
            window
                .find(("notification-item", 1_usize))
                .bounds()
                .bottom()
                <= history.bottom() + px(1.)
        );
        window.press("escape", app);
        assert!(window.try_find("notification-history").is_none());
        assert_eq!(window.find("notifications").focused(), Some(true));
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn notification_timeout_restarts_on_arrival_and_preserves_the_open_history(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let notify = |cx: &mut TestAppContext, text: &'static str| {
        harness.update(cx, |root, _, cx| {
            root.session.update(cx, |session, cx| {
                session.toast(ToastKind::Success, None, text, cx)
            });
        });
        cx.run_until_parked();
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            assert!(
                window
                    .find("notifications")
                    .label()
                    .unwrap()
                    .ends_with(text)
            );
            assert!(window.find("notification-summary").visible());
        })
        .unwrap();
    };
    notify(cx, "First");
    cx.executor().advance_clock(Duration::from_secs(4));
    notify(cx, "Second");
    cx.executor().advance_clock(Duration::from_millis(4999));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(
            window
                .find("notifications")
                .label()
                .unwrap()
                .ends_with("Second")
        );
        window.click("notifications", app);
        assert!(window.find("notification-history").visible());
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("notification-summary").is_none());
        assert!(window.try_find(("notification-live", 1_usize)).is_none());
        let bell = window.find("notifications");
        assert_eq!(bell.label(), Some("Notification history"));
        assert_eq!(bell.bounds().size.width, px(36.));
        assert!(window.find("notification-history").visible());
        window.press("escape", app);
        assert!(window.try_find("notification-history").is_none());
        window.press("enter", app);
        for (i, text) in ["First", "Second"].into_iter().enumerate() {
            assert!(
                window
                    .find(("notification-item", i))
                    .value()
                    .unwrap()
                    .ends_with(text)
            );
        }
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn notifications_close_on_outside_press_resize_and_navigation_and_clear_video_region(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    harness.update(cx, |root, window, cx| {
        root.navigate(Route::Study("ui-media".into()), window, cx);
        root.session.update(cx, |session, cx| {
            session.toast(ToastKind::Info, None, "Copied", cx)
        });
    });
    cx.run_until_parked();
    let footprint = cx.read(|app| {
        harness
            .view
            .read(app)
            .notifications
            .read(app)
            .footprint
            .clone()
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(
            window.find(("notification-live", 0_usize)).role(),
            Some(Role::Status)
        );
        keyboard::tab_to(window, app, "notifications");
        window.press("enter", app);
        window.render_frame(app);
        let bounds = window.find("notification-history").bounds();
        let rect = footprint.lock().unwrap().clone().unwrap();
        assert!(rect.x <= f32::from(bounds.left()) as f64);
        assert!(rect.x + rect.width >= f32::from(bounds.right()) as f64);
        window.click("title-bar-drag", app);
        window.render_frame(app);
        assert!(window.try_find("notification-history").is_none());
        assert!(footprint.lock().unwrap().is_none());
        window.click("notifications", app);
        assert!(window.find("notification-history").visible());
    })
    .unwrap();
    cx.simulate_window_resize(harness.window, size(px(840.), px(443.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("notification-history").is_none());
        assert!(footprint.lock().unwrap().is_none());
        window.click("notifications", app);
        assert!(window.find("notification-history").visible());
    })
    .unwrap();
    harness.update(cx, |root, window, cx| {
        root.navigate(Route::Library, window, cx)
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("notification-history").is_none());
        assert!(footprint.lock().unwrap().is_none());
        assert!(
            window
                .find("notifications")
                .label()
                .unwrap()
                .contains("Copied")
        );
    })
    .unwrap();
    harness.close(cx);
}
