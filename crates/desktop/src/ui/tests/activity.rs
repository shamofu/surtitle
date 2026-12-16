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
        "failed operation needs attention",
        |window| window.try_find(failed_row.clone()).is_some(),
    );
    cx.update_window(activity_window, |_, window, app| {
        assert!(
            window
                .find(failed_row.clone())
                .label()
                .unwrap()
                .contains("Fixture tool check failure")
        );
        window.click("activity-tab-running", app);
    })
    .unwrap();
    harness.wait_window(cx, activity_window, "running parent and child", |window| {
        window.try_find(parent_row.clone()).is_some()
            && window.try_find(child_row.clone()).is_some()
    });
    let read_projection_count = |cx: &TestAppContext| {
        cx.read(|app| {
            harness
                .view
                .read(app)
                .ai
                .read(app)
                .activity_projections_built()
        })
    };
    harness.drain_callbacks(cx);
    let before_progress = read_projection_count(cx);
    child
        .reporter()
        .progress("downloading", Some(38), Some(100), Some("bytes"));
    harness.wait_window(
        cx,
        activity_window,
        "updated progress in the same row",
        |window| {
            window
                .try_find(child_row.clone())
                .and_then(|item| item.label().map(str::to_owned))
                .is_some_and(|label| label.contains("38 / 100 bytes"))
        },
    );
    harness.drain_callbacks(cx);
    let after_progress = read_projection_count(cx);
    assert!(after_progress > before_progress);

    harness.update(cx, |root, _, cx| root.ai.update(cx, |_, cx| cx.notify()));
    cx.update_window(activity_window, |_, window, app| {
        window.render_frame(app);
        assert!(
            window
                .within(parent_row.clone())
                .find(child_row.clone())
                .label()
                .unwrap()
                .contains("38 / 100 bytes")
        );
        assert!(
            window
                .try_find(format!("cancel-operation-{child_id}"))
                .is_none()
        );
    })
    .unwrap();
    assert_eq!(read_projection_count(cx), after_progress);
    cx.update_window(activity_window, |_, window, app| {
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
    cx.update_window(activity_window, |_, window, app| {
        window.click("activity-tab-history", app)
    })
    .unwrap();
    harness.wait_window(
        cx,
        activity_window,
        "terminal operation status refresh",
        |window| {
            window
                .try_find(parent_row.clone())
                .and_then(|item| item.label().map(str::to_owned))
                .as_deref()
                .is_some_and(|label| label.contains("Cancelled"))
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
        window.click("activity-tab-attention", app);
        window.render_frame(app);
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
fn activity_keyboard_reaches_operations_outside_its_viewport(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let registry = harness.state.test_operations();
    let operations = (0..32)
        .map(|index| {
            registry
                .start(
                    "fixture",
                    &format!("Operation {index}"),
                    OperationContext::default(),
                )
                .unwrap()
        })
        .collect::<Vec<_>>();
    let first = format!("local-operation-{}", operations[31].reporter().id());
    let last = format!("local-operation-{}", operations[0].reporter().id());
    harness.route(cx, "activity");
    let activity_window = harness.activity_window(cx);
    cx.update_window(activity_window, |_, window, app| {
        window.render_frame(app);
        window.click("activity-tab-running", app);
    })
    .unwrap();
    harness.wait_window(cx, activity_window, "activity list loads", |window| {
        window
            .try_find(first.clone())
            .is_some_and(|row| row.visible())
    });
    cx.update_window(activity_window, |_, window, app| {
        assert!(window.try_find(last.clone()).is_none());
        for _ in 0..18 {
            if window.find("ai-activity-scroll").focused() == Some(true) {
                break;
            }
            window.press("tab", app);
            window.render_frame(app);
        }
        assert_eq!(window.find("ai-activity-scroll").focused(), Some(true));
        window.press("pagedown", app);
        window.render_frame(app);
        assert!(
            window
                .try_find(first.clone())
                .is_none_or(|row| !row.visible())
        );
        window.press("end", app);
        window.render_frame(app);
        assert!(window.find(last.clone()).visible());
        window.press("home", app);
        window.render_frame(app);
        assert!(window.find(first.clone()).visible());
        assert_eq!(window.find("ai-activity-scroll").focused(), Some(true));
    })
    .unwrap();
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
    harness.wait(cx, "AI request panel alongside the page", |root, app| {
        matches!(root.route, Route::Study(_))
            && root.ai.read(app).current_panel().is_some()
            && app.windows().len() == 1
    });
    let dialog = harness.window;
    cx.update_window(dialog, |_, window, app| {
        window.click("ai-request-options", app)
    })
    .unwrap();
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
    cx.update_window(dialog, |_, window, app| {
        window.click("close-ai-request", app)
    })
    .unwrap();
    harness.route(cx, "activity");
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
fn activity_groups_show_the_selected_work_and_report_vertex_usage(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness.route(cx, "activity");
    let window = harness.activity_window(cx);
    harness.wait_window(cx, window, "activity groups loaded", |window| {
        window.try_find("activity-tab-history").is_some()
    });
    cx.update_window(window, |_, window, app| {
        window.click("activity-tab-history", app);
        window.render_frame(app);
        assert!(
            window
                .find("ai-usage-vertex")
                .label()
                .unwrap()
                .contains("Vertex AI")
        );
        window.click("activity-tab-running", app);
        window.render_frame(app);
        assert!(window.try_find("ai-usage-vertex").is_none());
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
                result_state: crate::application::ai::JobResultState::Ready,
                issue: None,
                automatic_transcript: false,
                transcription_ranges: vec![],
                retry: None,
                pacing: None,
                usage: Default::default(),
            });
            snapshot.jobs.push(crate::application::ai::JobSummary {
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
                result_state: crate::application::ai::JobResultState::None,
                issue: None,
                automatic_transcript: false,
                transcription_ranges: vec![],
                retry: None,
                pacing: None,
                usage: Default::default(),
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
                result_state: crate::application::ai::JobResultState::Ready,
                issue: None,
                automatic_transcript: false,
                transcription_ranges: vec![],
                retry: None,
                pacing: None,
                usage: Default::default(),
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
    harness.wait(cx, "AI request panel alongside the page", |root, app| {
        matches!(root.route, Route::Study(_))
            && root.ai.read(app).current_panel().is_some()
            && app.windows().len() == 1
    });
    let dialog = harness.window;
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
            .try_find("vertex-credential-import")
            .is_some_and(|node| node.visible())
    });
    harness.close(cx);
}

#[cfg(feature = "e2e-test")]
#[gpui_kit::test]
fn first_open_transcription_offers_approval_when_duration_arrives(cx: &mut TestAppContext) {
    use crate::application::{models, transcript::fixtures};

    let harness = Harness::open(cx);
    crate::application::ai::fixtures::configure_offline_translation(&harness.state).unwrap();
    let mut settings = harness.state.settings().unwrap();
    settings.ai_models.insert(
        "transcription".into(),
        models::preference_for(&models::fixture_execution(), true),
    );
    commands::models::update_settings(&harness.state, settings).unwrap();
    let mut store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = store.media("ui-media").unwrap();
    let directory = harness.root.path().join("media");
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("ui-media.wav");
    std::fs::write(&file, fixtures::fixture_wav(8)).unwrap();
    media.path = file.to_string_lossy().into_owned();
    media.audio_stream_index = Some(0);
    media.duration_ms = 0;
    store.put_media(&media).unwrap();
    store.set_segments(&media.id, &[]).unwrap();
    // A locally prepared recording keeps this delayed-duration regression independent
    // of native codecs. The native GUI suite exercises fresh audio extraction.
    let mut receipt =
        fixtures::fixture_receipt(&harness.state, &media.id, &surtitle_core::id(), false).unwrap();
    receipt.chunk_profile = Some(surtitle_ai::AudioChunkProfile::VertexTranscribeFileSilence);
    receipt.prepared_job.execution.vertex_audio_policy =
        Some(surtitle_ai::VertexAudioPolicy::TranscribeFileV1);
    surtitle_core::store::write_json_atomic(&receipt.directory.join("receipt.json"), &receipt)
        .unwrap();
    surtitle_core::store::write_json_atomic(&receipt.directory.join("whole-media.json"), &true)
        .unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Media, Some(media.id.clone()));
    harness.wait(
        cx,
        "registered media has not reported a duration yet",
        |root, app| {
            root.session.read(app).snapshot.as_ref().is_some_and(|s| {
                s.settings.credential_configured
                    && s.media
                        .iter()
                        .any(|m| m.id == media.id && m.duration_ms == 0 && m.segment_count == 0)
            })
        },
    );
    cx.simulate_window_resize(harness.window, size(px(840.), px(443.)));
    harness.update(cx, |root, window, cx| {
        root.navigate(Route::Study(media.id.clone()), window, cx)
    });
    cx.update_window(harness.window, |_, w, app| {
        w.render_frame(app);
        w.click("study-rail-transcript", app)
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "empty subtitles prepare action", |w| {
        w.try_find("empty-ai-transcription").is_some()
    });
    cx.update_window(harness.window, |_, w, app| {
        let panel = w.find("transcript-empty-state").bounds();
        let action = w.find("empty-ai-transcription").bounds();
        assert!(
            action.top() >= panel.top() && action.bottom() <= panel.bottom(),
            "the whole preparation button must fit in the empty panel: {action:?} within {panel:?}"
        );
        w.click("empty-ai-transcription", app)
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "waiting for metadata before approval",
        |w| {
            w.try_find("prepare-request-audio")
                .is_some_and(|button| button.disabled() == Some(true))
                && w.try_find("approve-ai-quote").is_none()
        },
    );
    harness.drain_callbacks(cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    media.duration_ms = 8000;
    store.put_media(&media).unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Media, Some(media.id.clone()));
    harness.wait_window(
        cx,
        harness.window,
        "duration alone enables approval for this recording",
        |w| {
            w.try_find("approve-ai-quote")
                .is_some_and(|button| button.disabled() != Some(true))
        },
    );
    let snapshot = commands::ai::get_app_snapshot(&harness.state).unwrap();
    assert_eq!(snapshot.prepared_requests.len(), 1);
    assert!(snapshot.jobs.is_empty());
    cx.update_window(harness.window, |_, w, app| {
        w.click("study-narrow-watch", app)
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "return to paused video", |w| {
        w.try_find("player-viewport").is_some() && w.try_find("approve-ai-quote").is_none()
    });
    cx.update_window(harness.window, |_, w, app| {
        w.click("study-rail-transcription", app)
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "resume the same prepared approval",
        |w| {
            w.try_find("approve-ai-quote")
                .is_some_and(|button| button.disabled() != Some(true))
        },
    );
    let after = commands::ai::get_app_snapshot(&harness.state).unwrap();
    assert_eq!(after.prepared_requests.len(), 1);
    assert_eq!(
        after.prepared_requests[0].id,
        snapshot.prepared_requests[0].id
    );
    assert!(after.jobs.is_empty());
    cx.update_window(harness.window, |_, w, app| w.click("close-ai-request", app))
        .unwrap();
    harness.wait_window(cx, harness.window, "explicitly close the review", |w| {
        w.try_find("empty-ai-transcription").is_some() && w.try_find("approve-ai-quote").is_none()
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn restored_gemini_4_override_is_ready_before_opening_request_options(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    crate::application::ai::fixtures::configure_offline_translation(&harness.state).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |s, cx| s.refresh(cx))
    });
    harness.wait(cx, "offline configuration", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .unwrap()
            .settings
            .credential_configured
    });
    let generation = harness
        .state
        .settings()
        .unwrap()
        .ai_configuration_generation;
    let cues = commands::subtitles::list_segments(&harness.state, "ui-media".into()).unwrap();
    let snapshot = commands::ai::get_app_snapshot(&harness.state).unwrap();
    let media = snapshot.media.iter().find(|m| m.id == "ui-media").unwrap();
    let signature = serde_json::to_string(&(
        &media.path,
        media.audio_stream_index,
        &media.learning_language,
        &media.explanation_language,
    ))
    .unwrap();
    let draft = serde_json::from_value(serde_json::json!({
        "id": "gemini-4-draft", "mediaId": "ui-media", "kind": "translate",
        "start": "00:00", "end": "00:00.900", "wholeMedia": false, "focusTerm": "",
        "aiConfigurationGeneration": generation,
        "sourceMediaSignature": signature,
        "sourceCueIds": ["ui-cue"], "sourceRevision": serde_json::to_string(&cues).unwrap(),
        "modelInputs": { "translation": {
            "enabled": "true", "modelId": "gemini-4-neon", "transcriptionMode": "subtitles",
            "maxOutputTokens": "4096", "thinkingLevel": "minimal", "thinkingBudget": "-"
        }}
    }))
    .unwrap();
    commands::continuations::save_ai_continuation(&harness.state, draft).unwrap();
    harness.update(cx, |root, window, cx| {
        root.ai.update(cx, |view, cx| {
            view.open_continuation("gemini-4-draft".into(), window, cx)
        })
    });
    harness.wait_window(cx, harness.window, "restored request", |window| {
        window.try_find("ai-request-options").is_some()
    });
    harness.wait_window(
        cx,
        harness.window,
        "offline quote from the restored override",
        |window| {
            window.try_find("approve-ai-quote").is_some()
                && window.try_find("override-request-model").is_none()
                && window
                    .try_find("model-thinking-adjustment")
                    .is_some_and(|notice| notice.visible())
        },
    );
    harness.wait(cx, "persisted normalized override", |_, _| {
        commands::continuations::list_ai_continuations(&harness.state)
            .unwrap()
            .iter()
            .any(|flow| flow.id == "gemini-4-draft" && flow.quote_id.is_some())
    });
    let saved = commands::continuations::list_ai_continuations(&harness.state)
        .unwrap()
        .into_iter()
        .find(|flow| flow.id == "gemini-4-draft")
        .unwrap();
    let raw = &saved.model_inputs["translation"];
    assert_eq!(raw["thinkingLevel"], "LOW");
    assert!(raw.get("thinkingBudget").is_none_or(String::is_empty));
    let model = &saved.models["translation"];
    assert_eq!(model.model_id, "gemini-4-neon");
    assert_eq!(model.max_output_tokens, 4096);
    assert_eq!(model.thinking_level.as_deref(), Some("LOW"));
    assert_eq!(model.thinking_budget, None);
    assert!(
        commands::ai::get_app_snapshot(&harness.state)
            .unwrap()
            .jobs
            .is_empty()
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn typing_a_gemini_4_id_clears_the_hidden_budget_and_keeps_focus(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.simulate_window_resize(harness.window, size(px(1600.), px(1500.)));
    harness.update(cx, |root, window, cx| {
        root.ai.update(cx, |view, cx| {
            view.open_continuation("ui-flow".into(), window, cx)
        });
    });
    harness.wait_window(cx, harness.window, "request options", |window| {
        window.try_find("ai-request-options").is_some()
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("ai-request-options", app);
        window.render_frame(app);
        window.click("override-request-model", app);
        window.render_frame(app);
        window.click("request-thinking-level-MINIMAL", app);
        window.click("request-thinking-budget", app);
        window.input("-", app);
        window.render_frame(app);
        assert_eq!(window.find("request-thinking-budget").value(), Some("-"));
        window.click("request-model-id", app);
        window.press("ctrl-a", app);
        window.input("Gemini-4-", app);
        window.render_frame(app);
        assert_eq!(window.find("request-model-id").value(), Some("Gemini-4-"));
    })
    .unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("request-thinking-budget").is_none());
        assert!(window.try_find("request-thinking-level-MINIMAL").is_none());
        window.input("neon", app);
        window.render_frame(app);
        assert_eq!(window.find("request-model-id").focused(), Some(true));
        assert_eq!(
            window.find("request-model-id").value(),
            Some("Gemini-4-neon")
        );
        let notice = window.find("model-thinking-adjustment");
        assert!(notice.visible());
        assert!(notice.label().unwrap().contains("thinking token budget"));
        assert!(notice.label().unwrap().contains("MINIMAL to LOW"));
        window.press("ctrl-a", app);
        window.input("other-model", app);
    })
    .unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(window.find("request-thinking-budget").value(), Some(""));
    })
    .unwrap();
    harness.wait(cx, "edited model with no hidden budget", |_, _| {
        commands::continuations::list_ai_continuations(&harness.state)
            .unwrap()
            .iter()
            .any(|flow| {
                flow.model_inputs.get("translation").is_some_and(|raw| {
                    raw.get("modelId").map(String::as_str) == Some("other-model")
                        && raw.get("thinkingBudget").is_none_or(String::is_empty)
                        && raw.get("thinkingLevel").map(String::as_str) == Some("LOW")
                })
            })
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
    harness.wait(cx, "AI request panel alongside the page", |root, app| {
        matches!(root.route, Route::Study(_))
            && root.ai.read(app).current_panel().is_some()
            && app.windows().len() == 1
    });
    let dialog = harness.window;
    cx.update_window(dialog, |_, window, app| {
        window.click("ai-request-options", app)
    })
    .unwrap();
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
        window.render_frame(app);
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
        window.click("request-thinking-level-HIGH", app);
        window.render_frame(app);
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
                    && value.model_inputs.get("transcription").is_some_and(|raw| {
                        raw.get("enabled").map(String::as_str) == Some("true")
                            && raw.get("transcriptionMode").map(String::as_str) == Some("subtitles")
                            && raw.get("thinkingLevel").map(String::as_str) == Some("HIGH")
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
    let store = surtitle_ai::AiStore::open(harness.root.path().join("data-v1/vertex-usage.sqlite"))
        .unwrap();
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
            .map(|s| &s.usage)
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
    harness.wait(cx, "AI request panel alongside the page", |root, app| {
        matches!(root.route, Route::Study(_))
            && root.ai.read(app).current_panel().is_some()
            && app.windows().len() == 1
    });
    let dialog = harness.window;
    let ack_btn = format!("request-ack-unknown-{attempt_id}");
    harness.wait_window(cx, dialog, "inline unknown panel visible", |w| {
        w.try_find("request-unknown-attempts").is_some() && w.try_find(ack_btn.clone()).is_some()
    });
    cx.update_window(dialog, |_, w, app| {
        for _ in 0..16 {
            if w.find(ack_btn.clone()).visible() {
                break;
            }
            w.scroll(
                "ai-request-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-140.))),
                app,
            );
            w.render_frame(app);
        }
        w.click(ack_btn.clone(), app);
    })
    .unwrap();
    harness.wait(cx, "unknown attempt acknowledged inline", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .map(|s| &s.usage)
            .is_some_and(|b| b.unknown_attempts.is_empty())
    });
    // Exercise the approval callback with an already persisted job, without dispatching HTTP.
    let source = harness.update(cx, |root, _, app| {
        root.ai.read(app).current_panel().unwrap().clone()
    });
    harness.update(cx, |root, _, app| {
        root.session.update(app, |_, cx| {
            cx.emit(crate::ui::session::UiEvent::AiApproved {
                source: super::super::ai::AiPanel::Request("different-request".into()),
                job_id: seeded.id.clone(),
            })
        });
    });
    cx.run_until_parked();
    assert!(cx.read(|app| harness.view.read(app).ai.read(app).current_panel() == Some(&source)));
    harness.update(cx, |root, _, app| {
        root.session.update(app, |_, cx| {
            cx.emit(crate::ui::session::UiEvent::AiApproved {
                source,
                job_id: seeded.id.clone(),
            })
        });
    });
    harness.wait_window(cx, dialog, "approved job replaces its own estimate", |w| {
        w.try_find("close-ai-review").is_some()
    });
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    cx.update_window(dialog, |_, w, app| w.click("close-ai-review", app))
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
    let snapshot = commands::ai::get_app_snapshot(&harness.state).unwrap();
    let job = snapshot
        .jobs
        .iter()
        .find(|job| job.id == seeded.id)
        .unwrap();
    let tab = match super::super::ai::ActivityGroup::job(job) {
        super::super::ai::ActivityGroup::Running => "activity-tab-running",
        super::super::ai::ActivityGroup::Attention => "activity-tab-attention",
        super::super::ai::ActivityGroup::History => "activity-tab-history",
    };
    cx.update_window(activity_window, |_, w, app| w.click(tab, app))
        .unwrap();
    let status_id = format!("job-live-status-{}", seeded.id);
    let preview_id = format!("job-live-preview-{}", seeded.id);
    harness.wait_window(cx, activity_window, "live runtime visible", |w| {
        w.try_find(status_id.clone()).is_some() && w.try_find(preview_id.clone()).is_some()
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn selected_subtitles_prepare_offline_and_wait_for_a_paid_action(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    crate::application::ai::fixtures::configure_offline_translation(&harness.state).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |s, cx| s.refresh(cx))
    });
    harness.wait(cx, "offline Vertex AI configuration", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|s| s.settings.credential_configured)
    });
    let cues = commands::subtitles::list_segments(&harness.state, "ui-media".into()).unwrap();
    harness.update(cx, |root, window, cx| {
        root.ai.update(cx, |view, cx| {
            view.request_for_cues(
                ai::AiIntent {
                    media_id: "ui-media".into(),
                    kind: ai::AiKind::Translation,
                    start_ms: 0,
                    end_ms: 900,
                    focus_term: None,
                },
                cues,
                window,
                cx,
            )
        })
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(450));
    harness.wait_window(
        cx,
        harness.window,
        "paid action after automatic offline preparation",
        |win| {
            win.try_find("approve-ai-quote")
                .is_some_and(|button| button.label() == Some("Translate (paid)"))
        },
    );
    let snapshot = commands::ai::get_app_snapshot(&harness.state).unwrap();
    assert_eq!(snapshot.prepared_requests.len(), 1);
    assert!(snapshot.jobs.is_empty());
    assert_eq!(snapshot.usage.totals.started_sends, 0);
    for (width, height) in [(1024., 720.), (760., 540.)] {
        cx.simulate_window_resize(harness.window, size(px(width), px(height)));
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let heading = window.find("ai-request-heading");
            assert_eq!(heading.role(), Some(gpui_kit::accesskit::Role::Heading));
            assert_eq!(heading.label(), Some("Translation"));
            super::keyboard::assert_accessible_static_text(
                window,
                "ai-request-destination-label",
                "Destination and model",
            );
            super::keyboard::assert_accessible_static_text(
                window,
                "ai-request-destination",
                "Vertex AI · gemini-offline-fixture · global",
            );
            super::keyboard::assert_accessible_static_text(
                window,
                "ai-request-material",
                "Subtitle text · 00:00:00.000–00:00:00.900",
            );
            super::keyboard::assert_accessible_static_text(
                window,
                "ai-request-target-language",
                "Translate into Japanese",
            );
            super::keyboard::assert_accessible_static_text(
                window,
                "ai-request-limit",
                "Up to 3 sends including retries (1 planned)",
            );
            assert!(window.find("ai-request-limit").visible());
            assert!(window.find("ai-request-target-language").visible());
            let paid = window.find("approve-ai-quote");
            assert!(paid.visible());
            let bounds = paid.bounds();
            assert!(bounds.left() >= px(0.) && bounds.right() <= px(width));
            assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(height));
            assert!(window.find("ai-stage-results").visible());
        })
        .unwrap();
    }
    let before = cx.read(|app| harness.view.read(app).ai.read(app).current_panel().cloned());
    for width in [840., 839.] {
        cx.simulate_window_resize(harness.window, size(px(width), px(540.)));
        let toggle_activity = |cx: &mut TestAppContext| {
            cx.update_window(harness.window, |_, window, app| {
                window.render_frame(app);
                if width >= 840. {
                    window.click("activity", app);
                } else {
                    window.click("title-bar-more", app);
                    window.press("down", app);
                    window.press("enter", app);
                }
            })
            .unwrap();
            cx.run_until_parked();
        };
        toggle_activity(cx);
        harness.wait_window(
            cx,
            harness.window,
            "index opens above prepared request",
            |window| window.try_find("activity-tab-attention").is_some(),
        );
        toggle_activity(cx);
        harness.wait_window(
            cx,
            harness.window,
            "original request restored below index",
            |window| {
                window
                    .try_find("approve-ai-quote")
                    .is_some_and(|b| b.visible())
            },
        );
        assert_eq!(
            before,
            cx.read(|app| harness.view.read(app).ai.read(app).current_panel().cloned())
        );
    }
    cx.update_window(harness.window, |_, window, app| {
        window.click("close-ai-request", app)
    })
    .unwrap();
    harness.close(cx);
}

#[cfg(feature = "e2e-test")]
#[gpui_kit::test]
fn partially_received_subtitles_open_results_without_retrying(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    crate::application::transcript::fixtures::seed_fixture_data(&harness.state).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |s, cx| s.refresh(cx))
    });
    harness.wait(cx, "partial transcript loaded", |root, app| {
        root.session.read(app).snapshot.as_ref().is_some_and(|s| {
            s.jobs
                .iter()
                .any(|j| j.media_id.as_deref() == Some("e2e-transcript-pending"))
        })
    });
    let snapshot = commands::ai::get_app_snapshot(&harness.state).unwrap();
    let job = snapshot
        .jobs
        .iter()
        .find(|j| j.media_id.as_deref() == Some("e2e-transcript-pending"))
        .unwrap();
    let before = job.usage;
    assert_eq!(job.request_counts.succeeded, 1);
    assert_eq!(job.request_counts.total, 2);
    harness.update(cx, |root, window, cx| {
        root.ai
            .update(cx, |ai, cx| ai.open_job(job.id.clone(), window, cx))
    });
    harness.wait_window(
        cx,
        harness.window,
        "local controls for received transcript",
        |window| {
            window
                .try_find("adopt-transcript-review")
                .is_some_and(|action| action.visible())
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        assert!(window.try_find("approve-reviewed-quote").is_none());
        window.click("ai-stage-running", app);
        window.render_frame(app);
        super::keyboard::assert_accessible_static_text(
            window,
            "ai-review-block-count",
            "Successful blocks 1 / 2",
        );
        assert!(window.try_find("retry-ai-estimate").is_some());
        assert!(window.try_find("adopt-transcript-review").is_none());
        assert!(window.find("review-received-results").visible());
        window.click("review-received-results", app);
        window.render_frame(app);
        assert!(window.find("adopt-transcript-review").visible());
    })
    .unwrap();
    let after = commands::ai::get_app_snapshot(&harness.state).unwrap();
    assert_eq!(
        after.jobs.iter().find(|j| j.id == job.id).unwrap().usage,
        before
    );
    harness.close(cx);
}

