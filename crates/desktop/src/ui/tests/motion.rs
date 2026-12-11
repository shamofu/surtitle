// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use gpui_kit::{
    component::{WindowExt, input::AnyInputState},
    test::{TestEventExt, TestInput},
};
use std::{cell::Cell, rc::Rc};

struct IdleMotion {
    value: f32,
    reversed: bool,
}
impl Render for IdleMotion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fill = crate::ui::motion_controls::progress("idle-task", self.value, window, cx);
        let reveal = crate::ui::motion::reveal(
            "idle-reveal",
            self.reversed,
            crate::ui::motion::ENTER,
            crate::ui::motion::resizing_easing(),
            window,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .p_4()
            .child(style::button("idle-button").label("Hover").w(px(120.)))
            .child(
                div().w(px(200.)).h(px(8.)).child(
                    div()
                        .id("idle-fill")
                        .test_support()
                        .h_full()
                        .w(gpui_kit::relative(fill)),
                ),
            )
            .child(
                div()
                    .id("idle-reveal")
                    .test_support()
                    .h(px(8.))
                    .w(px(100. * reveal)),
            )
    }
}

fn assert_motion_frames_stop(window: &mut Window, app: &mut App) {
    // A running frame may already have queued one callback before settling.
    window.simulate_next_frame(app);
    for _ in 0..2 {
        window.render_frame(app);
        assert_eq!(
            window.simulate_next_frame(app),
            0,
            "settled decorations must not renew frame demand"
        );
    }
}

#[gpui_kit::test]
fn static_decorations_stop_requesting_frames_after_completion_and_midflight_reduction(
    cx: &mut TestAppContext,
) {
    cx.update(|app| {
        gpui_kit::init(app);
        style::init(app);
        app.set_reduce_motion(false);
    });
    let view = cx.new(|_| IdleMotion {
        value: 0.2,
        reversed: false,
    });
    let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
    visual.update(|window, app| {
        // The default pointer is0,0. Keep it outside the fixture before the
        // first paint so startup hover is not mistaken for idle frame demand.
        window.pointer_move(point(px(300.), px(250.)), None, app);
        window.render_frame(app);
        assert_motion_frames_stop(window, app);
        view.update(app, |view, cx| {
            view.value = 0.8;
            view.reversed = true;
            cx.notify();
        });
        window.hover("idle-button", app);
        window.render_frame(app);
        assert!(
            window.simulate_next_frame(app) > 0,
            "fixture must really start motion"
        );
    });
    visual.executor().advance_clock(Duration::from_millis(500));
    visual.update(|window, app| {
        assert_motion_frames_stop(window, app);
        view.update(app, |view, cx| {
            view.value = 0.4;
            view.reversed = false;
            cx.notify();
        });
        window.pointer_move(point(px(300.), px(250.)), None, app);
        window.render_frame(app);
        assert!(window.simulate_next_frame(app) > 0);
    });
    visual.executor().advance_clock(Duration::from_millis(50));
    visual.update(|window, app| {
        window.render_frame(app);
        let moving = window.find("idle-fill").bounds().size.width;
        assert!(moving > px(80.) && moving < px(160.));
        app.set_reduce_motion(true);
        window.render_frame(app);
        assert_eq!(window.find("idle-fill").bounds().size.width, px(80.));
        assert_eq!(window.find("idle-reveal").bounds().size.width, px(0.));
        assert_motion_frames_stop(window, app);
        app.set_reduce_motion(false);
        assert_motion_frames_stop(window, app);
        assert_eq!(window.find("idle-fill").bounds().size.width, px(80.));
    });
}

