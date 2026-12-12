// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::application::operations::OperationContext;
use gpui_kit::component::ActiveTheme;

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
fn page_headings_search_rows_and_lists_follow_their_layout_gutters(cx: &mut TestAppContext) {
    for (locale, library_label, notebook_label, settings_label) in [
        ("en", "Library", "Study notebook", "Settings"),
        ("ja", "作品", "学習ノート", "設定"),
    ] {
        let harness = Harness::open(cx);
        let mut settings = harness.state.settings().unwrap();
        settings.locale = locale.into();
        commands::models::update_settings(&harness.state, settings).unwrap();
        harness.update(cx, |root, _, cx| {
            root.session.update(cx, |session, cx| session.refresh(cx));
        });
        harness.wait(cx, "page gutter fixture locale", |root, app| {
            root.session.read(app).text("ja", "en") == locale
        });
        for (width, height) in [(840., 443.), (1024., 720.), (1600., 1000.)] {
            cx.simulate_window_resize(harness.window, size(px(width), px(height)));
            harness.route(cx, "library");
            let library = page_gutter(
                &harness,
                cx,
                "library-title",
                library_label,
                "library-search-row",
                "library-search-frame",
                "library-media",
            );
            let centered_gutter = px(((width - style::WORKSPACE_MAX_WIDTH) * 0.5).max(24.));
            assert_eq!(library, centered_gutter, "{locale} at {width}px");

            harness.route(cx, "cards");
            harness.route(cx, "notebook-cards");
            let notebook = page_gutter(
                &harness,
                cx,
                "notebook-title",
                notebook_label,
                "notebook-search-row",
                "card-search",
                "notebook-cards-list",
            );
            assert_eq!(notebook, centered_gutter, "{locale} at {width}px");

            harness.route(cx, "settings");
            let values = geometry(
                &harness,
                cx,
                &[
                    "settings-title",
                    "settings-tab-learning",
                    "settings-section-learning",
                    "settings-section-appearance",
                ],
            );
            let [heading, tab, learning, appearance]: [_; 4] = values.try_into().unwrap();
            cx.update_window(harness.window, |_, window, _| {
                assert_eq!(window.find("settings-title").label(), Some(settings_label));
                assert_eq!(heading.left(), centered_gutter, "{locale} at {width}px");
            })
            .unwrap();
            assert_eq!(learning.left(), appearance.left());
            if width < 860. {
                assert_eq!(tab.left(), heading.left());
                assert_eq!(learning.left(), heading.left());
                assert!(tab.bottom() < learning.top());
            } else {
                assert!(learning.left() >= tab.right() + px(8.));
                assert_eq!(tab.left(), heading.left());
            }
        }
        harness.close(cx);
    }
}

fn page_gutter(
    harness: &Harness,
    cx: &mut TestAppContext,
    title: &'static str,
    label: &str,
    search_row: &'static str,
    search_field: &'static str,
    list: &'static str,
) -> gpui_kit::Pixels {
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let title = window.find(title);
        assert_eq!(title.label(), Some(label));
        let search_row = window.find(search_row).bounds();
        let search_field = window.find(search_field).bounds();
        let list = window.find(list).bounds();
        assert_eq!(title.bounds().left(), search_row.left());
        assert_eq!(search_row.left(), list.left());
        assert_eq!(search_row.right(), list.right());
        assert!(search_field.left() >= search_row.left());
        assert!(search_field.right() <= search_row.right() + px(1.));
        list.left()
    })
    .unwrap()
}