#[cfg(feature = "e2e-test")]
fn open_saved_translation(harness: &Harness, cx: &mut TestAppContext) -> String {
    crate::application::ai::fixtures::seed_saved_translation(&harness.state).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |s, cx| s.refresh(cx))
    });
    harness.wait(cx, "saved translation fixture", |root, app| {
        root.session.read(app).snapshot.as_ref().is_some_and(|s| {
            s.jobs
                .iter()
                .any(|j| j.media_id.as_deref() == Some("e2e-ai-recovery"))
        })
    });
    let job = commands::ai::get_app_snapshot(&harness.state)
        .unwrap()
        .jobs
        .into_iter()
        .find(|j| j.media_id.as_deref() == Some("e2e-ai-recovery"))
        .unwrap();
    harness.update(cx, |root, window, cx| {
        root.ai
            .update(cx, |ai, cx| ai.open_job(job.id.clone(), window, cx))
    });
    harness.wait_window(
        cx,
        harness.window,
        "saved bilingual text visible",
        |window| window.try_find("ai-translation-0-1-text").is_some(),
    );
    harness.drain_callbacks(cx);
    job.id
}

#[cfg(feature = "e2e-test")]
#[gpui_kit::test]
fn saved_translation_exposes_its_source_and_translated_text_in_reading_order(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    open_saved_translation(&harness, cx);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        super::keyboard::assert_accessible_static_text(
            window,
            "ai-translation-0-summary",
            "Saved translation #1 · not applied (source text and timing stay the same)",
        );
        assert_eq!(
            window.find(("apply-saved-translation", 0usize)).label(),
            Some("Update subtitle translations locally")
        );
        let mut previous = None;
        for (id, expected) in [
            ("ai-translation-0-0-source", "Hello."),
            ("ai-translation-0-0-text", "こんにちは。"),
            ("ai-translation-0-1-source", "See you tomorrow."),
            ("ai-translation-0-1-text", "また明日。"),
        ] {
            super::keyboard::assert_accessible_static_text(window, id, expected);
            let top = window.find(id).bounds().top();
            assert!(previous.is_none_or(|value| value < top));
            previous = Some(top);
        }
        let bounds = window.find("ai-translation-0-0-text").bounds();
        window.drag(
            point(bounds.left() + px(1.), bounds.center().y),
            point(bounds.left() + px(100.), bounds.center().y),
            app,
        );
        window.press("ctrl-c", app);
        assert_eq!(
            app.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("こんにちは。")
        );

        let bounds = window.find("ai-translation-0-1-source").bounds();
        window.drag(
            point(bounds.left() + px(1.), bounds.center().y),
            point(bounds.left() + px(27.), bounds.center().y),
            app,
        );
        let selected = gpui_kit::base::TextSelection::selected_text(window, app);
        assert!(selected.starts_with("See") && selected.len() < "See you tomorrow.".len());
        window.press("ctrl-c", app);
        assert_eq!(
            app.read_from_clipboard().and_then(|item| item.text()),
            Some(selected)
        );
    })
    .unwrap();
    harness.close(cx);
}