#[gpui_kit::test]
fn main_navigation_switches_pages_immediately_without_horizontal_carousel(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.update(|app| app.set_reduce_motion(false));
    cx.update_window(harness.window, |_, window, app| {
        window.click("settings", app);
        window.render_frame(app);
        assert_eq!(window.find(("main-page", 3usize)).bounds().left(), px(0.));
        assert!(window.try_find(("main-page", 0usize)).is_none());
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn preedit_navigation_does_not_dispatch_text_to_the_outgoing_input(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.update(|app| app.set_reduce_motion(false));
    let input = cx
        .update_window(harness.window, |_, window, app| {
            let search = window
                .find_by_label("Search your library")
                .path()
                .last()
                .unwrap()
                .clone();
            window.click(search, app);
            let Some(AnyInputState::Input(input)) = window.focused_input(app) else {
                panic!("focused library input")
            };
            let bounds = window.find_by_label("Search your library").bounds();
            let mut ime = TestInput::new(
                gpui_kit::ElementInputHandler::new(bounds, input.clone()),
                window,
            );
            ime.compose_text(None, "にほん", Some(0..3), app);
            assert_eq!(ime.marked_text_range(app), Some(0..3));
            input
        })
        .unwrap();
    harness.update(cx, |root, window, app| {
        root.navigate(Route::Settings, window, app)
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find(("main-page", 0usize)).is_none());
        assert_eq!(window.find("settings").focused(), Some(true));
        let previous = input.read(app).value().to_string();
        window.input("追加", app);
        assert_eq!(input.read(app).value().as_str(), previous);
        assert!(window.focused_input(app).is_none());
        window.press("shift-tab", app);
        assert_eq!(window.find("review").focused(), Some(true));
    })
    .unwrap();
    harness.close(cx);
}

struct Help;
impl Render for Help {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().id("help-popup").test_support().child("Retained help")
    }
}

struct RetainedPage {
    active: bool,
    calls: Rc<Cell<usize>>,
}
impl Render for RetainedPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let calls = self.calls.clone();
        div()
            .id("retained-pages")
            .tab_group()
            .size_full()
            .when(self.active, |page| {
                page.child(
                    div()
                        .id("help-owner")
                        .tooltip(|_, cx| cx.new(|_| Help).into())
                        .child(
                            style::button("retained-action")
                                .label("Retained action")
                                .on_click(move |_, _, _| calls.set(calls.get() + 1)),
                        ),
                )
            })
            .child(style::button("current-action").label("Current action"))
    }
}

#[gpui_kit::test]
fn open_tooltip_disappears_when_its_owner_unmounts(cx: &mut TestAppContext) {
    cx.update(|app| {
        gpui_kit::init(app);
        style::init(app);
    });
    let view = cx.new(|_| RetainedPage {
        active: true,
        calls: Rc::new(Cell::new(0)),
    });
    let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
    visual.update(|window, app| {
        window.render_frame(app);
        window.hover("retained-action", app);
    });
    visual.executor().advance_clock(Duration::from_secs(1));
    visual.run_until_parked();
    visual.update(|window, app| {
        window.render_frame(app);
        assert!(window.find("help-popup").visible());
        view.update(app, |view, cx| {
            view.active = false;
            cx.notify();
        });
        window.render_frame(app);
        assert!(window.try_find("help-popup").is_none());
    });
}

