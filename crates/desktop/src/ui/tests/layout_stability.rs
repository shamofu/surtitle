// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::application::operations::OperationContext;

fn geometry(
    harness: &Harness,
    cx: &mut TestAppContext,
    ids: &[&'static str],
) -> Vec<Bounds<gpui_kit::Pixels>> {
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        ids.iter().map(|id| window.find(*id).bounds()).collect()
    })
    .unwrap()
}

#[gpui_kit::test]
fn background_activity_keeps_header_controls_in_place(cx: &mut TestAppContext) {
    for (locale, width) in [
        ("en", 1600.),
        ("ja", 1600.),
        ("en", 900.),
        ("ja", 900.),
        ("en", 720.),
        ("ja", 720.),
    ] {
        let harness = Harness::open(cx);
        let mut settings = harness.state.settings().unwrap();
        settings.locale = locale.into();
        commands::models::update_settings(&harness.state, settings).unwrap();
        harness.update(cx, |root, _, cx| {
            root.session.update(cx, |session, cx| session.refresh(cx));
        });
        harness.wait(cx, "requested locale", |root, app| {
            root.session
                .read(app)
                .snapshot
                .as_ref()
                .unwrap()
                .settings
                .locale
                == locale
        });
        cx.simulate_window_resize(harness.window, size(px(width), px(1000.)));
        let ids = [
            "activity",
            "locale-toggle",
            "theme-toggle",
            "library",
            "review",
        ];
        let before = geometry(&harness, cx, &ids);
        let registry = harness.state.test_operations();
        let operation = registry
            .start(
                "tool_check",
                "Geometry fixture",
                OperationContext::default(),
            )
            .unwrap();
        harness.wait(cx, "running activity", |root, app| {
            root.session
                .read(app)
                .operations
                .iter()
                .any(|operation| operation.status == "running")
        });
        let during = geometry(&harness, cx, &ids);
        assert_eq!(
            before, during,
            "{locale} at {width}px: starting background work moved header controls"
        );
        cx.update_window(harness.window, |_, window, _| {
            let label = window.find("activity").label().unwrap().to_owned();
            assert!(
                label.contains('1'),
                "activity still announces the real running count: {label}"
            );
        })
        .unwrap();
        let extra = (0..9)
            .map(|_| {
                registry
                    .start("tool_check", "Counter fixture", OperationContext::default())
                    .unwrap()
            })
            .collect::<Vec<_>>();
        harness.wait(cx, "two-digit activity count", |root, app| {
            root.session
                .read(app)
                .operations
                .iter()
                .filter(|operation| operation.status == "running")
                .count()
                == 10
        });
        assert_eq!(
            before,
            geometry(&harness, cx, &ids),
            "{locale} at {width}px: two-digit count moved header controls"
        );
        harness.update(cx, |root, _, cx| {
            root.session.update(cx, |session, cx| {
                session.error = Some("Fixture refresh failure".into());
                cx.notify();
            });
            cx.notify();
        });
        assert_eq!(
            before,
            geometry(&harness, cx, &ids),
            "{locale} at {width}px: failure indicator moved header controls"
        );
        harness.update(cx, |root, _, cx| {
            root.session.update(cx, |session, cx| {
                session.error = None;
                cx.notify();
            });
        });
        for operation in extra {
            operation.finish(&Ok(()), false, None);
        }
        operation.finish(&Ok(()), false, None);
        harness.wait(cx, "completed activity", |root, app| {
            root.session
                .read(app)
                .operations
                .iter()
                .all(|operation| operation.status != "running")
        });
        assert_eq!(
            before,
            geometry(&harness, cx, &ids),
            "{locale} at {width}px: completion moved header controls"
        );
        harness.close(cx);
    }
}