#[cfg(feature = "e2e-test")]
#[gpui_kit::test]
fn saved_translation_virtualizes_one_thousand_cues_and_keeps_its_row_anchor(
    cx: &mut TestAppContext,
) {
    use crate::application::ai::{SavedAiResult, SavedTranslation};

    let harness = Harness::open(cx);
    let job = open_saved_translation(&harness, cx);
    let saved = |ordinal, count| SavedAiResult {
        job_id: job.clone(),
        ordinal,
        applied: false,
        can_apply: true,
        blocked_reason: None,
        translations: (0..count)
            .map(|index| SavedTranslation {
                source: format!("Source {index}"),
                translation: format!(
                    "Translation {index} {}",
                    "sample phrase ".repeat(if index % 3 == 0 { 36 } else { 1 }),
                ),
                start_ms: index * 1_000,
                end_ms: index * 1_000 + 850,
            })
            .collect(),
    };
    let replace = |results, cx: &mut TestAppContext| {
        harness.update(cx, |root, _, cx| {
            root.ai.update(cx, |ai, cx| {
                ai.replace_saved_translations_for_test(&job, results, cx);
            });
        });
    };
    let observe = |cx: &TestAppContext| {
        cx.read(|app| {
            harness
                .view
                .read(app)
                .ai
                .read(app)
                .saved_translation_list_for_test(&job, app)
        })
    };
    replace(vec![saved(4, 1_000)], cx);
    let (list, _) = observe(cx);
    assert_eq!(list.item_count(), 1_001);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.find("ai-translation-4-summary").visible());
        assert!(window.try_find("ai-translation-4-999-text").is_none());
        for _ in 0..20 {
            if window.find("ai-review-saved-scroll").focused() == Some(true) {
                break;
            }
            window.press("tab", app);
            window.render_frame(app);
        }
        assert_eq!(window.find("ai-review-saved-scroll").focused(), Some(true));
        window.press("pagedown", app);
        window.render_frame(app);
        assert!(list.logical_scroll_top().item_ix > 0);
        window.press("end", app);
        window.render_frame(app);
        assert!(window.find("ai-translation-4-999-text").visible());
        window.press("home", app);
        window.render_frame(app);
        assert!(window.find("ai-translation-4-summary").visible());

        list.scroll_to(gpui_kit::ListOffset {
            item_ix: 501,
            offset_in_item: px(8.),
        });
        window.refresh();
        window.render_frame(app);
        assert!(window.find("ai-translation-4-500-text").visible());
        assert!(window.try_find("ai-translation-4-0-text").is_none());
        assert!(window.try_find("ai-translation-4-999-text").is_none());
    })
    .unwrap();
    let (_, rendered) = observe(cx);
    assert!(
        (1..100).contains(&rendered),
        "built {rendered} translation rows"
    );
    assert_eq!(list.logical_scroll_top().offset_in_item, px(8.));

    let mut blocked = saved(0, 1);
    blocked.can_apply = false;
    blocked.blocked_reason = Some("The source changed before this result was applied.".into());
    replace(vec![blocked, saved(4, 1_000)], cx);
    assert_eq!(list.logical_scroll_top().item_ix, 504);
    assert_eq!(list.logical_scroll_top().offset_in_item, px(8.));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.find("ai-translation-4-500-text").visible());
        assert_eq!(list.logical_scroll_top().offset_in_item, px(8.));

        list.scroll_to(gpui_kit::ListOffset::default());
        window.refresh();
        window.render_frame(app);
        assert!(window.find("ai-translation-0-summary").visible());
        list.scroll_to(gpui_kit::ListOffset {
            item_ix: 2,
            offset_in_item: px(0.),
        });
        window.refresh();
        window.render_frame(app);
        super::keyboard::assert_accessible_static_text(
            window,
            "ai-translation-0-blocked",
            "The source changed before this result was applied.",
        );
        assert_eq!(
            window.find(("apply-saved-translation", 0usize)).disabled(),
            Some(true)
        );
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn preparation_counts_use_elapsed_time_and_a_known_total_only(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    for locale in ["ja", "en"] {
        let mut settings = harness.state.settings().unwrap();
        settings.locale = locale.into();
        commands::models::update_settings(&harness.state, settings).unwrap();
        harness.update(cx, |root, _, cx| {
            root.session.update(cx, |session, cx| session.refresh(cx))
        });
        harness.wait(cx, "selected language", |root, app| {
            root.session.read(app).text("ja", "en") == locale
        });
        cx.read(|app| {
            let mut progress = surtitle_ai::PreparationProgress {
                phase: "extracting".into(),
                processed_ms: 125_000,
                total_ms: 600_000,
                completed_chunks: 2,
                total_chunks: 0,
            };
            let text = |p: &surtitle_ai::PreparationProgress| {
                super::super::ai::preparation_metrics(p, true, app).unwrap()
            };
            assert_eq!(
                text(&progress),
                if locale == "ja" {
                    "02:05 / 10:00 · 2 ブロック抽出済み"
                } else {
                    "02:05 / 10:00 · 2 blocks extracted"
                }
            );
            progress.total_chunks = 5;
            assert_eq!(
                text(&progress),
                if locale == "ja" {
                    "02:05 / 10:00 · 2 / 5 ブロック"
                } else {
                    "02:05 / 10:00 · 2 / 5 blocks"
                }
            );
        });
    }
    harness.close(cx);
}