#[gpui_kit::test]
fn programmatic_navigation_hands_off_focus_immediately(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.update(|app| app.set_reduce_motion(false));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let search = window
            .find_by_label("Search your library")
            .path()
            .last()
            .unwrap()
            .clone();
        window.click(search, app);
        assert_eq!(
            window.find_by_label("Search your library").focused(),
            Some(true)
        );
    })
    .unwrap();
    harness.update(cx, |root, window, app| {
        root.navigate(Route::Settings, window, app)
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find(("main-page", 0usize)).is_none());
        assert_eq!(window.find("settings").focused(), Some(true));
        window.press("shift-tab", app);
        assert_eq!(
            window.find("review").focused(),
            Some(true),
            "Tab remains routed through the fixed header after navigation"
        );
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn fullscreen_navigation_keeps_tab_routed_when_the_header_is_hidden(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness.route(cx, "settings");
    cx.update_window(harness.window, |_, window, app| {
        window.toggle_fullscreen();
        window.render_frame(app);
        assert!(window.is_fullscreen());
    })
    .unwrap();
    harness.update(cx, |root, window, app| {
        root.navigate(Route::Library, window, app)
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("library").is_none(), "header is unmounted");
        window.press("tab", app);
        assert_eq!(
            window.find("library-transfer").focused(),
            Some(true),
            "fullscreen navigation must retain a live Tab dispatch path"
        );
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn actual_navigation_switches_routes_cleanly_and_keeps_header_operable(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.update(|app| app.set_reduce_motion(false));
    let header = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            window.find("settings").bounds()
        })
        .unwrap();
    for (nav, index) in [
        ("settings", 3usize),
        ("review", 2),
        ("library", 0),
        ("cards", 1),
    ] {
        cx.update_window(harness.window, |_, window, app| {
            window.click(nav, app);
            window.render_frame(app);
            assert_eq!(window.find("settings").bounds(), header);
            let page = window.find(("main-page", index)).bounds();
            assert_eq!(page.left(), px(0.));
            assert_eq!(page.right(), window.viewport_size().width);
            assert!(
                (0usize..4)
                    .filter(|id| *id != index)
                    .all(|id| window.try_find(("main-page", id)).is_none())
            );
        })
        .unwrap();
    }
    harness.close(cx);
}

#[gpui_kit::test]
fn unmounted_page_leaves_keyboard_and_pointer_input(cx: &mut TestAppContext) {
    cx.update(|app| {
        gpui_kit::init(app);
        style::init(app);
    });
    let calls = Rc::new(Cell::new(0));
    let view = cx.new(|_| RetainedPage {
        active: true,
        calls: calls.clone(),
    });
    let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
    visual.update(|window, app| {
        window.render_frame(app);
        window.focus_next(app);
        window.render_frame(app);
        window.click("retained-action", app);
    });
    assert_eq!(calls.get(), 1);
    visual.update(|window, app| {
        view.update(app, |view, cx| {
            view.active = false;
            cx.notify();
        });
        window.render_frame(app);
        assert!(
            window.try_find("retained-action").is_none(),
            "inactive controls must unmount immediately"
        );
        window.press("enter", app);
        window.press("space", app);
        // Applications hand focus to the selected page during navigation.
        // Here inspect the low-level tab order independently of that handoff:
        // an inert focused node no longer supplies Root's key context.
        window.focus_next(app);
        window.render_frame(app);
        assert_eq!(window.find("current-action").focused(), Some(true));
    });
    assert_eq!(calls.get(), 1);
    visual.update(|window, app| {
        view.update(app, |view, cx| {
            view.active = true;
            cx.notify();
        });
        window.render_frame(app);
        window.click("retained-action", app);
    });
    assert_eq!(
        calls.get(),
        2,
        "reactivated retained view has fresh handlers"
    );
}

fn main_nav_indicator_quad(window: &Window, primary: gpui_kit::Hsla) -> Option<(f32, f32)> {
    let scale = window.scale_factor();
    window
        .painted_quads()
        .iter()
        .find(|quad| {
            let top = quad.bounds.origin.y.0 / scale;
            let height = quad.bounds.size.height.0 / scale;
            top < crate::ui::caption::CAPTION_HEIGHT
                && (height - 3.0).abs() < 0.25
                && quad.background.as_solid() == Some(primary)
        })
        .map(|quad| {
            (
                quad.bounds.origin.x.0 / scale,
                quad.bounds.size.width.0 / scale,
            )
        })
}

#[gpui_kit::test]
fn nav_indicator_collapses_at_last_tab_when_entering_study(cx: &mut TestAppContext) {
    use gpui_kit::component::ActiveTheme;

    let harness = Harness::open(cx);
    cx.update(|app| app.set_reduce_motion(false));
    harness.route(cx, "settings");
    cx.executor().advance_clock(Duration::from_millis(500));
    let primary = cx.read(|app| app.theme().primary);
    let (settings_center, settings_width) = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let settings = window.find("settings").bounds();
            let (left, width) = main_nav_indicator_quad(window, primary)
                .expect("title bar nav indicator must paint under active Settings tab");
            assert!(
                (left + width * 0.5 - f32::from(settings.center().x)).abs() < 1.5,
                "indicator aligns with Settings tab: ({left}, {width}) vs {settings:?}"
            );
            (f32::from(settings.center().x), width)
        })
        .unwrap();
    harness.update(cx, |root, window, cx| {
        root.navigate(Route::Study("ui-media".into()), window, cx);
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(
            main_nav_indicator_quad(window, primary).is_none(),
            "nav indicator clears when entering Study outside primary tabs (was {settings_center}, {settings_width})"
        );
        assert_motion_frames_stop(window, app);
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn fullscreen_non_study_navigate_and_escape_request_exit(cx: &mut TestAppContext) {
    use gpui_kit::{InputEvent as _, KeyDownEvent, Keystroke};
    use std::sync::{Arc, Mutex};

    let harness = Harness::open(cx);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = requests.clone();
    let events = harness.host.clone();
    let host = DesktopHost::new(
        harness.host.runtime().clone(),
        |task| {
            task();
            Ok(())
        },
        move |action| {
            if let crate::runtime::WindowAction::SetFullscreen(value) = action {
                recorded.lock().unwrap().push(value);
            }
            Ok(())
        },
        move |event| events.emit(event),
    );
    harness.update(cx, |root, window, cx| {
        root.session
            .update(cx, |session, _| session.backend.host = host);
        root.navigate(Route::Study("ui-media".into()), window, cx);
    });
    cx.update_window(harness.window, |_, window, app| {
        window.toggle_fullscreen();
        window.render_frame(app);
        assert!(window.is_fullscreen());
    })
    .unwrap();
    harness.update(cx, |root, window, cx| {
        root.navigate(Route::Library, window, cx);
    });
    harness.drain_callbacks(cx);
    assert_eq!(*requests.lock().unwrap(), vec![Some(false)]);
    requests.lock().unwrap().clear();

    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.dispatch_event(
            KeyDownEvent {
                keystroke: Keystroke::parse_with_os("escape", app.platform_info().os).unwrap(),
                is_held: false,
                prefer_character_input: true,
            }
            .to_platform_input(),
            app,
        );
    })
    .unwrap();
    harness.drain_callbacks(cx);
    assert!(requests.lock().unwrap().is_empty());

    cx.update_window(harness.window, |_, window, app| {
        window.press("escape", app);
    })
    .unwrap();
    harness.drain_callbacks(cx);
    assert_eq!(*requests.lock().unwrap(), vec![Some(false)]);
    harness.close(cx);
}

