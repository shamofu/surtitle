// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

#[gpui_kit::test]
fn notebook_left_aligned_details_and_filter_preserve_the_visible_row(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut card = commands::cards::get_card_edit_state(&harness.state, "ui-card".into())
        .unwrap()
        .card;
    for index in 0..40 {
        card.id = format!("notebook-layout-{index}");
        card.term = format!("Fixture phrase {index}");
        card.suspended = index == 39;
        card.examples[0].id = format!("notebook-layout-example-{index}");
        card.examples[0].capture_key = format!("test:notebook-layout-{index}");
        store.put_card(&card).unwrap();
    }
    harness.state.changes.publish(ChangeDomain::Cards, None);
    harness.wait(cx, "41 cards loaded", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.cards.len() == 41)
    });
    cx.simulate_window_resize(harness.window, size(px(1600.), px(1000.)));
    harness.route(cx, "cards");
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let list = window.find("notebook-cards-list").bounds();
        let details = window.find(("card-details", 0usize)).bounds();
        assert_eq!(list.size.width, px(crate::ui::style::WORKSPACE_MAX_WIDTH));
        assert_eq!(list.center().x, px(800.));
        assert!((details.left() - list.left() - px(18.)).abs() <= px(1.));
        assert!(details.size.width < px(240.));

        for _ in 0..4 {
            window.scroll(
                "notebook-cards-list",
                ScrollDelta::Pixels(point(px(0.), px(-550.))),
                app,
            );
            window.render_frame(app);
        }
        let (id, offset) = (0..39)
            .rev()
            .find_map(|index| {
                let id = format!("phrase-notebook-layout-{index}");
                let card = window.try_find(id.clone())?;
                let bounds = card.bounds();
                (card.visible() && bounds.top() < list.top() && bounds.bottom() > list.top())
                    .then_some((id, list.top() - bounds.top()))
            })
            .expect("a retained card crosses the top of the viewport");
        for filter in ["card-status-due", "card-status-all"] {
            window.click(filter, app);
            window.render_frame(app);
            let retained = window.find(id.clone());
            assert!(retained.visible());
            assert_eq!(
                window.find("notebook-cards-list").bounds().top() - retained.bounds().top(),
                offset
            );
        }
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
#[ignore = "uses the local FFmpeg/ffprobe pair from SURTITLE_TEST_FFMPEG"]
fn watch_capture_promote_review_and_return(cx: &mut TestAppContext) {
    // Ticks replace media playback on GPUI's fake platform. The editor, SQLite
    // transactions, source validation, audio extraction, and review are real.
    for keyboard in [false, true] {
        let harness = Harness::open(cx);
        let ffmpeg = std::env::var("SURTITLE_TEST_FFMPEG").expect("path to ffmpeg");
        let request = crate::application::tool_runtime::ProviderRequest {
            tool_id: "ffmpeg".into(),
            provider: "external".into(),
            path: Some(ffmpeg),
        };
        harness
            .host
            .runtime()
            .block_on(crate::application::tool_runtime::set_tool_provider(
                harness.state.clone(),
                request,
            ))
            .unwrap();
        let mut store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
        let mut media = store.media("ui-media").unwrap();
        let path = harness.root.path().join("lesson.wav");
        std::fs::write(
            &path,
            crate::application::transcript::fixtures::fixture_wav(4),
        )
        .unwrap();
        media.path = path.to_string_lossy().into_owned();
        media.audio_stream_index = Some(0);
        media.duration_ms = 4000;
        store.put_media(&media).unwrap();
        store.delete_card("ui-card").unwrap();
        let base = store.list_segments(&media.id).unwrap().remove(0);
        let cues: Vec<_> = ["Come in.", "Take a seat.", "Make yourself at home."]
            .into_iter()
            .enumerate()
            .map(|(i, line)| SubtitleSegment {
                id: format!("capture-{i}"),
                start_ms: i as u64 * 1000,
                end_ms: i as u64 * 1000 + 900,
                text: line.into(),
                ..base.clone()
            })
            .collect();
        store.set_segments(&media.id, &cues).unwrap();
        let mut settings = harness.state.settings().unwrap();
        settings.review_autoplay_audio = false;
        commands::models::update_settings(&harness.state, settings).unwrap();
        harness
            .state
            .changes
            .publish(ChangeDomain::Media, Some(media.id.clone()));
        harness.update(cx, |root, _, cx| {
            root.session.update(cx, |s, cx| s.refresh(cx))
        });
        cx.update_window(harness.window, |_, window, app| {
            if keyboard {
                for _ in 0..40 {
                    if window.find(("study", 0usize)).focused() == Some(true) {
                        break;
                    }
                    window.press("tab", app);
                }
                assert_eq!(window.find(("study", 0usize)).focused(), Some(true));
                window.press("enter", app);
            } else {
                window.click(("study", 0usize), app);
            }
        })
        .unwrap();
        harness.wait_window(cx, harness.window, "three cues ready", |window| {
            window.try_find("cue-save-capture-2").is_some()
        });
        for (i, cue) in cues.iter().enumerate() {
            harness.update(cx, |root, _, cx| {
                root.session.update(cx, |s, cx| {
                    s.player.media_id = Some(media.id.clone());
                    s.player.position_ms = cue.start_ms + 100;
                    cx.notify();
                })
            });
            cx.update_window(harness.window, |_, window, cx| {
                window.render_frame(cx);
                if keyboard {
                    window.press("s", cx);
                } else {
                    window.click(format!("cue-save-{}", cue.id), cx);
                }
            })
            .unwrap();
            harness.wait(cx, "captured candidate", |root, app| {
                root.session
                    .read(app)
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s.candidates.len() == i + 1)
            });
        }
        cx.update_window(harness.window, |_, w, app| {
            if keyboard {
                w.press("b", app);
            } else {
                w.click("cards", app);
            }
        })
        .unwrap();
        for remaining in (1..=3).rev() {
            harness.wait_window(cx, harness.window, "candidate ready to promote", |w| {
                w.try_find("save-source")
                    .is_some_and(|node| node.disabled() != Some(true))
            });
            cx.update_window(harness.window, |_, w, app| {
                if keyboard {
                    w.press("enter", app);
                } else if remaining == 2 {
                    w.click("choose-example-card", app);
                    w.render_frame(app);
                    let cards = store.list_cards().unwrap();
                    assert_eq!(cards.len(), 1);
                    assert_eq!(store.study_candidates().unwrap().len(), 2);
                    w.click(("choose-card", 0_usize), app);
                } else {
                    w.click("save-source", app);
                }
            })
            .unwrap();
            // Debug builds verify both external executables for each clip. Their
            // cryptographic checks can take longer than a GUI-only transition.
            let deadline = Instant::now() + Duration::from_secs(90);
            loop {
                cx.executor().advance_clock(Duration::from_millis(20));
                cx.run_until_parked();
                let disabled = cx.update_window(harness.window,|_,w,app|{
                    w.render_frame(app);
                    if let Some(error)=w.try_find("source-error") {panic!("promotion failed (keyboard={keyboard}, remaining={remaining}): {:?}", error.value());}
                    w.try_find("save-source").and_then(|node|node.disabled())
                }).unwrap();
                if store.study_candidates().unwrap().len() == remaining - 1 {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "promotion timed out, keyboard={keyboard}, remaining={remaining}, disabled={disabled:?}"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            harness.wait(cx, "updated notebook", |root, app| {
                root.session
                    .read(app)
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s.candidates.len() == remaining - 1)
            });
        }
        let cards = store.list_cards().unwrap();
        let expected_cards = if keyboard { 3 } else { 2 };
        assert_eq!(cards.len(), expected_cards);
        assert_eq!(
            cards.iter().map(|card| card.examples.len()).sum::<usize>(),
            3
        );
        assert!(cards.iter().flat_map(|card| &card.examples).all(|example| {
            example
                .audio_path
                .as_ref()
                .is_some_and(|p| std::path::Path::new(p).exists())
        }));
        harness.wait_window(cx, harness.window, "start review", |w| {
            w.try_find("notebook-review").is_some()
        });
        cx.update_window(harness.window, |_, w, app| {
            if keyboard {
                w.press("enter", app);
            } else {
                w.click("notebook-review", app);
            }
        })
        .unwrap();
        for _ in 0..expected_cards {
            harness.wait_window(cx, harness.window, "recall prompt", |w| {
                w.try_find("review-reveal")
                    .is_some_and(|n| n.disabled() != Some(true))
            });
            cx.update_window(harness.window, |_, w, app| {
                if keyboard {
                    w.press("space", app);
                } else {
                    w.click("review-reveal", app);
                }
            })
            .unwrap();
            harness.wait_window(cx, harness.window, "revealed rating", |w| {
                w.try_find("good")
                    .is_some_and(|n| n.disabled() != Some(true))
            });
            cx.update_window(harness.window, |_, w, app| {
                if keyboard {
                    w.press("3", app);
                } else {
                    w.click("good", app);
                }
            })
            .unwrap();
        }
        harness.wait_window(cx, harness.window, "return to named work", |w| {
            w.try_find("review-library")
                .is_some_and(|n| n.label() == Some("Return to Local practice"))
        });
        cx.update_window(harness.window, |_, w, app| {
            if keyboard {
                w.press("enter", app);
            } else {
                w.click("review-library", app);
            }
        })
        .unwrap();
        harness.wait(cx, "returned to original work", |root, _| {
            root.route == Route::Study(media.id.clone())
        });
        assert!(
            store
                .list_cards()
                .unwrap()
                .iter()
                .all(|card| card.review_count == 1)
        );
        harness.close(cx);
    }
}

