// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::application::operations::OperationContext;

#[gpui_kit::test]
fn activity_shows_real_local_parent_child_progress_and_cancels_only_its_preparation(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let registry = harness.state.test_operations();
    let preparation = registry
        .start(
            "preparation",
            "Current media preparation",
            OperationContext {
                media_id: Some("ui-media"),
                ..Default::default()
            },
        )
        .unwrap();
    let preparation_id = preparation.reporter().id().to_owned();
    let child = registry
        .start(
            "tool",
            "Local tool acquisition",
            OperationContext {
                parent_id: Some(&preparation_id),
                tool_id: Some("ffmpeg"),
                ..Default::default()
            },
        )
        .unwrap();
    let child_id = child.reporter().id().to_owned();
    child
        .reporter()
        .progress("downloading", Some(17), Some(100), Some("bytes"));
    let (local_cancel, network_cancel) = harness
        .state
        .test_preparation_cancellation(preparation_id.clone());
    let failed = registry
        .start(
            "tool_check",
            "Tool check history",
            OperationContext::default(),
        )
        .unwrap();
    let failed_id = failed.reporter().id().to_owned();
    failed.finish::<()>(
        &Err(anyhow::anyhow!("Fixture tool check failure")),
        false,
        None,
    );
    harness.route(cx, "activity");
    let activity_window = harness.activity_window(cx);
    let parent_row = format!("local-operation-{preparation_id}");
    let child_row = format!("local-operation-{child_id}");
    let failed_row = format!("local-operation-{failed_id}");
    harness.wait_window(
        cx,
        activity_window,
        "actual local operations in Activity",
        |window| {
            window.try_find(parent_row.clone()).is_some()
                && window.try_find(child_row.clone()).is_some()
                && window.try_find(failed_row.clone()).is_some()
        },
    );
    cx.update_window(activity_window, |_, window, app| {
        assert!(
            window
                .within(parent_row.clone())
                .find(child_row.clone())
                .label()
                .unwrap()
                .contains("17 / 100 bytes")
        );
        assert!(
            window
                .find(failed_row.clone())
                .label()
                .unwrap()
                .contains("Fixture tool check failure")
        );
        assert!(
            window
                .try_find(format!("cancel-operation-{child_id}"))
                .is_none()
        );
        window.click(format!("cancel-operation-{preparation_id}"), app);
    })
    .unwrap();
    harness.wait(cx, "real preparation cancellation tokens", |_, _| {
        local_cancel.load(Ordering::Relaxed) && network_cancel.is_cancelled()
    });
    preparation.finish::<()>(
        &Err(anyhow::anyhow!("Cancelled fixture preparation")),
        true,
        None,
    );
    child.finish(&Ok(()), false, None);
    harness.wait_window(
        cx,
        activity_window,
        "terminal operation status refresh",
        |window| {
            window
                .find(parent_row.clone())
                .label()
                .unwrap()
                .contains("Cancelled")
                && window
                    .find(child_row.clone())
                    .label()
                    .unwrap()
                    .contains("Completed")
        },
    );
    cx.update_window(activity_window, |_, window, app| {
        assert!(
            window
                .try_find(format!("cancel-operation-{preparation_id}"))
                .is_none_or(|item| !item.visible())
        );
        window.click(format!("open-operation-{failed_id}"), app);
    })
    .unwrap();
    harness.wait(cx, "operation links to settings", |root, _| {
        root.route == Route::Settings
    });
    assert_eq!(
        commands::media_tools::list_operation_progress(&harness.state)
            .unwrap()
            .len(),
        3
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn activity_entry_and_local_dialog_save_reload_durable_unfinished_requests(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    // The existing Activity entity has already loaded. Saving unfinished input
    // intentionally emits no domain snapshot and grants no execution authority.
    let saved = commands::continuations::save_ai_continuation(
        &harness.state,
        serde_json::from_value(serde_json::json!({
            "id":"late-activity-input", "mediaId":"ui-media", "kind":"translate",
            "start":" 00:00 ", "end":"00:00.900", "wholeMedia":false, "focusTerm":""
        }))
        .unwrap(),
    )
    .unwrap();
    harness.route(cx, "activity");
    let activity_window = harness.activity_window(cx);
    harness.wait_window(
        cx,
        activity_window,
        "durable input loaded on Activity entry",
        |window| window.try_find(format!("resume-{}", saved.id)).is_some(),
    );
    harness.update(cx, |root, window, cx| {
        root.ai.update(cx, |view, cx| {
            view.request(
                ai::AiIntent {
                    media_id: "ui-media".into(),
                    kind: ai::AiKind::Vocabulary,
                    start_ms: 0,
                    end_ms: 900,
                    focus_term: None,
                },
                window,
                cx,
            )
        });
    });
    harness.wait(cx, "actual AI request dialog", |_, app| {
        app.windows().len() == 2
    });
    let dialog = cx.read(|app| {
        app.windows()
            .into_iter()
            .find(|window| *window != harness.window)
            .unwrap()
    });
    let label = "Phrase to explain; blank finds expressions";
    harness.wait_window(cx, dialog, "accessible request input", |window| {
        window.try_find_by_label(label).is_some()
    });
    cx.update_window(dialog, |_, window, app| {
        let input = window
            .find_by_label(label)
            .path()
            .iter()
            .find(|id| matches!(id, gpui::ElementId::NamedInteger(name, _) if name.as_ref() == "input"))
            .unwrap()
            .clone();
        window.within(input).click("input-state", app);
        window.input("  precise unfinished phrase  ", app);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(dialog, |_, window, _| window.remove_window())
        .unwrap();
    // Activity is already selected: local save/close must invalidate its list.
    let mut new_id = None;
    harness.wait(cx, "actual dialog input persisted", |_, _| {
        commands::continuations::list_ai_continuations(&harness.state)
            .unwrap()
            .iter()
            .any(|value| value.focus_term == "  precise unfinished phrase  ")
    });
    for value in commands::continuations::list_ai_continuations(&harness.state).unwrap() {
        if value.focus_term == "  precise unfinished phrase  " {
            new_id = Some(value.id);
        }
    }
    let new_id = new_id.unwrap();
    harness.wait_window_with_diagnostics(
        cx,
        activity_window,
        "locally saved request shown without snapshot",
        |window| window.try_find(format!("resume-{new_id}")).is_some(),
        |root, app| {
            format!(
                "requested=resume-{new_id}; {}",
                root.ai.read(app).test_refresh_diagnostics(app)
            )
        },
    );
    cx.update_window(activity_window, |_, window, app| {
        window.click(format!("discard-{new_id}"), app);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(activity_window, |_, window, app| {
        window.click(format!("discard-{new_id}"), app);
    })
    .unwrap();
    harness.wait(cx, "discarded request removed durably", |_, _| {
        !commands::continuations::list_ai_continuations(&harness.state)
            .unwrap()
            .iter()
            .any(|value| value.id == new_id)
    });
    harness.route(cx, "library");
    harness.route(cx, "activity");
    let activity_window = harness.activity_window(cx);
    harness.drain_callbacks(cx);
    cx.update_window(activity_window, |_, window, app| {
        window.render_frame(app);
        assert!(
            window
                .try_find(format!("resume-{new_id}"))
                .is_none_or(|item| !item.visible())
        );
    })
    .unwrap();
    assert!(
        commands::ai::get_app_snapshot(&harness.state)
            .unwrap()
            .jobs
            .is_empty()
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn activity_displays_monthly_budget_with_provider_names_and_unlimited_label(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let mut settings = harness.state.settings().unwrap();
    settings.locale = "en".into();
    settings.monthly_budget_usd = Some(0.0);
    settings.openai.monthly_budget_usd = 12.5;
    commands::models::update_settings(&harness.state, settings).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    harness.wait(cx, "updated budgets in en", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| {
                snapshot.settings.locale == "en"
                    && snapshot
                        .budgets
                        .get(&surtitle_core::AiProvider::Vertex)
                        .is_some_and(|budget| budget.limit_usd == 0.0)
                    && snapshot
                        .budgets
                        .get(&surtitle_core::AiProvider::Openai)
                        .is_some_and(|budget| (budget.limit_usd - 12.5).abs() < 1e-6)
            })
    });
    harness.route(cx, "activity");
    let activity_window = harness.activity_window(cx);
    harness.wait_window(cx, activity_window, "budget rows in en", |window| {
        window.try_find("ai-budget-vertex").is_some()
            && window.try_find("ai-budget-openai").is_some()
    });
    cx.update_window(activity_window, |_, window, app| {
        window.render_frame(app);
        let vertex = window.find("ai-budget-vertex").label().unwrap().to_owned();
        assert!(vertex.contains("Vertex AI"), "expected Vertex AI: {vertex}");
        assert!(
            vertex.contains("monthly limit Unlimited"),
            "expected monthly limit Unlimited: {vertex}"
        );
        assert!(
            !vertex.contains("daily limit"),
            "unexpected daily limit: {vertex}"
        );
        let openai = window.find("ai-budget-openai").label().unwrap().to_owned();
        assert!(openai.contains("OpenAI"), "expected OpenAI: {openai}");
        assert!(
            openai.contains("monthly limit $12.50"),
            "expected monthly limit $12.50: {openai}"
        );
    })
    .unwrap();

    let mut settings = harness.state.settings().unwrap();
    settings.locale = "ja".into();
    commands::models::update_settings(&harness.state, settings).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    harness.wait(cx, "updated locale in ja", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.settings.locale == "ja")
    });
    harness.wait_window(cx, activity_window, "budget rows in ja", |window| {
        window
            .try_find("ai-budget-vertex")
            .is_some_and(|node| node.label().is_some_and(|label| label.contains("上限なし")))
    });
    cx.update_window(activity_window, |_, window, _| {
        let vertex = window.find("ai-budget-vertex").label().unwrap().to_owned();
        assert!(vertex.contains("Vertex AI"));
        assert!(vertex.contains("月間上限 上限なし"), "{vertex}");
        assert!(!vertex.contains("1日の上限"), "{vertex}");
        let openai = window.find("ai-budget-openai").label().unwrap().to_owned();
        assert!(openai.contains("OpenAI"));
        assert!(openai.contains("月間上限 $12.50"), "{openai}");
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn top_bar_activity_announces_and_displays_attention_badge(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness.update(cx, |root, _, cx| {
        let session = root.session.read(cx);
        assert_eq!(
            super::super::activity_window::ActivityStatus::read(session).attention,
            0
        );
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let label = window.find("activity").label().unwrap().to_owned();
        assert!(!label.contains("attention"), "{label}");
    })
    .unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| {
            let mut snapshot = commands::ai::get_app_snapshot(&harness.state).unwrap();
            snapshot.jobs.push(crate::application::ai::JobSummary {
                provider: surtitle_core::AiProvider::Vertex,
                id: "attention-badge-job".into(),
                media_id: Some("ui-media".into()),
                kind: "translate".into(),
                status: "paused".into(),
                progress: 0.5,
                request_counts: Default::default(),
                execution_outcome: None,
                message: None,
                created_at: "2026-01-01T00:00:00Z".into(),
                pending_results: 1,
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
            snapshot.jobs.push(crate::application::ai::JobSummary {
                provider: surtitle_core::AiProvider::Openai,
                id: "running-job".into(),
                media_id: Some("ui-media".into()),
                kind: "transcribe".into(),
                status: "running".into(),
                progress: 0.25,
                request_counts: Default::default(),
                execution_outcome: None,
                message: None,
                created_at: "2026-01-01T00:00:00Z".into(),
                pending_results: 0,
                transcript_review: true,
                has_transcript_result: true,
                needs_attention: true,
                result_state: "none".into(),
                issue: None,
                automatic_transcript: false,
                transcription_ranges: vec![],
                retry: None,
                pacing: None,
            });
            session.snapshot = Some(std::sync::Arc::new(snapshot));
            let status = super::super::activity_window::ActivityStatus::read(session);
            assert_eq!(status.running, 1);
            assert_eq!(status.attention, 1);
            cx.notify();
        });
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let label = window.find("activity").label().unwrap().to_owned();
        assert!(label.contains("1 operations running."), "{label}");
        assert!(label.contains("1 items need attention."), "{label}");
    })
    .unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| {
            let mut snapshot = commands::ai::get_app_snapshot(&harness.state).unwrap();
            snapshot.settings.locale = "ja".into();
            snapshot.jobs.push(crate::application::ai::JobSummary {
                provider: surtitle_core::AiProvider::Vertex,
                id: "attention-badge-job".into(),
                media_id: Some("ui-media".into()),
                kind: "translate".into(),
                status: "paused".into(),
                progress: 0.5,
                request_counts: Default::default(),
                execution_outcome: None,
                message: None,
                created_at: "2026-01-01T00:00:00Z".into(),
                pending_results: 1,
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
            cx.notify();
        });
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let label = window.find("activity").label().unwrap().to_owned();
        assert!(label.contains("1 件の確認が必要です。"), "{label}");
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn request_dialog_ai_settings_button_persists_input_and_opens_settings_ai_tab(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let mut settings = harness.state.settings().unwrap();
    settings.locale = "ja".into();
    commands::models::update_settings(&harness.state, settings).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    harness.wait(cx, "ja snapshot for request dialog", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.settings.locale == "ja")
    });
    harness.update(cx, |root, window, cx| {
        root.ai.update(cx, |view, cx| {
            view.request(
                ai::AiIntent {
                    media_id: "ui-media".into(),
                    kind: ai::AiKind::Transcription,
                    start_ms: 0,
                    end_ms: 900,
                    focus_term: None,
                },
                window,
                cx,
            )
        });
    });
    harness.wait(cx, "AI request dialog opened", |_, app| {
        app.windows().len() == 2
    });
    let dialog = cx.read(|app| {
        app.windows()
            .into_iter()
            .find(|window| *window != harness.window)
            .unwrap()
    });
    harness.wait_window(cx, dialog, "ai-settings button ready", |window| {
        window.try_find("ai-settings").is_some()
    });
    cx.update_window(dialog, |_, window, app| {
        assert_eq!(
            window.find("ai-settings").label(),
            Some("入力を残してAI設定へ")
        );
        window.click("ai-settings", app);
    })
    .unwrap();
    harness.wait(cx, "settings opened on ai category", |root, app| {
        app.windows().len() == 1 && root.route == Route::Settings
    });
    harness.wait_window(cx, harness.window, "AI settings panel visible", |window| {
        window
            .try_find("setting-activeProvider")
            .is_some_and(|node| node.visible())
            && window
                .try_find("vertex-credential-import")
                .is_some_and(|node| node.visible())
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn ai_request_dialog_uses_semantic_segmented_and_switch_controls(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness.update(cx, |root, window, cx| {
        root.ai.update(cx, |view, cx| {
            view.request(
                ai::AiIntent {
                    media_id: "ui-media".into(),
                    kind: ai::AiKind::Transcription,
                    start_ms: 0,
                    end_ms: 900,
                    focus_term: None,
                },
                window,
                cx,
            )
        });
    });
    harness.wait(cx, "AI request dialog opened", |_, app| {
        app.windows().len() == 2
    });
    let dialog = cx.read(|app| {
        app.windows()
            .into_iter()
            .find(|window| *window != harness.window)
            .unwrap()
    });
    harness.wait_window(cx, dialog, "semantic AI request controls", |window| {
        window.try_find("ai-request-kind").is_some()
            && window.try_find("whole-media").is_some()
            && window.try_find("override-request-model").is_some()
    });
    cx.update_window(dialog, |_, window, app| {
        window.render_frame(app);
        assert_eq!(
            window.find("override-request-model").role(),
            Some(gpui_kit::Role::Switch)
        );
        assert_eq!(window.find("override-request-model").checked(), Some(false));
        assert!(window.try_find("request-transcription-mode").is_none());
        assert!(window.try_find("request-thinking-level").is_none());

        window.click("whole-media-range", app);
        window.click("override-request-model", app);
        window.render_frame(app);

        assert_eq!(window.find("override-request-model").checked(), Some(true));
        assert!(window.find("request-transcription-mode").visible());
        window.click("request-transcription-mode-subtitles", app);
        window.scroll(
            "ai-request-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-400.))),
            app,
        );
        window.render_frame(app);
        assert!(window.find("request-thinking-level").visible());
        assert_eq!(
            window.find("request-manual-price").role(),
            Some(gpui_kit::Role::Switch)
        );
        assert_eq!(window.find("request-manual-price").checked(), Some(false));

        window.click("request-thinking-level-HIGH", app);
        window.click("request-manual-price", app);
        window.render_frame(app);

        assert_eq!(window.find("request-manual-price").checked(), Some(true));
        window.scroll(
            "ai-request-scroll",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(400.))),
            app,
        );
        window.render_frame(app);
        window.click("translate", app);
        window.render_frame(app);
        assert!(window.try_find("whole-media").is_none());
    })
    .unwrap();
    harness.wait(cx, "semantic AI model inputs persisted", |_, _| {
        commands::continuations::list_ai_continuations(&harness.state)
            .unwrap()
            .iter()
            .any(|value| {
                !value.whole_media
                    && value.kind == "translate"
                    && value
                        .model_inputs
                        .get("vertex:transcription")
                        .is_some_and(|raw| {
                            raw.get("enabled").map(String::as_str) == Some("true")
                                && raw.get("transcriptionMode").map(String::as_str)
                                    == Some("subtitles")
                                && raw.get("thinkingLevel").map(String::as_str) == Some("HIGH")
                                && raw.get("manualPrice").map(String::as_str) == Some("true")
                        })
            })
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn request_dialog_acknowledges_unknown_inline_and_activity_shows_live_runtime(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let execution = crate::application::models::fixture_execution();
    let store = surtitle_ai::AiStore::open(harness.root.path().join("charges.sqlite")).unwrap();
    let plan = surtitle_ai::PreparedJob::new(
        "Inline ack test".into(),
        "inline-project".into(),
        "inline-ack-key".into(),
        surtitle_ai::PreparationBinding {
            media_id: "ui-media".into(),
            transcript_revision: "rev".into(),
            source_sha256: surtitle_ai::sha256_bytes(b"src"),
            settings_sha256: surtitle_ai::sha256_bytes(b"set"),
        },
        vec![surtitle_ai::RequestTask::Translation {
            target_language: "ja".into(),
            cues: vec![surtitle_ai::SourceCue {
                id: "ui-cue".into(),
                start_ms: 0,
                end_ms: 900,
                text: "Hello.".into(),
            }],
            context_cues: vec![],
        }],
        execution,
    )
    .unwrap();
    let seeded = store.prepare(plan).unwrap();
    store.approve(&seeded.id, &seeded.digest).unwrap();
    let reserved = store.reserve_next(&seeded.id).unwrap().unwrap();
    store.mark_unknown(&reserved.attempt_id).unwrap();
    let attempt_id = reserved.attempt_id.clone();

    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |s, cx| s.refresh(cx));
    });
    harness.wait(cx, "unknown attempt loaded", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .and_then(|s| s.budgets.get(&surtitle_core::AiProvider::Vertex))
            .is_some_and(|b| b.unknown_attempts.iter().any(|a| a.id == attempt_id))
    });
    harness.update(cx, |root, window, cx| {
        root.ai.update(cx, |view, cx| {
            view.request(
                ai::AiIntent {
                    media_id: "ui-media".into(),
                    kind: ai::AiKind::Translation,
                    start_ms: 0,
                    end_ms: 900,
                    focus_term: None,
                },
                window,
                cx,
            )
        });
    });
    harness.wait(cx, "request dialog opened", |_, app| {
        app.windows().len() == 2
    });
    let dialog = cx.read(|app| {
        app.windows()
            .into_iter()
            .find(|w| *w != harness.window)
            .unwrap()
    });
    let ack_btn = format!("request-ack-unknown-{attempt_id}");
    harness.wait_window(cx, dialog, "inline unknown panel visible", |w| {
        w.try_find("request-unknown-attempts").is_some() && w.try_find(ack_btn.clone()).is_some()
    });
    cx.update_window(dialog, |_, w, app| w.click(ack_btn.clone(), app))
        .unwrap();
    harness.wait(cx, "unknown attempt acknowledged inline", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .and_then(|s| s.budgets.get(&surtitle_core::AiProvider::Vertex))
            .is_some_and(|b| b.unknown_attempts.is_empty())
    });
    cx.update_window(dialog, |_, w, _| w.remove_window())
        .unwrap();

    let live = crate::application::ai::runtime::RuntimeSnapshot {
        job_id: seeded.id.clone(),
        approval_id: "live-approval".into(),
        revision: 3,
        events: vec![crate::application::ai::runtime::RuntimeEvent {
            id: "1".into(),
            timestamp: "2026-01-01T12:00:00Z".into(),
            phase: "receiving".into(),
            ordinal: Some(0),
            attempt_id: Some(attempt_id),
            reason: None,
            http_status: Some(200),
            block_total: Some(2),
            range_start_ms: Some(0),
            range_end_ms: Some(900),
            input_tokens: None,
            output_tokens: None,
            thought_tokens: None,
            elapsed_ms: Some(1500),
        }],
        preview: Some(crate::application::ai::runtime::RuntimePreview {
            attempt_id: "att".into(),
            ordinal: 0,
            text: r#"{"translations":[{"id":"S1","translation":"こんにちは。"}]}"#.into(),
            rendered_text: "• こんにちは。".into(),
            extracted_count: 1,
            received_bytes: 64,
            phase: "receiving".into(),
            elapsed_ms: 1500,
            block_total: 2,
            range_start_ms: Some(0),
            range_end_ms: Some(900),
            state: "streaming".into(),
            truncated: false,
        }),
    };
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |s, cx| {
            s.receive(crate::runtime::DesktopEvent::AiRuntime(live), cx);
        });
    });
    harness.route(cx, "activity");
    let activity_window = harness.activity_window(cx);
    let status_id = format!("job-live-status-{}", seeded.id);
    let preview_id = format!("job-live-preview-{}", seeded.id);
    harness.wait_window(cx, activity_window, "live runtime visible", |w| {
        w.try_find(status_id.clone()).is_some() && w.try_find(preview_id.clone()).is_some()
    });
    harness.close(cx);
}