#[gpui_kit::test]
fn review_return_route_and_top_nav_clears_review_scope(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness.route(cx, "cards");
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| {
            session.start_review(Some("xx".into()), Some("missing-media".into()), cx);
        });
    });
    harness.drain_callbacks(cx);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("review-complete").is_some());
        assert!(window.try_find("review-prompt").is_none());
    })
    .unwrap();
    harness.update(cx, |root, _, cx| {
        assert_eq!(root.route, Route::Review);
        assert_eq!(
            root.session.read(cx).review_return_route,
            Some(Route::Cards)
        );
    });
    harness.route(cx, "library");
    cx.update_window(harness.window, |_, window, app| {
        window.click("review", app);
    })
    .unwrap();
    harness.drain_callbacks(cx);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("review-prompt").is_some());
    })
    .unwrap();
    harness.update(cx, |root, _, cx| {
        assert_eq!(root.route, Route::Review);
        assert_eq!(
            root.session.read(cx).review_return_route,
            Some(Route::Library)
        );
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn session_navigation_helpers_route_and_record_targets(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let target = super::super::session::StudyTarget {
        media_id: "ui-media".into(),
        cue_id: Some("cue-1".into()),
        position_ms: Some(250),
    };
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| {
            session.open_study_at(target.clone(), cx);
        });
        assert_eq!(root.session.read(cx).pending_study_target, Some(target));
    });
    harness.drain_callbacks(cx);
    harness.update(cx, |root, _, cx| {
        assert_eq!(root.route, Route::Study("ui-media".into()));
        assert!(root.session.read(cx).pending_study_target.is_none());
        root.session.update(cx, |session, cx| {
            session.open_settings("ai", cx);
        });
    });
    harness.drain_callbacks(cx);
    harness.update(cx, |root, _, _| {
        assert_eq!(root.route, Route::Settings);
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn settings_nav_indicator_glides_and_settles_on_reduce_motion(cx: &mut TestAppContext) {
    use gpui_kit::component::ActiveTheme;
    let harness = Harness::open(cx);
    harness.route(cx, "settings");
    cx.update(|app| app.set_reduce_motion(false));
    let indicator_bounds = |window: &Window, app: &App| {
        let left = window.find("settings-tab-learning").bounds().left();
        let scale = window.scale_factor();
        let bar = window
            .painted_quads()
            .into_iter()
            .find(|quad| {
                quad.background.as_solid() == Some(app.theme().primary)
                    && (quad.bounds.size.width.0 / scale - 3.).abs() < 0.5
                    && (px(quad.bounds.origin.x.0 / scale) - left).abs() <= px(1.)
            })
            .expect("painted selection bar on the settings rail");
        let top = px(bar.bounds.origin.y.0 / scale);
        (top, top + px(bar.bounds.size.height.0 / scale))
    };
    let (start_indicator, data_tab) = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let indicator = indicator_bounds(window, app);
            let learning = window.find("settings-tab-learning").bounds();
            let data = window.find("settings-tab-data").bounds();
            assert!(
                indicator.0 >= learning.top() && indicator.1 <= learning.bottom(),
                "indicator starts aligned with Learning category: {indicator:?} vs {learning:?}"
            );
            window.click("settings-tab-data", app);
            (indicator, data)
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(60));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let mid = indicator_bounds(window, app);
        assert!(
            mid.0 > start_indicator.0 && mid.1 <= data_tab.bottom() + px(4.),
            "settings nav indicator glides downward with spring motion: {mid:?} between {start_indicator:?} and {data_tab:?}"
        );
        app.set_reduce_motion(true);
        window.render_frame(app);
        let settled = indicator_bounds(window, app);
        assert!(
            settled.0 >= data_tab.top() && settled.1 <= data_tab.bottom(),
            "reduce_motion settles settings nav indicator immediately: {settled:?} vs {data_tab:?}"
        );
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn settings_advanced_retention_expands_directly_below_toggle_and_animates_smoothly(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    harness.route(cx, "settings");
    harness.wait_window(cx, harness.window, "settings learning ready", |window| {
        window.try_find("settings-retention-details").is_some()
            && window.try_find("settings-review-autoplay-audio").is_some()
    });
    cx.update_window(harness.window, |_, window, app| {
        window.pointer_move(point(px(0.), px(0.)), None, app);
        window.render_frame(app);
    })
    .unwrap();
    cx.update(|app| app.set_reduce_motion(false));
    let (toggle_bounds, switch_closed_top) = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            assert_motion_frames_stop(window, app);
            assert!(window.try_find("settings-retentionInput").is_none());
            let toggle = window.find("settings-retention-details").bounds();
            let switch_top = window.find("settings-review-autoplay-audio").bounds().top();
            assert!(
                toggle.bottom() <= switch_top,
                "autoplay switch sits beneath the advanced toggle when collapsed"
            );
            window.click("settings-retention-details", app);
            window.pointer_move(point(px(0.), px(0.)), None, app);
            (toggle, switch_top)
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(120));
    let mid_switch_top = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let input = window.find("settings-retentionInput").bounds();
            let mid_top = window.find("settings-review-autoplay-audio").bounds().top();
            assert!(
                toggle_bounds.bottom() <= input.top(),
                "retention input must expand directly below the toggle button: {toggle_bounds:?} vs {input:?}"
            );
            assert!(
                mid_top > switch_closed_top,
                "autoplay switch must glide downward during expansion: {mid_top:?} > {switch_closed_top:?}"
            );
            mid_top
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(300));
    let switch_expanded_top = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let toggle = window.find("settings-retention-details").bounds();
            let input = window.find("settings-retentionInput").bounds();
            let expanded_top = window.find("settings-review-autoplay-audio").bounds().top();
            assert!(
                mid_switch_top < expanded_top,
                "mid-flight switch top must be strictly between closed and expanded: {switch_closed_top:?} < {mid_switch_top:?} < {expanded_top:?}"
            );
            assert!(
                toggle.bottom() <= input.top() && input.bottom() <= expanded_top,
                "expanded details must sit directly beneath the toggle and above the autoplay switch: toggle={toggle:?}, input={input:?}, switch_top={expanded_top:?}"
            );
            assert_motion_frames_stop(window, app);
            window.click("settings-retention-details", app);
            window.pointer_move(point(px(0.), px(0.)), None, app);
            assert!(
                window.try_find("settings-retentionInput").is_none(),
                "collapsing must unmount the interactive input immediately"
            );
            expanded_top
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(90));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let collapsing_top = window.find("settings-review-autoplay-audio").bounds().top();
        assert!(
            collapsing_top > switch_closed_top && collapsing_top < switch_expanded_top,
            "autoplay switch must glide back upward during collapse: {collapsing_top:?} between {switch_closed_top:?} and {switch_expanded_top:?}"
        );
        app.set_reduce_motion(true);
        window.render_frame(app);
        assert_eq!(
            window.find("settings-review-autoplay-audio").bounds().top(),
            switch_closed_top
        );
        assert_motion_frames_stop(window, app);
    })
    .unwrap();

    // Custom saved retention starts expanded but can still be collapsed and re-expanded.
    cx.update_window(harness.window, |_, window, app| {
        window.click("settings-retention-details", app);
        window.click("settings-retentionInput", app);
        window.press("ctrl-a", app);
        window.input("88", app);
        window.press("tab", app);
    })
    .unwrap();
    harness.wait(cx, "custom retention saved", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| (snapshot.settings.retention - 0.88).abs() < 0.001)
    });
    harness.route(cx, "library");
    harness.route(cx, "settings");
    harness.wait_window(
        cx,
        harness.window,
        "custom retention starts open",
        |window| {
            window
                .try_find("settings-retentionInput")
                .is_some_and(|node| node.value() == Some("88"))
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("settings-retention-details", app);
        assert!(
            window.try_find("settings-retentionInput").is_none(),
            "custom retention details must still collapse when the toggle is clicked"
        );
        window.click("settings-retention-details", app);
        assert!(window.try_find("settings-retentionInput").is_some());
    })
    .unwrap();
    harness.close(cx);
}