#[gpui_kit::test]
fn phrase_due_count_does_not_move_export_or_review_controls(cx: &mut TestAppContext) {
    for (locale, width) in [("en", 1600.), ("ja", 900.)] {
        let harness = Harness::open(cx);
        let mut settings = harness.state.settings().unwrap();
        settings.locale = locale.into();
        commands::models::update_settings(&harness.state, settings).unwrap();
        harness.update(cx, |root, _, cx| {
            root.session.update(cx, |session, cx| session.refresh(cx))
        });
        harness.wait(cx, "requested locale", |root, app| {
            root.session
                .read(app)
                .snapshot
                .as_ref()
                .unwrap()
                .settings
                .locale
                == locale
        });
        cx.simulate_window_resize(harness.window, size(px(width), px(1000.)));
        harness.route(cx, "cards");
        let ids = [
            "cards-export",
            "cards-review",
            "card-language",
            "card-search",
        ];
        let before = geometry(&harness, cx, &ids);
        harness.replace_card(cx, |card| card.due_at = "2099-01-01T00:00:00Z".into());
        assert_eq!(
            before,
            geometry(&harness, cx, &ids),
            "{locale} at {width}px: removing the last due count shifted controls"
        );
        harness.replace_card(cx, |card| card.due_at = "2000-01-01T00:00:00Z".into());
        assert_eq!(
            before,
            geometry(&harness, cx, &ids),
            "{locale} at {width}px: restoring the due count shifted controls"
        );
        harness.close(cx);
    }
}