#[gpui_kit::test]
fn unapproved_request_without_an_open_editor_can_be_discarded(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let store = surtitle_ai::AiStore::open(harness.root.path().join("data-v1/vertex-usage.sqlite"))
        .unwrap();
    let plan = surtitle_ai::PreparedJob::new(
        "Unfinished offline request".into(),
        "offline".into(),
        "offline-key".into(),
        surtitle_ai::PreparationBinding {
            media_id: "ui-media".into(),
            transcript_revision: "fixture".into(),
            source_sha256: surtitle_ai::sha256_bytes(b"source"),
            settings_sha256: surtitle_ai::sha256_bytes(b"settings"),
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
        crate::application::models::fixture_execution(),
    )
    .unwrap();
    let id = store.prepare(plan).unwrap().id;
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |s, cx| s.refresh(cx))
    });
    harness.route(cx, "activity");
    let opener = format!("open-estimate-{id}");
    harness.wait_window(
        cx,
        harness.window,
        "unapproved estimate recovered after closing its editor",
        |w| w.try_find(opener.clone()).is_some(),
    );
    cx.update_window(harness.window, |_, w, app| {
        for _ in 0..12 {
            if w.find(opener.clone()).visible() {
                break;
            }
            w.scroll(
                "ai-activity-scroll",
                gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-140.))),
                app,
            );
            w.render_frame(app);
        }
        w.click(opener, app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "unapproved request discard action",
        |w| w.try_find("review-delete-job").is_some(),
    );
    cx.update_window(harness.window, |_, w, app| {
        w.click("review-delete-job", app)
    })
    .unwrap();
    assert!(store.job_exists(&id).unwrap());
    cx.update_window(harness.window, |_, w, app| {
        w.render_frame(app);
        w.click("review-delete-job", app);
    })
    .unwrap();
    harness.wait(cx, "estimate discarded", |_, _| {
        store.job_was_deleted(&id).unwrap()
    });
    harness.drain_callbacks(cx);
    assert!(
        commands::ai::get_app_snapshot(&harness.state)
            .unwrap()
            .prepared_requests
            .iter()
            .all(|q| q.id != id)
    );
    assert_eq!(store.summary().unwrap().totals.started_sends, 0);
    harness.close(cx);
}