struct DisclosureAndSegmentedFixture {
    open: bool,
    selected: usize,
}
impl Render for DisclosureAndSegmentedFixture {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let marker = gpui_kit::hsla(0.55, 0.7, 0.45, 1.0);
        let content = self.open.then(|| {
            div()
                .id("fixture-collapsible-body")
                .test_support()
                .w_full()
                .h(px(120.))
                .bg(marker)
                .child(style::button("fixture-collapsible-action").label("Inside"))
                .into_any_element()
        });
        let owner = cx.entity().downgrade();
        div()
            .flex()
            .flex_col()
            .p_4()
            .gap_3()
            .child(
                style::SegmentedControl::new("fixture-segmented")
                    .self_start()
                    .options([
                        style::SegmentedOption::new("seg-opt-0", "First"),
                        style::SegmentedOption::new("seg-opt-1", "Second"),
                        style::SegmentedOption::new("seg-opt-2", "Third option"),
                    ])
                    .selected_index(Some(self.selected))
                    .on_select(move |ix, _, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            this.selected = ix;
                            cx.notify();
                        });
                    }),
            )
            .children(crate::ui::motion_controls::collapsible_reveal(
                "fixture-collapsible",
                content,
                false,
                window,
                cx,
            ))
            .child(
                div()
                    .id("fixture-follower")
                    .test_support()
                    .h(px(24.))
                    .w_full(),
            )
    }
}