fn click_ready(harness: &Harness, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) {
    let id = id.into();
    harness.wait_window(cx, harness.window, &format!("enabled {id:?}"), |win| {
        win.try_find(id.clone())
            .is_some_and(|button| button.visible() && button.disabled() != Some(true))
    });
    cx.update_window(harness.window, |_, window, app| window.click(id, app))
        .unwrap();
}

fn scene_fixture(harness: &Harness, cx: &mut TestAppContext, language: &str) -> Store {
    crate::application::ai::fixtures::configure_mock(
        &harness.state,
        surtitle_ai::MockScenario::Success,
    )
    .unwrap();
    let mut settings = harness.state.settings().unwrap();
    settings.locale = language.into();
    settings.review_autoplay_audio = false;
    settings.ai_pacing_interval_ms = 0;
    commands::models::update_settings(&harness.state, settings).unwrap();
    let mut db = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = db.media("ui-media").unwrap();
    let path = harness.root.path().join("lesson.wav");
    std::fs::write(
        &path,
        crate::application::transcript::fixtures::fixture_wav(6),
    )
    .unwrap();
    media.path = path.to_string_lossy().into_owned();
    media.duration_ms = 6_000;
    media.audio_stream_index = Some(0);
    db.put_media(&media).unwrap();
    let original = db.segment("ui-cue").unwrap();
    let mut cues = vec![original.clone()];
    for (i, line) in [
        "We feel at home here.",
        "Make them feel at home.",
        "I feel right at home.",
        "You seem at home here.",
        "He feels at home on stage.",
    ]
    .into_iter()
    .enumerate()
    {
        cues.push(SubtitleSegment {
            id: format!("other-{i}"),
            start_ms: (i as u64 + 1) * 1000,
            end_ms: (i as u64 + 1) * 1000 + 900,
            text: line.into(),
            translation: Some(format!("別の用例 {i}")),
            ..original.clone()
        });
    }
    db.set_segments("ui-media", &cues).unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Media, Some(media.id));
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx))
    });
    harness.wait(cx, "mock and new subtitles", |root, app| {
        root.session.read(app).snapshot.as_ref().is_some_and(|s| {
            s.settings.locale == language
                && s.settings.credential_configured
                && s.media[0].segment_count == 6
        })
    });
    cx.simulate_window_resize(harness.window, size(px(1540.), px(1140.)));
    db
}

