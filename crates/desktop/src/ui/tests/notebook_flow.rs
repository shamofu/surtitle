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