fn segmented_indicator_quad(window: &Window, primary: gpui_kit::Hsla) -> Option<(f32, f32)> {
    let scale = window.scale_factor();
    window
        .painted_quads()
        .iter()
        .find(|quad| {
            let height = quad.bounds.size.height.0 / scale;
            (height - 2.5).abs() < 0.25 && quad.background.as_solid() == Some(primary)
        })
        .map(|quad| {
            (
                quad.bounds.origin.x.0 / scale,
                quad.bounds.size.width.0 / scale,
            )
        })
}

#[gpui_kit::test]
fn collapsible_reveal_and_segmented_control_animate_and_settle_on_reduce_motion(
    cx: &mut TestAppContext,
) {
    use gpui_kit::component::ActiveTheme;

    cx.update(|app| {
        gpui_kit::init(app);
        style::init(app);
        app.set_reduce_motion(false);
    });
    let view = cx.new(|_| DisclosureAndSegmentedFixture {
        open: false,
        selected: 0,
    });
    let (_, visual) = cx.add_window_view(|window, app| Root::new(view.clone(), window, app));
    let (closed_follower_top, initial_indicator_left, opt2_bounds, primary) =
        visual.update(|window, app| {
            window.pointer_move(point(px(600.), px(500.)), None, app);
            window.render_frame(app);
            assert_motion_frames_stop(window, app);
            let primary = app.theme().primary;
            let opt0 = window.find("seg-opt-0").bounds();
            let opt2 = window.find("seg-opt-2").bounds();
            let (ind_left, ind_width) = segmented_indicator_quad(window, primary)
                .expect("segmented control must paint its active indicator");
            let ind_center = ind_left + ind_width * 0.5;
            assert!(
                (ind_center - f32::from(opt0.center().x)).abs() < 1.0
                    && ind_width >= f32::from(opt0.size.width),
                "indicator starts centered under option 0: ({ind_left}, {ind_width}) vs {opt0:?}"
            );
            let follower_top = window.find("fixture-follower").bounds().top();
            view.update(app, |state, cx| {
                state.open = true;
                state.selected = 2;
                cx.notify();
            });
            window.render_frame(app);
            (follower_top, ind_left, opt2, primary)
        });
    visual.executor().advance_clock(Duration::from_millis(80));
    let mid_follower_top = visual.update(|window, app| {
        window.render_frame(app);
        let (mid_ind_left, _) = segmented_indicator_quad(window, primary)
            .expect("indicator painted while gliding");
        assert!(
            mid_ind_left > initial_indicator_left && mid_ind_left < f32::from(opt2_bounds.left()),
            "segmented indicator glides horizontally: {mid_ind_left} between {initial_indicator_left} and {:?}",
            opt2_bounds.left()
        );
        let follower_top = window.find("fixture-follower").bounds().top();
        assert!(
            follower_top > closed_follower_top && follower_top < closed_follower_top + px(120.),
            "collapsible pushes follower smoothly: {follower_top:?} vs {closed_follower_top:?}"
        );
        let marker = gpui_kit::hsla(0.55, 0.7, 0.45, 1.0);
        let scale = window.scale_factor();
        let body_quad = window
            .painted_quads()
            .into_iter()
            .find(|quad| quad.background.as_solid() == Some(marker))
            .expect("collapsible body painted");
        assert_eq!(
            body_quad.background.as_solid().unwrap().a,
            1.0,
            "collapsible reveal stays opaque without alpha bleed"
        );
        assert!(
            body_quad.content_mask.bounds.size.height.0 < 120. * scale,
            "collapsible content mask clips mid-reveal"
        );
        // Reverse collapsible mid-flight.
        view.update(app, |state, cx| {
            state.open = false;
            cx.notify();
        });
        window.render_frame(app);
        assert!(
            window.try_find("fixture-collapsible-action").is_none(),
            "closing mid-flight unmounts interactive child immediately"
        );
        assert_eq!(
            window.find("fixture-follower").bounds().top(),
            follower_top,
            "mid-flight reversal starts from displayed height without jumping"
        );
        follower_top
    });
    visual.executor().advance_clock(Duration::from_millis(50));
    visual.update(|window, app| {
        window.render_frame(app);
        let reversing_top = window.find("fixture-follower").bounds().top();
        assert!(
            reversing_top >= closed_follower_top && reversing_top < mid_follower_top,
            "mid-flight reversal moves smoothly back toward closed: {reversing_top:?} < {mid_follower_top:?}"
        );
        app.set_reduce_motion(true);
        window.render_frame(app);
        assert_eq!(
            window.find("fixture-follower").bounds().top(),
            closed_follower_top
        );
        let (settled_left, settled_width) = segmented_indicator_quad(window, primary)
            .expect("indicator painted after reduce_motion settle");
        let settled_center = settled_left + settled_width * 0.5;
        assert!(
            (settled_center - f32::from(opt2_bounds.center().x)).abs() < 1.0
                && settled_width >= f32::from(opt2_bounds.size.width),
            "reduce_motion settles segmented indicator centered under option 2: ({settled_left}, {settled_width}) vs {opt2_bounds:?}"
        );
        assert_motion_frames_stop(window, app);
    });
}