#[gpui_kit::test]
fn transfer_wraps_the_full_export_path_and_announces_the_error(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let view = harness.update(cx, |root, window, cx| {
        let dialog = transfer::open(
            cx.entity().downgrade(),
            root.session.clone(),
            None,
            window,
            cx,
        );
        root.modals.update(cx, |modals, cx| {
            modals.open_primary(modals::ActiveModal::Transfer(dialog.clone()), window, cx);
        });
        dialog
    });
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    let path = format!(
        r"C:\書き出し\{}\lesson-final.json",
        "LongUnbrokenFolder".repeat(9)
    );
    let error = format!("Could not save the backup.\n{path}\n読み取り専用です。");
    cx.update(|app| {
        view.update(app, |view, cx| {
            view.finish(Ok(transfer::Outcome::Exported(vec![path.clone()])), cx);
            view.finish(Err(error.clone()), cx);
        });
    });
    for (width, stacked) in [(390., true), (720., false)] {
        cx.simulate_window_resize(harness.window, size(px(width), px(920.)));
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let destination = window.find(("export-path", 0usize)).bounds();
            let reveal = window.find(("reveal-export", 0usize)).bounds();
            let message = window.find("transfer-error").bounds();
            for bounds in [destination, reveal, message] {
                assert!(
                    bounds.left() >= px(0.) && bounds.right() <= px(width),
                    "{bounds:?}"
                );
            }
            assert!(destination.size.height > px(38.), "{destination:?}");
            if stacked {
                assert!(
                    reveal.top() >= destination.bottom(),
                    "{reveal:?} {destination:?}"
                );
            } else {
                assert!(
                    reveal.left() >= destination.right(),
                    "{reveal:?} {destination:?}"
                );
            }
            assert!(message.size.height > destination.size.height, "{message:?}");
        })
        .unwrap();
    }
    cx.update_window(harness.window, |_, window, app| {
        let destination = window.find(("export-path", 0usize));
        assert_eq!(destination.role(), Some(gpui_kit::Role::Label));
        assert_eq!(destination.value(), Some(path.as_str()));
        let alert = window.find("transfer-error");
        assert_eq!(alert.role(), Some(gpui_kit::Role::Alert));
        assert_eq!(alert.label(), Some(error.as_str()));
        assert!(modals::request_close(window, app));
    })
    .unwrap();
    harness.wait(cx, "transfer modal closed", |root, app| {
        !root.modals.read(app).is_open()
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn long_work_title_wraps_in_the_notebook_and_on_return_from_review(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let db = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = db.media("ui-media").unwrap();
    media.title = format!("{} 最後の行", "LongUnbrokenMediaFilename".repeat(10));
    db.put_media(&media).unwrap();
    db.delete_card("ui-card").unwrap();
    let cues = db.list_segments(&media.id).unwrap();
    db.capture_candidate(&cues[..1], None).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    harness.wait(
        cx,
        "captured candidate in the refreshed snapshot",
        |root, app| {
            root.session
                .read(app)
                .snapshot
                .as_ref()
                .is_some_and(|s| !s.candidates.is_empty())
        },
    );
    cx.simulate_window_resize(harness.window, size(px(840.), px(443.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait(cx, "opened source", |root, _| {
        root.route == Route::Study(media.id.clone())
    });
    harness.route(cx, "cards");
    harness.wait_window(cx, harness.window, "candidate source heading", |w| {
        w.try_find("notebook-source-title")
            .is_some_and(|n| n.label() == Some(media.title.as_str()))
    });
    let assert_wrap = |harness: &Harness, cx: &mut TestAppContext, id: &'static str| {
        let bounds = geometry(harness, cx, &[id])[0];
        assert!(
            bounds.left() >= px(0.) && bounds.right() <= px(840.),
            "{id}: {bounds:?}"
        );
        assert!(bounds.size.height > px(38.), "{id}: {bounds:?}");
    };
    assert_wrap(&harness, cx, "notebook-source-title");
    harness.route(cx, "review");
    let return_label = format!("Return to {}", media.title);
    harness.wait_window(cx, harness.window, "named return action", |w| {
        w.try_find("review-library")
            .is_some_and(|n| n.label() == Some(return_label.as_str()))
    });
    assert_wrap(&harness, cx, "review-library");
    harness.close(cx);
}

#[gpui_kit::test]
fn compact_review_keeps_the_next_action_visible_for_a_long_phrase(cx: &mut TestAppContext) {
    for rating in ["again", "hard", "good", "easy"] {
        let harness = Harness::open(cx);
        let card = harness.replace_card(cx, |card| {
            card.term = "LongEnglishIdentifierWithoutSpaces".repeat(26);
            card.example = card.term.clone();
            card.meaning = "長い意味の最後まで読めます。".repeat(30);
        });
        cx.simulate_window_resize(harness.window, size(px(840.), px(443.)));
        harness.route(cx, "review");
        cx.update_window(harness.window, |_, w, app| {
            w.render_frame(app);
            let reveal = w.find("review-reveal").bounds();
            assert!(
                reveal.top() >= px(0.) && reveal.bottom() <= px(443.),
                "{reveal:?}"
            );
            w.press("space", app);
            let meaning = w.find("review-meaning").bounds();
            assert!(
                meaning.top() >= px(0.) && meaning.top() < w.find("good").bounds().top(),
                "{meaning:?}"
            );
            keyboard::tab_to(w, app, rating);
            let action = w.find(rating).bounds();
            assert!(
                action.top() >= px(0.) && action.bottom() <= px(443.),
                "{rating}: {action:?}"
            );
            w.press("enter", app);
        })
        .unwrap();
        harness.wait_window(cx, harness.window, "rating completed", |w| {
            w.try_find("review-complete").is_some()
        });
        let reviews = Store::open(harness.root.path().join("data-v1/learning.sqlite"))
            .unwrap()
            .list_reviews()
            .unwrap();
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].card_id, card.id);
        assert_eq!(reviews[0].rating, rating);
        harness.close(cx);
    }
}

#[gpui_kit::test]
fn background_activity_keeps_header_controls_in_place(cx: &mut TestAppContext) {
    for (locale, width) in [
        ("en", 1600.),
        ("ja", 1600.),
        ("en", 840.),
        ("ja", 840.),
        ("en", 839.),
        ("ja", 839.),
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
        let (activity_id, ids): (_, &[_]) = if width < 840. {
            ("title-bar-more", &["title-bar-more", "library", "review"])
        } else {
            (
                "activity",
                &["activity", "theme-toggle", "library", "review"],
            )
        };
        let before = geometry(&harness, cx, ids);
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
        let during = geometry(&harness, cx, ids);
        assert_eq!(
            before, during,
            "{locale} at {width}px: starting background work moved header controls"
        );
        cx.update_window(harness.window, |_, window, _| {
            let label = window.find(activity_id).label().unwrap().to_owned();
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
            geometry(&harness, cx, ids),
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
            geometry(&harness, cx, ids),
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
            geometry(&harness, cx, ids),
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
    harness.wait_window(cx, dialog, "activity tabs", |w| {
        w.try_find("activity-tab-running")
            .is_some_and(|n| n.visible())
    });
    cx.update_window(dialog, |_, w, app| w.click("activity-tab-running", app))
        .unwrap();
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
    cx.update_window(dialog, |_, w, app| w.click("activity-tab-attention", app))
        .unwrap();
    harness.wait_window(cx, dialog, "terminal operation", |window| {
        window
            .try_find(row.clone())
            .is_some_and(|n| n.label().is_some_and(|s| s.contains("Failed")))
    });
    cx.update_window(dialog, |_, window, app| {
        window.render_frame(app);
        assert!(window.find(open.clone()).visible());
        assert!(
            window
                .try_find(format!("cancel-operation-{id}"))
                .is_none_or(|button| !button.visible())
        );
        let error_body = format!("operation-error-body-{id}");
        assert!(window.try_find(error_body.clone()).is_none());
        window.click(format!("read-operation-error-{id}"), app);
        let message = window.find(error_body);
        assert_eq!(
            message.value().unwrap().trim_end(),
            "A detailed fixture failure. ".repeat(35).trim_end()
        );
        let bounds = message.bounds();
        let panel = window.find(format!("operation-details-{id}")).bounds();
        assert!(bounds.size.height > px(60.) && bounds.bottom() <= panel.bottom());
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
    let ids = ["activity", "theme-toggle", "library", "review"];
    let before = geometry(&harness, cx, &ids);
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| {
            let mut snapshot = commands::ai::get_app_snapshot(&harness.state).unwrap();
            snapshot.jobs.push(crate::application::ai::JobSummary {
                usage: Default::default(),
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
                result_state: crate::application::ai::JobResultState::Ready,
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
        for id in [
            "library", "cards", "review", "settings", "minimize", "maximize", "close",
        ] {
            let control = window.find(id);
            assert!(control.visible(), "{id} is visible at 720px");
            assert!(control.bounds().right() <= px(720.), "{id} fits at 720px");
        }
        let resume = window.find("back-to-study");
        assert!(resume.visible());
        assert_eq!(resume.label(), Some("Back to Study"));
        window.click("back-to-study", app);
    })
    .unwrap();
    let flush = harness.update(cx, |root, window, cx| {
        assert_eq!(root.route, Route::Study("ui-media".into()));
        root.open_transfer(window, cx);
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
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("close-transfer", app);
    })
    .unwrap();
    harness.wait(cx, "restored library is interactive", |root, app| {
        !root.session.read(app).modal_open
    });
    harness.update(cx, |root, window, cx| {
        assert!(root.navigation_focus[0].is_focused(window));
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
fn startup_title_bar_menu_uses_the_saved_locale_before_data_arrives(cx: &mut TestAppContext) {
    let harness = Harness::start_with_dispatch(cx, |task| {
        task();
        Ok(())
    });
    cx.simulate_window_resize(harness.window, size(px(839.), px(443.)));
    cx.update_window(harness.window, |_, window, app| {
        let session = &harness.view.read(app).session;
        assert!(session.read(app).snapshot.is_none());
        window.click("title-bar-more", app);
        assert!(harness.view.read(app).session.read(app).snapshot.is_none());
        assert_eq!(window.find("popup-menu").label(), Some("More"));
        assert!(window.find_by_label("Activity").visible());
        assert!(window.find_by_label("Toggle theme").visible());
    })
    .unwrap();
    harness.wait(cx, "initial Library snapshot", |root, app| {
        root.session.read(app).snapshot.is_some()
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(window.find("popup-menu").label(), Some("More"));
        assert!(window.find_by_label("Activity").visible());
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn title_bar_at_840_keeps_direct_actions_and_returns_focus_across_resize(cx: &mut TestAppContext) {
    for (locale, titles, return_label, theme_label) in [
        (
            "en",
            ["Library", "Study notebook", "Review", "Settings"],
            "Back to Study",
            "Toggle theme",
        ),
        (
            "ja",
            ["作品", "学習ノート", "復習", "設定"],
            "学習に戻る",
            "テーマを切り替える",
        ),
    ] {
        let harness = Harness::open(cx);
        let mut settings = harness.state.settings().unwrap();
        settings.locale = locale.into();
        settings.theme = "light".into();
        commands::models::update_settings(&harness.state, settings).unwrap();
        harness.wait(cx, "caption locale and light theme", |root, app| {
            root.session
                .read(app)
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| {
                    snapshot.settings.locale == locale && snapshot.settings.theme == "light"
                })
        });
        harness.update(cx, |root, window, cx| {
            root.navigate(Route::Study("ui-media".into()), window, cx);
        });
        harness.route(cx, "library");
        cx.simulate_window_resize(harness.window, size(px(840.), px(443.)));
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            for (index, (id, title)) in ["library", "cards", "review", "settings"]
                .into_iter()
                .zip(titles)
                .enumerate()
            {
                let button = window.find(id);
                assert!(button.visible());
                assert!(button.label().unwrap().starts_with(title));
                assert!(window.find(("title-navigation-label", index)).visible());
            }
            assert!(window.try_find("title-bar-more").is_none());
            assert_eq!(window.find("back-to-study").label(), Some(return_label));
            assert_eq!(window.find("theme-toggle").label(), Some(theme_label));
            keyboard::tab_to(window, app, "activity");
            window.press("enter", app);
            assert_eq!(window.find("close-activity").focused(), Some(true));
            window.press("escape", app);
            assert_eq!(window.find("activity").focused(), Some(true));

            keyboard::tab_to(window, app, "theme-toggle");
            window.press("space", app);
            assert_eq!(window.find("theme-toggle").focused(), Some(true));
        })
        .unwrap();
        harness.wait(cx, "direct caption theme saved", |root, app| {
            root.session
                .read(app)
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.settings.theme == "dark")
        });

        cx.simulate_window_resize(harness.window, size(px(839.), px(443.)));
        harness.wait_window(
            cx,
            harness.window,
            "focus moves to More below 840px",
            |window| {
                window
                    .try_find("title-bar-more")
                    .is_some_and(|trigger| trigger.focused() == Some(true))
            },
        );
        cx.update_window(harness.window, |_, window, _| {
            assert!(window.try_find("activity").is_none());
            assert!(window.try_find("theme-toggle").is_none());
        })
        .unwrap();
        cx.simulate_window_resize(harness.window, size(px(840.), px(443.)));
        harness.wait_window(
            cx,
            harness.window,
            "focus returns to the direct trigger",
            |window| {
                window
                    .try_find("activity")
                    .is_some_and(|trigger| trigger.focused() == Some(true))
            },
        );
        cx.update_window(harness.window, |_, window, app| {
            keyboard::tab_to(window, app, "back-to-study");
            window.press("enter", app);
        })
        .unwrap();
        harness.wait(cx, "return to retained study", |root, _| {
            root.route == Route::Study("ui-media".into())
        });
        harness.close(cx);
    }
}

#[gpui_kit::test]
fn compact_title_bar_more_supports_keyboard_and_restores_current_trigger(cx: &mut TestAppContext) {
    use gpui_kit::test::TestEventExt;
    let harness = Harness::open(cx);
    let mut settings = harness.state.settings().unwrap();
    settings.locale = "ja".into();
    settings.theme = "light".into();
    commands::models::update_settings(&harness.state, settings).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    harness.wait(cx, "Japanese light theme", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| {
                snapshot.settings.locale == "ja" && snapshot.settings.theme == "light"
            })
    });
    cx.simulate_window_resize(harness.window, size(px(839.), px(443.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        harness
            .view
            .read(app)
            .activity_focus
            .clone()
            .focus(window, app);
        window.press("enter", app);
        let menu = window.find("popup-menu");
        assert_eq!(menu.label(), Some("その他"));
        assert_eq!(menu.focused(), Some(true));
        assert!(window.find_by_label("テーマを切り替える").visible());
        assert!(window.find_by_label("処理状況").visible());
        window.press("escape", app);
    })
    .unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("popup-menu").is_none());
        assert_eq!(window.find("title-bar-more").focused(), Some(true));

        window.press("space", app);
        window.press("down", app);
        window.press("enter", app);
    })
    .unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(harness.view.read(app).activity_open);
        assert!(window.try_find("popup-menu").is_none());
        assert_eq!(window.find("close-activity").focused(), Some(true));
        window.press("escape", app);
    })
    .unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(window.find("title-bar-more").focused(), Some(true));
        window.press("enter", app);
        window.press("down", app);
        window.press("down", app);
        window.press("enter", app);
        assert_eq!(window.find("title-bar-more").focused(), Some(true));
    })
    .unwrap();
    harness.wait(cx, "theme toggle saved", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.settings.theme == "dark")
    });

    cx.update_window(harness.window, |_, window, app| {
        let position = window.find("title-bar-more").bounds().center();
        window.pointer_down(position, gpui_kit::MouseButton::Left, app);
        window.render_frame(app);
        assert!(window.try_find("popup-menu").is_none());
        window.pointer_up(point(px(1.), px(100.)), gpui_kit::MouseButton::Left, app);
        window.render_frame(app);
        assert!(window.try_find("popup-menu").is_none());
        window.click("title-bar-more", app);
        assert_eq!(window.find("popup-menu").focused(), Some(true));
        window.click("title-bar-more", app);
    })
    .unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("popup-menu").is_none());
        assert_eq!(window.find("title-bar-more").focused(), Some(true));
        window.press("enter", app);
        assert_eq!(window.find("popup-menu").focused(), Some(true));
    })
    .unwrap();
    cx.simulate_window_resize(harness.window, size(px(840.), px(443.)));
    cx.update_window(harness.window, |_, window, app| window.render_frame(app))
        .unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("popup-menu").is_none());
        assert_eq!(window.find("activity").focused(), Some(true));
        window.press("enter", app);
    })
    .unwrap();
    cx.simulate_window_resize(harness.window, size(px(839.), px(443.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(window.find("close-activity").focused(), Some(true));
        window.press("escape", app);
        assert_eq!(window.find("title-bar-more").focused(), Some(true));
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn settings_rail_tracks_the_same_section_at_the_container_width_boundary(cx: &mut TestAppContext) {
    for (locale, names) in [
        ("en", ["Learning", "Appearance", "AI", "Tools", "Data"]),
        ("ja", ["学習", "表示", "AI", "ツール", "データ"]),
    ] {
        let harness = Harness::open(cx);
        let mut settings = harness.state.settings().unwrap();
        settings.locale = locale.into();
        commands::models::update_settings(&harness.state, settings).unwrap();
        harness.update(cx, |root, _, cx| {
            root.session.update(cx, |session, cx| session.refresh(cx));
        });
        harness.wait(cx, "Settings fixture locale", |root, app| {
            root.session.read(app).text("ja", "en") == locale
        });
        harness.route(cx, "settings");

        for (width, top_rail) in [(840., true), (859., true), (860., false)] {
            cx.simulate_window_resize(harness.window, size(px(width), px(800.)));
            let (clicked, primary) = cx
                .update_window(harness.window, |_, window, app| {
                    window.render_frame(app);
                    let first = window.find("settings-tab-learning").bounds();
                    let second = window.find("settings-tab-appearance").bounds();
                    if top_rail {
                        assert_eq!(first.top(), second.top(), "{locale} {width}px");
                        assert!(first.right() <= second.left(), "{locale} {width}px");
                    } else {
                        assert_eq!(first.left(), second.left(), "{locale} {width}px");
                        assert!(first.bottom() <= second.top(), "{locale} {width}px");
                    }
                    let mut longest = px(0.);
                    for (index, (id, name)) in ["learning", "appearance", "ai", "tools", "data"]
                        .into_iter()
                        .zip(names)
                        .enumerate()
                    {
                        let tab = window.find(format!("settings-tab-{id}"));
                        let label = window.find(("settings-nav-label", index));
                        assert_eq!(tab.label(), Some(name));
                        assert!(label.visible(), "{locale} {width}px {name}");
                        assert!(label.bounds().left() >= tab.bounds().left());
                        assert!(label.bounds().right() <= tab.bounds().right());
                        assert!(tab.bounds().right() <= px(width));
                        longest = longest.max(label.bounds().size.width);
                    }
                    if !top_rail {
                        assert!((first.size.width - longest - px(54.)).abs() <= px(1.));
                    }

                    window.click("settings-tab-ai", app);
                    window.render_frame(app);
                    let primary = app.theme().primary;
                    assert!(settings_ai_indicator(window, top_rail, primary));
                    let clicked = settings_ai_section_offset(window);
                    assert!(clicked.abs() <= px(1.), "{locale} {width}px {clicked:?}");
                    window.click("settings-tab-learning", app);
                    window.render_frame(app);
                    let scroll_to_ai = window.find("settings-section-ai").bounds().top()
                        - window.find("settings-scroll").bounds().top();
                    window.scroll(
                        "settings-scroll",
                        ScrollDelta::Pixels(point(px(0.), -scroll_to_ai)),
                        app,
                    );
                    window.render_frame(app);
                    assert!(settings_ai_indicator(window, top_rail, primary));
                    let scrolled = settings_ai_section_offset(window);
                    assert!((scrolled - clicked).abs() <= px(1.));
                    window.render_frame(app);
                    assert!(settings_ai_indicator(window, top_rail, primary));
                    assert_eq!(settings_ai_section_offset(window), scrolled);
                    (clicked, primary)
                })
                .unwrap();

            harness.route(cx, "library");
            harness.update(cx, |root, _, cx| {
                root.session
                    .update(cx, |session, cx| session.open_settings("ai", cx));
            });
            harness.wait_window(cx, harness.window, "AI settings jump", |window| {
                settings_ai_indicator(window, top_rail, primary)
                    && (settings_ai_section_offset(window) - clicked).abs() <= px(1.)
            });
            cx.update_window(harness.window, |_, window, app| {
                let jumped = settings_ai_section_offset(window);
                window.render_frame(app);
                assert!(settings_ai_indicator(window, top_rail, primary));
                assert_eq!(settings_ai_section_offset(window), jumped);
            })
            .unwrap();
        }
        harness.close(cx);
    }
}

fn settings_ai_section_offset(window: &Window) -> gpui_kit::Pixels {
    window.find("settings-section-ai").bounds().top()
        - window.find("settings-scroll").bounds().top()
}

fn settings_ai_indicator(window: &Window, top_rail: bool, primary: gpui_kit::Hsla) -> bool {
    let Some(tab) = window.try_find("settings-tab-ai") else {
        return false;
    };
    let tab = tab.bounds();
    let scale = window.scale_factor();
    window.painted_quads().into_iter().any(|quad| {
        if quad.background.as_solid() != Some(primary) {
            return false;
        }
        let left = px(quad.bounds.origin.x.0 / scale);
        let top = px(quad.bounds.origin.y.0 / scale);
        let width = px(quad.bounds.size.width.0 / scale);
        let height = px(quad.bounds.size.height.0 / scale);
        if top_rail {
            (height - px(2.5)).abs() <= px(0.5)
                && (top - tab.bottom() - px(3.5)).abs() <= px(1.)
                && (left - tab.left()).abs() <= px(1.)
                && (width - tab.size.width).abs() <= px(1.)
        } else {
            (width - px(3.)).abs() <= px(0.5)
                && (left - tab.left()).abs() <= px(1.)
                && top >= tab.top()
                && top + height <= tab.bottom()
        }
    })
}

#[gpui_kit::test]
fn settings_section_keyboard_focus_survives_the_rail_switch(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.simulate_window_resize(harness.window, size(px(859.), px(800.)));
    harness.route(cx, "settings");
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        super::keyboard::tab_to(window, app, "settings-tab-appearance");
        assert_eq!(window.find("settings-tab-learning").selected(), Some(true));
        assert_eq!(
            window.find("settings-tab-appearance").selected(),
            Some(false)
        );
    })
    .unwrap();
    cx.simulate_window_resize(harness.window, size(px(860.), px(800.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let focused = window.find("settings-tab-appearance");
        assert_eq!(focused.focused(), Some(true));
        let scale = window.scale_factor();
        assert!(window.painted_quads().into_iter().any(|quad| {
            quad.border_color == app.theme().ring
                && quad.border_widths.top.0 > 0.
                && (px(quad.bounds.origin.y.0 / scale) - focused.bounds().top()).abs() <= px(1.)
        }));
        window.press("enter", app);
        window.render_frame(app);
        assert_eq!(
            window.find("settings-tab-appearance").selected(),
            Some(true)
        );
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn settings_reflows_card_controls_when_activity_narrows_its_pane(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.simulate_window_resize(harness.window, size(px(1024.), px(1000.)));
    harness.route(cx, "settings");
    cx.update_window(harness.window, |_, window, app| {
        window.click("settings-tab-appearance", app);
        let controls = window.find("setting-motionPreference").bounds();
        let description = window
            .within("setting-card-appearance-motion")
            .find("setting-card-description")
            .bounds();
        assert!(controls.left() >= description.right());
        assert!(controls.bottom() > description.top());
    })
    .unwrap();

    cx.simulate_window_resize(harness.window, size(px(840.), px(1000.)));
    harness.update(cx, |root, window, cx| root.open_activity(window, cx));
    harness.wait_window(
        cx,
        harness.window,
        "Settings controls below their description",
        |window| {
            let Some(controls) = window.try_find("setting-motionPreference") else {
                return false;
            };
            let card = window.find("setting-card-appearance-motion");
            controls.visible() && controls.bounds().right() < card.bounds().right()
        },
    );
    cx.update_window(harness.window, |_, window, _| {
        let controls = window.find("setting-motionPreference").bounds();
        let card = window.find("setting-card-appearance-motion").bounds();
        let description = window
            .within("setting-card-appearance-motion")
            .find("setting-card-description")
            .bounds();
        assert!(
            controls.top() >= description.bottom(),
            "{controls:?} {description:?}"
        );
        assert!(controls.left() >= card.left());
        assert!(controls.right() <= card.right());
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