#[gpui_kit::test]
fn localized_scene_picker_approves_search_then_one_batch_without_changing_subtitles(
    cx: &mut TestAppContext,
) {
    for language in ["ja", "en"] {
        let harness = Harness::open(cx);
        let db = scene_fixture(&harness, cx, language);
        let sends = || {
            commands::ai::get_app_snapshot(&harness.state)
                .unwrap()
                .usage
                .totals
                .started_sends
        };
        click_ready(&harness, cx, ("study", 0usize));
        click_ready(&harness, cx, "study-rail-suggestions");
        click_ready(&harness, cx, "ai-vocabulary");
        harness.wait_window(cx, harness.window, "localized decision approval", |w| {
            w.try_find("approve-ai-quote").is_some_and(|btn| {
                btn.label()
                    == Some(if language == "ja" {
                        "有料で場面を探す"
                    } else {
                        "Find scenes (paid)"
                    })
            })
        });
        assert_eq!(sends(), 0);
        click_ready(&harness, cx, "approve-ai-quote");
        click_ready(&harness, cx, "ai-stage-results");
        click_ready(&harness, cx, "show-study-scenes");
        harness.wait_window(cx, harness.window, "four available scenes", |w| {
            w.try_find(("scene-select", 3usize)).is_some()
                && w.try_find(("scene-select", 4usize)).is_none()
                && w.try_find("study-selected-scenes")
                    .is_some_and(|b| b.disabled() == Some(true))
        });
        click_ready(&harness, cx, ("scene-select", 0usize));
        click_ready(&harness, cx, ("scene-select", 1usize));
        click_ready(&harness, cx, "study-selected-scenes");
        harness.wait_window(cx, harness.window, "localized study approval", |w| {
            w.try_find("approve-ai-quote").is_some_and(|btn| {
                btn.label()
                    == Some(if language == "ja" {
                        "有料で訳と使い方を生成"
                    } else {
                        "Generate notes (paid)"
                    })
            })
        });
        assert_eq!(sends(), 1);
        click_ready(&harness, cx, "approve-ai-quote");
        click_ready(&harness, cx, "ai-stage-results");
        click_ready(&harness, cx, "show-study-scenes");
        harness.wait(cx, "two generated notes", |_, _| {
            commands::ai::study_panel(&harness.state, "ui-media", None)
                .unwrap()
                .candidates
                .len()
                == 2
        });
        assert_eq!(sends(), 2);
        assert_eq!(
            db.segment("other-0").unwrap().translation.as_deref(),
            Some("別の用例 0")
        );

        click_ready(&harness, cx, "study-rail-transcript");
        click_ready(&harness, cx, "cue-select-other-0");
        cx.update_window(harness.window, |_, window, app| {
            window.click_with_modifiers("cue-select-other-1", gpui_kit::Modifiers::shift(), app);
        })
        .unwrap();
        click_ready(&harness, cx, "explore-meaning");
        harness.wait_window(
            cx,
            harness.window,
            "both stored notes without a paid action",
            |w| {
                w.try_find("meaning-batch").is_some_and(|b| b.visible())
                    && w.try_find("ai-explanation").is_none()
            },
        );
        click_ready(&harness, cx, "study-rail-transcript");
        click_ready(&harness, cx, "cue-select-other-1");
        click_ready(&harness, cx, "explore-meaning");
        harness.wait_window(cx, harness.window, "stored scene translation", |w| {
            w.try_find("meaning-translation")
                .is_some_and(|b| b.label() == Some("模擬訳：We feel at home here."))
                && w.try_find("ai-explanation").is_none()
        });
        cx.update_window(harness.window, |_, window, app| window.press("s", app))
            .unwrap();
        harness.wait(cx, "keyboard save of study note", |_, _| {
            db.study_candidates().unwrap().len() == 1
        });
        let saved = db.study_candidates().unwrap();
        assert_eq!(
            saved[0].draft.fields.get("translation").map(String::as_str),
            Some("模擬訳：We feel at home here.")
        );
        assert_eq!(sends(), 2);
        harness.close(cx);
    }
}