#[gpui_kit::test]
fn notebook_card_details_expands_and_collapses_smoothly(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness.route(cx, "cards");
    harness.wait_window(cx, harness.window, "notebook card ready", |window| {
        window.try_find(("card-details", 0usize)).is_some()
            && window.try_find(("card-source", 0usize)).is_some()
    });
    cx.update_window(harness.window, |_, window, app| {
        window.pointer_move(point(px(0.), px(0.)), None, app);
        window.render_frame(app);
    })
    .unwrap();
    cx.update(|app| app.set_reduce_motion(false));
    let closed_footer_top = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            assert_motion_frames_stop(window, app);
            assert!(window.try_find(("example-move", 0usize)).is_none());
            let top = window.find(("card-source", 0usize)).bounds().top();
            window.click(("card-details", 0usize), app);
            window.pointer_move(point(px(0.), px(0.)), None, app);
            top
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(120));
    let mid_footer_top = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            assert!(window.try_find(("example-move", 0usize)).is_some());
            let top = window.find(("card-source", 0usize)).bounds().top();
            assert!(
                top > closed_footer_top,
                "card footer glides downward while details expand: {top:?} > {closed_footer_top:?}"
            );
            top
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(300));
    let expanded_footer_top = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let top = window.find(("card-source", 0usize)).bounds().top();
            assert!(
                top > mid_footer_top,
                "mid-flight footer position is strictly between closed and expanded: {closed_footer_top:?} < {mid_footer_top:?} < {top:?}"
            );
            assert_motion_frames_stop(window, app);
            window.click(("card-details", 0usize), app);
            window.pointer_move(point(px(0.), px(0.)), None, app);
            assert!(
                window.try_find(("example-move", 0usize)).is_none(),
                "collapsing notebook details unmounts interactive controls immediately"
            );
            top
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(90));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let top = window.find(("card-source", 0usize)).bounds().top();
        assert!(
            top > closed_footer_top && top < expanded_footer_top,
            "card footer glides back upward during collapse: {top:?} between {closed_footer_top:?} and {expanded_footer_top:?}"
        );
        app.set_reduce_motion(true);
        window.render_frame(app);
        assert_eq!(
            window.find(("card-source", 0usize)).bounds().top(),
            closed_footer_top
        );
        assert_motion_frames_stop(window, app);
    })
    .unwrap();
    harness.close(cx);
}