#[gpui_kit::test]
fn operation_progress_and_completion_preserve_the_neighbor_action(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let registry = harness.state.test_operations();
    let operation = registry
        .start(
            "preparation",
            "Current media preparation",
            OperationContext {
                media_id: Some("ui-media"),
                ..Default::default()
            },
        )
        .unwrap();
    let id = operation.reporter().id().to_owned();
    harness.route(cx, "activity");
    let dialog = harness.activity_window(cx);
    let row = format!("local-operation-{id}");
    let open = format!("open-operation-{id}");
    harness.wait_window(cx, dialog, "preparation row", |window| {
        window.try_find(row.clone()).is_some()
    });
    let before = cx
        .update_window(dialog, |_, window, app| {
            window.render_frame(app);
            (
                window.find(row.clone()).bounds(),
                window.find(open.clone()).bounds(),
            )
        })
        .unwrap();
    operation.reporter().progress(
        "downloading",
        Some(9_999_999_999),
        Some(10_000_000_000),
        Some("bytes"),
    );
    harness.wait_window(cx, dialog, "progress received", |window| {
        window
            .find(row.clone())
            .label()
            .unwrap()
            .contains("9999999999")
    });
    cx.update_window(dialog, |_, window, app| {
        window.render_frame(app);
        assert_eq!(
            (
                window.find(row.clone()).bounds(),
                window.find(open.clone()).bounds()
            ),
            before
        );
    })
    .unwrap();
    operation.finish::<()>(
        &Err(anyhow::anyhow!("A detailed fixture failure. ".repeat(35))),
        false,
        None,
    );
    harness.wait_window(cx, dialog, "terminal operation", |window| {
        window.find(row.clone()).label().unwrap().contains("Failed")
    });
    cx.update_window(dialog, |_, window, app| {
        window.render_frame(app);
        assert_eq!(
            (
                window.find(row.clone()).bounds(),
                window.find(open.clone()).bounds()
            ),
            before,
            "terminal error or disappearing Cancel shifted the neighboring action"
        );
        assert!(
            window
                .try_find(format!("cancel-operation-{id}"))
                .is_none_or(|button| !button.visible())
        );
        assert!(
            window
                .find(row.clone())
                .label()
                .unwrap()
                .contains("detailed fixture failure"),
            "full failure is retained in accessible content"
        );
        let error_body = format!("operation-error-body-{id}");
        let scroll = format!("operation-details-{id}");
        let text_before = window.find(error_body.clone()).bounds();
        let viewport = window.find(scroll.clone()).bounds();
        assert!(
            text_before.size.height > viewport.size.height,
            "the long error must retain its full text extent"
        );
        window.scroll(
            scroll.clone(),
            ScrollDelta::Pixels(point(px(0.), px(-100.))),
            app,
        );
        assert!(
            window.find(error_body).bounds().origin.y < text_before.origin.y,
            "the complete error remains readable by scrolling"
        );
        assert_eq!(window.find(scroll).bounds(), viewport);
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn discard_confirmation_preserves_its_target_and_announces_the_current_action(
    cx: &mut TestAppContext,
) {
    for locale in ["en", "ja"] {
        let harness = Harness::open(cx);
        let mut settings = harness.state.settings().unwrap();
        settings.locale = locale.into();
        commands::models::update_settings(&harness.state, settings).unwrap();
        harness.update(cx, |root, _, cx| {
            root.session.update(cx, |session, cx| session.refresh(cx))
        });
        harness.wait(cx, "requested locale", |root, app| {
            root.session
                .read(app)
                .snapshot
                .as_ref()
                .unwrap()
                .settings
                .locale
                == locale
        });
        harness.route(cx, "activity");
        let dialog = harness.activity_window(cx);
        harness.wait_window(cx, dialog, "saved unfinished flow", |window| {
            window.try_find("discard-ui-flow").is_some()
        });
        cx.update_window(dialog, |_, window, app| {
            window.render_frame(app);
            let before = window.find("discard-ui-flow").bounds();
            let neighbor = window.find("resume-ui-flow").bounds();
            window.click("discard-ui-flow", app);
            window.render_frame(app);
            assert_eq!(
                window.find("discard-ui-flow").bounds(),
                before,
                "confirmation target moved in {locale}"
            );
            assert_eq!(window.find("resume-ui-flow").bounds(), neighbor);
            assert_eq!(
                window.find("discard-ui-flow").label(),
                Some(if locale == "ja" {
                    "入力を完全に破棄"
                } else {
                    "Confirm discard input"
                })
            );
            assert_eq!(
                window
                    .find_all_by_role(gpui_kit::Role::Button)
                    .iter()
                    .filter(|node| node.label()
                        == Some(if locale == "ja" {
                            "入力を完全に破棄"
                        } else {
                            "Confirm discard input"
                        }))
                    .count(),
                1,
                "only the active accessible action exists"
            );
        })
        .unwrap();
        harness.close(cx);
    }
}

#[gpui_kit::test]
fn attention_indicator_and_error_dismiss_keep_header_controls_in_place(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let ids = [
        "activity",
        "locale-toggle",
        "theme-toggle",
        "library",
        "review",
    ];
    let before = geometry(&harness, cx, &ids);
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| {
            let mut snapshot = commands::ai::get_app_snapshot(&harness.state).unwrap();
            snapshot.jobs.push(crate::application::ai::JobSummary {
                provider: surtitle_core::AiProvider::Vertex,
                id: "attention-job".into(),
                media_id: Some("ui-media".into()),
                kind: "translate".into(),
                status: "paused".into(),
                progress: 0.5,
                request_counts: Default::default(),
                execution_outcome: None,
                message: None,
                created_at: "2026-01-01T00:00:00Z".into(),
                pending_results: 2,
                transcript_review: false,
                has_transcript_result: false,
                needs_attention: true,
                result_state: "pending_review".into(),
                issue: None,
                automatic_transcript: false,
                transcription_ranges: vec![],
                retry: None,
                pacing: None,
            });
            session.snapshot = Some(std::sync::Arc::new(snapshot));
            let status = super::super::activity_window::ActivityStatus::read(session);
            assert_eq!(status.attention, 1);
            assert!(status.label(session).contains("1 items need attention"));
            cx.notify();
        });
    });
    assert_eq!(before, geometry(&harness, cx, &ids));

    harness.update(cx, |root, _, cx| {
        root.error = Some("Shell error".into());
        root.session.update(cx, |session, cx| {
            session.error = Some("Session error".into());
            cx.notify();
        });
        cx.notify();
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("dismiss-error", app);
        window.render_frame(app);
        assert!(window.try_find("dismiss-error").is_none());
    })
    .unwrap();
    harness.update(cx, |root, window, cx| {
        assert_eq!(root.error, None);
        assert_eq!(root.session.read(cx).error, None);
        root.error = Some("Cleared by navigate".into());
        root.navigate(Route::Cards, window, cx);
        assert_eq!(root.error, None);
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn back_to_study_appears_after_studying_and_clears_after_restore(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("back-to-study").is_none());
    })
    .unwrap();
    harness.update(cx, |root, window, cx| {
        root.navigate(Route::Study("ui-media".into()), window, cx);
        root.navigate(Route::Cards, window, cx);
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.find("back-to-study").visible());
    })
    .unwrap();
    cx.simulate_window_resize(harness.window, size(px(720.), px(1000.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("back-to-study").is_none());
    })
    .unwrap();
    cx.simulate_window_resize(harness.window, size(px(1600.), px(1000.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("back-to-study", app);
    })
    .unwrap();
    let flush = harness.update(cx, |root, _, cx| {
        assert_eq!(root.route, Route::Study("ui-media".into()));
        root.flush_all(FlushPurpose::Restore, cx)
    });
    let flushed = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = flushed.clone();
    cx.spawn(async move |_| {
        flush.await.unwrap();
        flag.set(true);
    })
    .detach();
    harness.wait(cx, "restore flush drained", |_, _| flushed.get());
    harness.update(cx, |root, window, cx| {
        drop(root.reset_after_restore(window, cx).unwrap());
        root.resume(cx);
    });
    harness.wait(cx, "restored snapshot", |root, app| {
        root.session.read(app).snapshot.is_some()
    });
    harness.update(cx, |root, window, cx| {
        assert!(root.session.read(cx).pending_study_target.is_none());
        assert!(root.session.read(cx).study_memo.is_none());
        assert!(root.session.read(cx).review_return_route.is_none());
        root.navigate(Route::Cards, window, cx);
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("back-to-study").is_none());
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn settings_controls_keep_intrinsic_widths_on_wide_viewport(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.simulate_window_resize(harness.window, size(px(1600.), px(1000.)));
    harness.route(cx, "settings");
    harness.wait_window(cx, harness.window, "settings learning controls", |window| {
        window
            .try_find("settings-review-autoplay-audio")
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(
            window.find("settings-review-autoplay-audio").bounds().size.width < px(420.),
            "autoplay switch must not stretch full card width: {:?}",
            window.find("settings-review-autoplay-audio").bounds()
        );
        assert!(
            window.find("settings-sentence-pause").bounds().size.width < px(420.),
            "sentence-pause switch must not stretch full card width: {:?}",
            window.find("settings-sentence-pause").bounds()
        );
        assert!(
            window.find("setting-captionGapMode").bounds().size.width < px(520.),
            "captionGapMode segmented control must not stretch full card width: {:?}",
            window.find("setting-captionGapMode").bounds()
        );

        window.click("settings-tab-appearance", app);
        window.render_frame(app);
        assert!(
            window.find("setting-locale").bounds().size.width < px(320.),
            "locale segmented control must keep intrinsic width: {:?}",
            window.find("setting-locale").bounds()
        );
        assert!(
            window.find("setting-theme").bounds().size.width < px(420.),
            "theme segmented control must keep intrinsic width: {:?}",
            window.find("setting-theme").bounds()
        );
        assert!(
            window.find("setting-motionPreference").bounds().size.width < px(520.),
            "motionPreference segmented control must keep intrinsic width: {:?}",
            window.find("setting-motionPreference").bounds()
        );

        window.click("settings-tab-ai", app);
        window.render_frame(app);
        assert!(
            window.find("setting-activeProvider").bounds().size.width < px(320.),
            "activeProvider segmented control must keep intrinsic width: {:?}",
            window.find("setting-activeProvider").bounds()
        );
        assert!(
            window.find("vertex-credential-import").bounds().size.width < px(420.),
            "vertex-credential-import button must keep intrinsic width: {:?}",
            window.find("vertex-credential-import").bounds()
        );
        assert!(
            window.find("vertex-recommended-models").bounds().size.width < px(460.),
            "vertex-recommended-models button must keep intrinsic width: {:?}",
            window.find("vertex-recommended-models").bounds()
        );
        assert!(
            window.find("model-discovery").bounds().size.width < px(420.),
            "model-discovery button must keep intrinsic width: {:?}",
            window.find("model-discovery").bounds()
        );

        window.click("settings-tab-data", app);
        window.render_frame(app);
        let transfer = window.find("settings-transfer").bounds();
        let recovery = window.find("settings-recovery").bounds();
        assert!(
            transfer.size.width < px(360.) && recovery.size.width < px(360.),
            "data panel buttons must keep intrinsic widths: transfer={transfer:?}, recovery={recovery:?}"
        );
        assert!(
            (transfer.origin.y - recovery.origin.y).abs() < px(2.),
            "data panel buttons should sit on one action row on wide viewports: transfer={transfer:?}, recovery={recovery:?}"
        );
    })
    .unwrap();
    harness.close(cx);
}