fn wait_for_clip(harness: &Harness, cx: &mut TestAppContext, ready: impl Fn() -> bool) {
    // The external FFmpeg pair is integrity checked before extracting any audio.
    let deadline = Instant::now() + Duration::from_secs(90);
    while !ready() {
        cx.executor().advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
        cx.update_window(harness.window, |_, w, app| {
            w.render_frame(app);
            if let Some(error) = w
                .try_find("suggestions-error")
                .or_else(|| w.try_find("source-error"))
            {
                panic!(
                    "adding example failed: {:?} {:?}",
                    error.label(),
                    error.value()
                );
            }
        })
        .unwrap();
        assert!(
            Instant::now() < deadline,
            "timed out extracting example audio"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn reveal_clip(harness: &Harness, cx: &mut TestAppContext, source: &str, translation: &str) {
    harness.wait_window(cx, harness.window, "playable review prompt", |w| {
        w.try_find("review-audio").is_some_and(|b| b.visible())
            && w.try_find("review-translation").is_none()
    });
    click_ready(harness, cx, "review-reveal");
    harness.wait_window(
        cx,
        harness.window,
        "translation of the playing example",
        |w| {
            w.try_find("review-original")
                .is_some_and(|n| n.value() == Some(source))
                && w.try_find("review-translation")
                    .is_some_and(|n| n.value() == Some(translation))
        },
    );
}

#[gpui_kit::test]
#[ignore = "uses the local FFmpeg/ffprobe pair from SURTITLE_TEST_FFMPEG"]
fn find_and_confirm_another_example_on_the_same_card_with_audio(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let db = scene_fixture(&harness, cx, "ja");
    db.delete_card("ui-card").unwrap();
    let mut other = db.segment("other-0").unwrap();
    other.text = "Make yourself at home upstairs.".into();
    db.edit_segment(&other).unwrap();
    harness.state.changes.publish(ChangeDomain::Cards, None);
    harness.wait(cx, "empty notebook", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|s| s.cards.is_empty())
    });
    let provider = crate::application::tool_runtime::ProviderRequest {
        tool_id: "ffmpeg".into(),
        provider: "external".into(),
        path: Some(std::env::var("SURTITLE_TEST_FFMPEG").expect("path to ffmpeg")),
    };
    harness
        .host
        .runtime()
        .block_on(crate::application::tool_runtime::set_tool_provider(
            harness.state.clone(),
            provider,
        ))
        .unwrap();
    click_ready(&harness, cx, ("study", 0usize));
    click_ready(&harness, cx, "study-rail-suggestions");
    click_ready(&harness, cx, "ai-vocabulary");
    click_ready(&harness, cx, "approve-ai-quote");
    click_ready(&harness, cx, "ai-stage-results");
    click_ready(&harness, cx, "show-study-scenes");
    click_ready(&harness, cx, ("scene-select", 0usize));
    click_ready(&harness, cx, "study-selected-scenes");
    click_ready(&harness, cx, "approve-ai-quote");
    click_ready(&harness, cx, "ai-stage-results");
    click_ready(&harness, cx, ("save-ai-vocabulary", 0usize));
    harness.wait(cx, "generated study candidate", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|s| s.candidates.len() == 1)
    });
    harness.route(cx, "cards");
    click_ready(&harness, cx, "save-source");
    wait_for_clip(&harness, cx, || db.list_cards().unwrap().len() == 1);
    let card = db.list_cards().unwrap().remove(0);
    assert_eq!(card.example, "Make yourself at home.");
    assert_eq!(card.meaning, "模擬の語義");
    assert_eq!(card.explanation.as_deref(), Some("Offline mock study tip."));
    assert_eq!(
        card.example_translation(&card.examples[0]),
        Some("模擬訳：Make yourself at home.")
    );
    assert_eq!(
        db.segment("ui-cue").unwrap().translation.as_deref(),
        Some("くつろいでください。")
    );
    click_ready(&harness, cx, "notebook-review");
    reveal_clip(
        &harness,
        cx,
        "Make yourself at home.",
        "模擬訳：Make yourself at home.",
    );
    click_ready(&harness, cx, "good");
    harness.wait(cx, "first review recorded", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|s| s.cards.iter().any(|c| c.review_count == 1))
    });
    let previous = db.card(&card.id).unwrap();
    harness.route(cx, "cards");
    click_ready(&harness, cx, ("card-details", 0usize));
    click_ready(&harness, cx, ("find-examples", 0usize));
    click_ready(&harness, cx, "ai-vocabulary");
    harness.wait_window(
        cx,
        harness.window,
        "separate consent for example lookup",
        |w| {
            w.try_find("approve-ai-quote")
                .is_some_and(|btn| btn.label() == Some("有料で用例を探す"))
        },
    );
    click_ready(&harness, cx, "approve-ai-quote");
    click_ready(&harness, cx, "ai-stage-results");
    click_ready(&harness, cx, "show-study-scenes");
    assert_eq!(db.card(&previous.id).unwrap().examples.len(), 1);
    click_ready(&harness, cx, ("add-scene-example", 0usize));
    wait_for_clip(&harness, cx, || {
        db.card(&previous.id).unwrap().examples.len() == 2
    });
    let updated = db.card(&previous.id).unwrap();
    assert_eq!(updated.due_at, previous.due_at);
    assert_eq!(updated.review_count, previous.review_count);
    assert_eq!(
        updated.last_reviewed_example_id,
        previous.last_reviewed_example_id
    );
    assert_eq!(
        updated
            .memory
            .map(|state| (state.stability, state.difficulty)),
        previous
            .memory
            .map(|state| (state.stability, state.difficulty))
    );
    assert_eq!(
        updated.example_translation(&updated.examples[1]),
        Some("別の用例 0")
    );
    assert_eq!(
        updated.examples[1].original_text().as_deref(),
        Some("Make yourself at home upstairs.")
    );
    assert!(
        updated.examples[1]
            .audio_path
            .as_deref()
            .is_some_and(|p| std::path::Path::new(p).is_file())
    );
    assert_eq!(
        commands::ai::get_app_snapshot(&harness.state)
            .unwrap()
            .usage
            .totals
            .started_sends,
        3
    );
    harness.wait(cx, "both playable examples loaded", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|s| s.cards[0].examples.len() == 2)
    });
    let backend = cx.read(|app| harness.view.read(app).session.read(app).backend.clone());
    let due = surtitle_core::datetime::parse_rfc3339(&updated.due_at).unwrap();
    backend.set_test_utc(due.datetime() + time::Duration::MILLISECOND);
    harness.route(cx, "review");
    reveal_clip(
        &harness,
        cx,
        "Make yourself at home upstairs.",
        "別の用例 0",
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn untranslated_search_match_can_be_studied_and_confirmed_separately(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let db = scene_fixture(&harness, cx, "en");
    let mut first = db.segment("other-0").unwrap();
    first.translation = None;
    db.edit_segment(&first).unwrap();
    harness.route(cx, "cards");
    click_ready(&harness, cx, ("card-details", 0usize));
    click_ready(&harness, cx, ("find-examples", 0usize));
    click_ready(&harness, cx, "ai-vocabulary");
    click_ready(&harness, cx, "approve-ai-quote");
    click_ready(&harness, cx, "ai-stage-results");
    click_ready(&harness, cx, "show-study-scenes");
    click_ready(&harness, cx, ("study-example", 0usize));
    harness.wait_window(
        cx,
        harness.window,
        "approval for a missing translation",
        |w| {
            w.try_find("approve-ai-quote")
                .is_some_and(|btn| btn.label() == Some("Generate notes (paid)"))
        },
    );
    assert_eq!(
        commands::ai::get_app_snapshot(&harness.state)
            .unwrap()
            .usage
            .totals
            .started_sends,
        1
    );
    click_ready(&harness, cx, "approve-ai-quote");
    click_ready(&harness, cx, "ai-stage-results");
    click_ready(&harness, cx, "show-study-scenes");
    harness.wait_window(
        cx,
        harness.window,
        "same card with a translated match awaiting confirmation",
        |w| {
            w.try_find(("add-scene-example", 0usize))
                .is_some_and(|b| b.disabled() != Some(true))
                && w.try_find(("study-example", 0usize)).is_none()
        },
    );
    let list = commands::ai::study_panel(&harness.state, "ui-media", Some("ui-card"))
        .unwrap()
        .scenes
        .unwrap();
    assert_eq!(
        list.picks[0].translation.as_deref(),
        Some("模擬訳：We feel at home here.")
    );
    assert!(db.segment("other-0").unwrap().translation.is_none());
    assert_eq!(db.card("ui-card").unwrap().examples.len(), 1);
    assert_eq!(
        commands::ai::get_app_snapshot(&harness.state)
            .unwrap()
            .usage
            .totals
            .started_sends,
        2
    );
    harness.close(cx);
}
