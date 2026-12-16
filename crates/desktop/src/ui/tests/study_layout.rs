// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use gpui_kit::test::TestEventExt;

pub(super) fn assert_unavailable_playback_settings(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("playback-settings", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "disabled sentence pause for unavailable media",
        |window| {
            window
                .try_find("sentence-pause")
                .is_some_and(|button| button.disabled() == Some(true))
        },
    );
    assert_eq!(
        cx.read(|app| app.windows().len()),
        1,
        "playback settings opens as an in-window popover"
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("close-playback-settings", app)
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "playback settings closed", |window| {
        window.try_find("sentence-pause").is_none()
    });
}

fn click_rail(harness: &Harness, label: &str, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let item = window
            .find_all_by_role(gpui_kit::Role::Button)
            .into_iter()
            .find(|item| item.label() == Some(label))
            .unwrap_or_else(|| panic!("missing activity rail item {label}"));
        assert!(item.visible());
        let point = item.bounds().center();
        window.pointer_down(point, gpui_kit::MouseButton::Left, app);
        window.pointer_up(point, gpui_kit::MouseButton::Left, app);
    })
    .unwrap();
}

pub(super) fn shows_text(window: &Window, id: &'static str, expected: &str) -> bool {
    let id = gpui_kit::ElementId::from(id);
    gpui_kit::base::test_support::texts(window)
        .iter()
        .any(|text| text.visible() && text.path().contains(&id) && text.text() == expected)
}

#[gpui_kit::test]
fn transcript_follow_button_fits_and_keeps_its_accessible_name(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.simulate_window_resize(harness.window, size(px(1024.), px(720.)));
    cx.update_window(harness.window, |_, window, app| {
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "transcript follow button", |window| {
        window.try_find("follow-subtitles").is_some()
    });
    for (width, height, passive, action) in [
        (1024., 720., "Following", "Follow"),
        (1600., 1000., "Following playback", "Follow playback"),
    ] {
        cx.simulate_window_resize(harness.window, size(px(width), px(height)));
        let check = |window: &Window, name, text| {
            let button = window.find("follow-subtitles");
            let panel = window.find("study-page-transcript").bounds();
            assert_eq!(button.label(), Some(name));
            assert!(button.bounds().right() <= panel.right());
            assert!(
                gpui_kit::base::test_support::texts(window)
                    .iter()
                    .any(|label| {
                        label.text() == text
                            && label.visible()
                            && label.bounds().left() >= button.bounds().left()
                            && label.bounds().right() <= button.bounds().right()
                    })
            );
            button.bounds()
        };
        let following = cx
            .update_window(harness.window, |_, window, app| {
                window.render_frame(app);
                let following = check(window, "Following playback", passive);
                window.click("subtitle-search", app);
                window.input("practice", app);
                following
            })
            .unwrap();
        cx.run_until_parked();
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            assert_eq!(check(window, "Follow playback", action), following);
            window.click("follow-subtitles", app);
        })
        .unwrap();
    }
    harness.close(cx);
}

#[gpui_kit::test]
fn narrow_study_gives_video_and_transcript_the_full_reading_width(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let mut db = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = db.media("ui-media").unwrap();
    media.title = format!(
        "Morning conversations / {} 最終章",
        "FieldRecordingWithoutSpaces".repeat(6)
    );
    db.put_media(&media).unwrap();
    let mut cues = db.list_segments("ui-media").unwrap();
    cues[0].text = format!(
        "Welcome to the morning lesson. {} 最後の行",
        "LongEnglishIdentifierWithoutSpaces".repeat(32)
    );
    db.set_segments("ui-media", &cues).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx))
    });
    harness.wait(cx, "long media title in the snapshot", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.media.iter().any(|item| item.title == media.title))
    });
    cx.simulate_window_resize(harness.window, size(px(840.), px(443.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "loaded long caption and narrow controls",
        |window| {
            window
                .try_find("save-phrase")
                .is_some_and(|button| button.disabled() != Some(true))
                && window.find("caption-accessible-text").value() == Some(cues[0].text.as_str())
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        let video = window.find("player-viewport").bounds();
        let save = window.find("save-phrase").bounds();
        assert!(
            video.size.width > window.viewport_size().width * 0.85,
            "video bounds {video:?}"
        );
        assert!(
            save.bottom() <= window.viewport_size().height,
            "save {save:?}, {:?}",
            [
                "study-chrome-heading",
                "study-narrow-watch",
                "player-viewport",
                "study-chrome-transport",
                "study-caption-reading",
                "subtitle-cue-navigation",
            ]
            .map(|id| (id, window.find(id).bounds()))
        );
        let transport = window.find("study-chrome-transport").bounds();
        let play = window.find("play-toggle").bounds();
        assert!(play.top() >= transport.top() && play.bottom() <= transport.bottom());
        let title = window.find("study-media-title");
        assert_eq!(title.value(), Some(media.title.as_str()));
        assert!(title.bounds().bottom() <= video.top());
        assert!(window.find("study-back").visible());
        let reading = window.find("study-caption-reading").bounds();
        let source = window.find("caption-selection").bounds();
        assert!(source.size.height > window.viewport_size().height);
        window.scroll(
            "study-caption-reading",
            ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
            app,
        );
        window.render_frame(app);
        let scrolled = window.find("caption-selection").bounds();
        assert!(scrolled.top() < source.top());
        assert!(scrolled.bottom() <= reading.bottom() + px(1.));
        assert_eq!(window.find("player-viewport").bounds(), video);
        assert_eq!(window.find("save-phrase").bounds(), save);
        for _ in 0..60 {
            window.press("tab", app);
            window.render_frame(app);
            if window.find("study-rail-transcript").focused() == Some(true) {
                break;
            }
        }
        assert_eq!(window.find("study-rail-transcript").focused(), Some(true));
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "keyboard focus scrolls the panel selector into view",
        |window| {
            let tab = window.find("study-rail-transcript");
            tab.focused() == Some(true)
                && tab.bounds().top() >= window.find("study-watch-scroll").bounds().top()
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("study-rail-transcript", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "full-width subtitle list", |window| {
        window
            .try_find("subtitle-search")
            .is_some_and(|control| control.visible())
            && window.try_find("player-viewport").is_none()
    });
    cx.update_window(harness.window, |_, window, app| {
        let panel = window.find("subtitle-panel").bounds();
        assert!(panel.size.width > window.viewport_size().width * 0.85);
        assert!(window.find("transcript-reading-list").bounds().size.height > px(120.));
        window.click("study-narrow-watch", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "return to video", |window| {
        window
            .try_find("player-viewport")
            .is_some_and(|video| video.visible())
            && window.try_find("subtitle-search").is_none()
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn study_three_sizes_keep_playback_and_cue_actions_steady(cx: &mut TestAppContext) {
    for (width, height, fullscreen) in [
        (840., 443., false),
        (1024., 720., false),
        (1600., 1000., false),
        (1600., 1000., true),
    ] {
        let harness = Harness::open(cx);
        let mut db = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
        let mut cues = db.list_segments("ui-media").unwrap();
        let second = SubtitleSegment {
            id: "ui-cue-long".into(),
            text: "日本語の長い字幕。 A long subtitle that wraps in the player. ".repeat(16),
            translation: Some("A long translated passage. 長い訳文。 ".repeat(16)),
            start_ms: 1000,
            end_ms: 2400,
            ..cues[0].clone()
        };
        cues.push(second.clone());
        db.set_segments("ui-media", &cues).unwrap();
        cx.simulate_window_resize(harness.window, size(px(width), px(height)));
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            window.click(("study", 0usize), app);
        })
        .unwrap();
        harness.wait_window(cx, harness.window, "initial caption", |window| {
            window
                .try_find("caption-accessible-text")
                .and_then(|caption| caption.value().map(str::to_owned))
                .as_deref()
                == Some(cues[0].text.as_str())
        });
        harness.drain_callbacks(cx);
        let layout = |window: &Window| {
            [
                "player-viewport",
                "study-chrome-transport",
                "subtitle-cue-navigation",
                "save-phrase",
                "study-caption-reading",
                "play-toggle",
                "explore-meaning",
                "caption-translation",
            ]
            .map(|id| window.find(id).bounds())
        };
        let initial = cx
            .update_window(harness.window, |_, window, app| {
                if fullscreen {
                    window.toggle_fullscreen();
                    window.render_frame(app);
                    assert!(window.is_fullscreen());
                }
                let initial = layout(window);
                let reading = window.find("study-caption-reading").bounds();
                assert!((px(8.)..=px(12.)).contains(&(initial[2].top() - reading.bottom())));
                assert!(initial[2].left() <= reading.left() + px(4.));
                if width == 840. {
                    assert_eq!(initial[0].size.height, px(128.));
                    assert!(
                        initial[3].bottom() <= px(height),
                        "compact actions: {initial:?}"
                    );
                    assert!(window.find("study-media-title").visible());
                    assert!(window.try_find("playback-shortcuts").is_none());
                    assert!(window.try_find("loop-selection").is_none());
                    window.click("playback-settings", app);
                    assert!(window.find("loop-selection").visible());
                    window.click("playback-shortcuts", app);
                    assert!(window.find("playback-shortcuts-reference").visible());
                    window.press("escape", app);
                    assert!(window.try_find("playback-shortcuts-reference").is_none());
                } else if !fullscreen {
                    let rail = window.find("study-activity-rail").bounds();
                    let transcript = window.find("subtitle-panel").bounds();
                    let (rail_width, panel_width) = if width == 1024. {
                        (68., 348.)
                    } else {
                        (92., 360.)
                    };
                    assert_eq!(rail.size.width, px(rail_width));
                    assert_eq!(transcript.size.width, px(panel_width));
                    assert!(initial[0].right() < transcript.left());
                }
                window.click("caption-translation", app);
                assert!(window.find("caption-translation-text").visible());
                assert_eq!(layout(window), initial);
                window.click("save-phrase", app);
                initial
            })
            .unwrap();
        harness.wait_window(cx, harness.window, "saved caption", |window| {
            window.find("save-phrase").label() == Some("Saved")
        });
        cx.update_window(harness.window, |_, window, app| {
            assert_eq!(layout(window), initial, "saved at {width}×{height}");
            assert!(window.try_find("undo-save-candidate").is_none());
            window.click("save-phrase", app);
        })
        .unwrap();
        let undo_visible = |window: &Window| {
            window
                .try_find("undo-save-candidate")
                .is_some_and(|node| node.visible())
        };
        harness.wait_window(cx, harness.window, "saved caption actions", undo_visible);
        assert_eq!(db.study_candidates().unwrap().len(), 1);
        cx.update_window(harness.window, |_, window, _| {
            assert_eq!(layout(window), initial, "repeated save at {width}×{height}");
            assert!(window.find("open-candidate-notebook").visible());
        })
        .unwrap();
        harness.update(cx, |root, _, cx| {
            root.study.as_ref().unwrap().update(cx, |study, cx| {
                study.mark_load_succeeded_for_test(cx);
            });
        });
        let playback = |revision, position_ms, cx: &mut TestAppContext| {
            harness.update(cx, |root, _, cx| {
                root.session.update(cx, |session, cx| {
                    session.receive(
                        DesktopEvent::PlayerState(crate::player::PlayerState {
                            revision,
                            ready: true,
                            paused: false,
                            media_id: Some("ui-media".into()),
                            position_ms,
                            duration_ms: 5000,
                            volume: 80.,
                            rate: 1.,
                            ..Default::default()
                        }),
                        cx,
                    );
                });
            })
        };
        playback(1000, 1100, cx);
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            assert_eq!(
                window.find("caption-accessible-text").value(),
                Some(second.text.as_str())
            );
            assert_eq!(
                window.find("caption-translation-text").value(),
                second.translation.as_deref()
            );
            assert!(window.find("caption-selection").bounds().size.height > px(44.));
            assert_eq!(
                layout(window),
                initial,
                "playback update at {width}×{height}"
            );
            assert_eq!(
                window.find("save-phrase").label(),
                Some("Save as candidate")
            );
            assert!(window.try_find("undo-save-candidate").is_none());
        })
        .unwrap();
        playback(1001, 0, cx);
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            assert_eq!(window.find("save-phrase").label(), Some("Saved"));
            assert!(
                window.try_find("undo-save-candidate").is_none(),
                "returning to a cue must not reopen its menu"
            );
            window.click("save-phrase", app);
        })
        .unwrap();
        harness.wait_window(cx, harness.window, "undo on returning to cue", undo_visible);
        cx.update_window(harness.window, |_, window, app| {
            window.click("undo-save-candidate", app);
        })
        .unwrap();
        harness.wait_window(cx, harness.window, "caption capture undone", |window| {
            window.find("save-phrase").label() == Some("Save as candidate")
                && window.try_find("undo-save-candidate").is_none()
        });
        assert!(db.study_candidates().unwrap().is_empty());
        let mut changed = cues.clone();
        changed[0].translation = Some("Changed after selection".into());
        db.set_segments("ui-media", &changed).unwrap();
        cx.update_window(harness.window, |_, window, app| {
            assert_eq!(layout(window), initial, "undo at {width}×{height}");
            window.click("save-phrase", app);
        })
        .unwrap();
        harness.wait_window(
            cx,
            harness.window,
            "save failed without moving playback",
            |window| {
                window
                    .find("save-phrase")
                    .label()
                    .is_some_and(|label| label.contains("subtitles have changed"))
            },
        );
        assert!(db.study_candidates().unwrap().is_empty());
        db.set_segments("ui-media", &cues).unwrap();
        cx.update_window(harness.window, |_, window, app| {
            assert_eq!(layout(window), initial, "failure at {width}×{height}");
            assert_ne!(window.find("save-phrase").disabled(), Some(true));
            window.click("save-phrase", app);
        })
        .unwrap();
        harness.wait_window(cx, harness.window, "retry succeeded", |window| {
            window.find("save-phrase").label() == Some("Saved")
        });
        cx.update_window(harness.window, |_, window, app| {
            assert_eq!(layout(window), initial, "retry at {width}×{height}");
            window.click("caption-translation", app);
            assert!(window.try_find("caption-translation-text").is_none());
            assert_eq!(layout(window), initial);
        })
        .unwrap();
        harness.close(cx);
    }
}

#[gpui_kit::test]
fn transcription_progress_keeps_history_actions_in_place(cx: &mut TestAppContext) {
    for (locale, width) in [("en", 1600.), ("ja", 1600.), ("en", 1100.), ("ja", 1100.)] {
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
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            window.click(("study", 0usize), app);
        })
        .unwrap();
        harness.wait_window(cx, harness.window, "study loaded", |window| {
            window
                .try_find("subtitle-search")
                .is_some_and(|input| input.visible())
        });
        click_rail(
            &harness,
            if locale == "ja" {
                "文字起こし"
            } else {
                "Transcription"
            },
            cx,
        );
        harness.wait_window(cx, harness.window, "transcription panel", |window| {
            window
                .try_find("ai-transcription")
                .is_some_and(|button| button.visible())
        });
        let render_jobs = |snapshot, window: &mut Window, app: &mut App| {
            let session = harness.view.read(app).session.clone();
            session.update(app, |session, cx| {
                session.snapshot = Some(snapshot);
                cx.notify();
            });
            window.render_frame(app);
        };
        let mut baseline = None;
        let mut completed_snapshot = None;
        for (status, succeeded, in_flight, message) in [
            ("running", 9, 1, None),
            (
                "paused",
                99,
                0,
                Some(
                    "処理を一時停止しました。受信済みの字幕は利用できます。残りを送信する前に内容を確認してください。 Processing is paused. Received subtitles remain available. Review the remaining scope before sending.",
                ),
            ),
            ("completed", 100, 0, None),
        ] {
            // Project realistic service snapshots into the actual view without
            // creating a billable AI job or introducing production test hooks.
            let mut snapshot = commands::ai::get_app_snapshot(&harness.state).unwrap();
            snapshot.jobs = ["progress-first", "progress-second"]
                .into_iter()
                .map(|id| crate::application::ai::JobSummary {
                    usage: Default::default(),
                    id: id.into(),
                    media_id: Some("ui-media".into()),
                    kind: "transcribe".into(),
                    status: status.into(),
                    progress: f64::from(succeeded) / 100.,
                    request_counts: surtitle_ai::RequestCounts {
                        total: 100,
                        succeeded,
                        pending: 100 - succeeded - in_flight,
                        in_flight,
                        ..Default::default()
                    },
                    execution_outcome: None,
                    message: message.map(str::to_owned),
                    created_at: "2026-11-07 10:00".into(),
                    pending_results: 0,
                    transcript_review: false,
                    has_transcript_result: false,
                    needs_attention: status == "paused",
                    result_state: crate::application::ai::JobResultState::None,
                    issue: None,
                    automatic_transcript: false,
                    transcription_ranges: Vec::new(),
                    retry: None,
                    pacing: None,
                })
                .collect();
            let snapshot = std::sync::Arc::new(snapshot);
            if status == "completed" {
                completed_snapshot = Some(snapshot.clone());
            }
            let positions = cx
                .update_window(harness.window, |_, window, app| {
                    render_jobs(snapshot, window, app);
                    assert!(window.find("transcript-job-meter-progress-first").visible());
                    [
                        "transcript-job-progress-first",
                        "transcript-job-progress-second",
                    ]
                    .map(|id| window.find(id).bounds())
                })
                .unwrap();
            if let Some(expected) = baseline {
                assert_eq!(
                    positions, expected,
                    "{locale} at {width}px: {status} moved history actions"
                );
            } else {
                baseline = Some(positions);
            }
        }
        click_rail(
            &harness,
            if locale == "ja" {
                "処理・管理"
            } else {
                "Activity & tools"
            },
            cx,
        );
        harness.wait_window(cx, harness.window, "tools panel", |window| {
            window
                .try_find("study-page-tools")
                .is_some_and(|panel| panel.visible())
        });
        cx.update_window(harness.window, |_, window, app| {
            // A service refresh may replace the synthetic jobs during navigation.
            // Apply them to the mounted page and inspect that same rendered frame.
            render_jobs(completed_snapshot.unwrap(), window, app);
            let history = window.find("study-job-progress-first");
            assert!(history.visible());
            for id in ["manage-media", "study-export", "draft-study"] {
                let button = window.find(id);
                assert!(button.visible() && button.bounds().bottom() <= history.bounds().top());
            }
        })
        .unwrap();
        harness.close(cx);
    }
}

#[gpui_kit::test]
fn companion_tabs_present_real_content_and_keep_the_transcript_query(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "transcript search", |window| {
        window
            .try_find("subtitle-search")
            .is_some_and(|input| input.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("subtitle-search", app);
        window.input("safe", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "retained transcript query", |window| {
        window.find("subtitle-search").value() == Some("safe")
    });
    click_rail(&harness, "Transcription", cx);
    harness.wait_window(
        cx,
        harness.window,
        "inline transcription content",
        |window| {
            window
                .try_find("ai-transcription")
                .is_some_and(|button| button.visible())
        },
    );
    assert_eq!(
        cx.read(|app| app.windows().len()),
        1,
        "selecting a rail destination must not launch a dialog"
    );
    click_rail(&harness, "Scenes to study", cx);
    harness.wait_window(
        cx,
        harness.window,
        "inline vocabulary suggestions",
        |window| {
            window
                .try_find("ai-vocabulary")
                .is_some_and(|button| button.visible())
        },
    );
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    click_rail(&harness, "Transcript", cx);
    harness.wait_window(
        cx,
        harness.window,
        "original transcript query restored",
        |window| {
            window
                .try_find("subtitle-search")
                .is_some_and(|input| input.visible() && input.value() == Some("safe"))
        },
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn study_suggestion_saves_to_notebook_without_leaving_the_list(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let cues = commands::subtitles::list_segments(&harness.state, "ui-media".into()).unwrap();
    let cue = &cues[0];
    let snapshot = commands::ai::get_app_snapshot(&harness.state).unwrap();
    let media = snapshot
        .media
        .iter()
        .find(|m| m.id == cue.media_id)
        .unwrap();
    let ledger =
        surtitle_ai::AiStore::open(harness.root.path().join("data-v1/vertex-usage.sqlite"))
            .unwrap();
    let plan = surtitle_ai::PreparedJob::new(
        "Test study".into(),
        "offline".into(),
        "fixture".into(),
        surtitle_ai::PreparationBinding {
            media_id: cue.media_id.clone(),
            transcript_revision: "fixture".into(),
            source_sha256: crate::application::ai::scenes::media_signature(media).unwrap(),
            settings_sha256: surtitle_ai::sha256_bytes(b"settings"),
        },
        vec![surtitle_ai::RequestTask::SceneStudy {
            learning_language: media.learning_language.clone(),
            explanation_language: media.explanation_language.clone(),
            proficiency: snapshot.settings.proficiency.clone(),
            focus: None,
            scenes: vec![surtitle_ai::StudyScene {
                before: vec![],
                after: vec![],
                cues: vec![surtitle_ai::SourceCue {
                    id: cue.id.clone(),
                    start_ms: cue.start_ms,
                    end_ms: cue.end_ms,
                    text: cue.text.clone(),
                }],
            }],
        }],
        crate::application::models::fixture_execution(),
    )
    .unwrap();
    let quote = ledger.prepare(plan).unwrap();
    ledger.approve(&quote.id, &quote.digest).unwrap();
    let request = ledger.reserve_next(&quote.id).unwrap().unwrap();
    ledger.validate_dispatch(&request).unwrap();
    ledger
        .settle(
            &request.attempt_id,
            &serde_json::json!({"promptTokenCount":2,"candidatesTokenCount":1}),
            Some(&surtitle_ai::ParsedOutput::SceneStudy {
                notes: vec![surtitle_ai::SceneNote {
                    term: "suggested term".into(),
                    quote: "Make yourself".into(),
                    meaning: "its definition".into(),
                    tip: "learner note".into(),
                    translation: "A study translation".into(),
                }],
            }),
            None,
        )
        .unwrap();
    let save = format!("save-suggestion-{}-0-0", quote.id);
    cx.update_window(harness.window, |_, window, app| {
        window.click(("study", 0usize), app)
    })
    .unwrap();
    click_rail(&harness, "Scenes to study", cx);
    harness.wait_window(cx, harness.window, "saved scene is available", |window| {
        window
            .try_find(save.clone())
            .is_some_and(|button| button.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(save.clone(), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "suggestion saved in place", |window| {
        window.find(save.clone()).label() == Some("Saved")
            && window.find("study-page-suggestions").visible()
    });
    let db = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let drafts = db.study_candidates().unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].draft.fields["term"], "suggested term");
    assert_eq!(drafts[0].draft.fields["translation"], "A study translation");
    assert_eq!(drafts[0].draft.fields["meaning"], "its definition");
    assert_eq!(drafts[0].draft.source_cues[0].id, cue.id);
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    cx.update_window(harness.window, |_, window, app| {
        window.click(save.clone(), app)
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "saved suggestion actions", |window| {
        window
            .try_find("undo-save-candidate")
            .is_some_and(|undo| undo.visible())
            && window.find("open-candidate-notebook").visible()
    });
    cx.update_window(harness.window, |_, window, _| {
        assert!(shows_text(window, "saved-candidate-term", "suggested term"));
    })
    .unwrap();
    assert_eq!(db.study_candidates().unwrap().len(), 1);
    harness.close(cx);
}

#[gpui_kit::test]
fn meaning_keeps_its_selected_source_and_refuses_a_changed_source(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let first = commands::subtitles::list_segments(&harness.state, "ui-media".into())
        .unwrap()
        .remove(0);
    let second = SubtitleSegment {
        id: "meaning-second".into(),
        start_ms: 1000,
        end_ms: 1900,
        text: "A different passage selected from the transcript.".into(),
        translation: Some("選択した別の文脈。".into()),
        ..first.clone()
    };
    let mut store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = store.media("ui-media").unwrap();
    media.duration_ms = 2000;
    store.put_media(&media).unwrap();
    store
        .set_segments("ui-media", &[first.clone(), second.clone()])
        .unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "second source row", |window| {
        window
            .try_find("cue-scroll-meaning-second")
            .is_some_and(|row| row.visible())
    });
    // Source text opens Meaning; timestamp playback is a separate control.
    cx.update_window(harness.window, |_, window, app| {
        window.click("cue-scroll-meaning-second", app)
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "meaning companion source actions",
        |window| {
            window
                .try_find("save-meaning-phrase")
                .is_some_and(|button| button.visible())
        },
    );
    assert_eq!(
        cx.read(|app| app.windows().len()),
        1,
        "Meaning belongs in the companion"
    );
    // An applied translation is fresh presentation of the same captured source,
    // not a reason to keep displaying the inspector's earlier cached translation.
    let translated = SubtitleSegment {
        translation: Some("A freshly applied translation for the selected passage.".into()),
        ..second.clone()
    };
    store
        .set_segments("ui-media", &[first.clone(), translated])
        .unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Subtitles, Some("ui-media".into()));
    harness.wait_window(
        cx,
        harness.window,
        "fresh translation in retained meaning",
        |window| {
            window
                .try_find("meaning-translation")
                .is_some_and(|paragraph| {
                    paragraph.label()
                        == Some("A freshly applied translation for the selected passage.")
                })
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("save-meaning-phrase", app)
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "candidate saved from Meaning",
        |window| window.find("save-meaning-phrase").label() == Some("Saved"),
    );
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    let captured = store.study_candidates().unwrap().pop().unwrap().draft;
    assert_eq!(captured.fields["example"], second.text);
    assert_eq!(captured.source_cues.len(), 1);
    assert_eq!(captured.source_cues[0].id, second.id);
    assert_eq!(
        captured.source_cues[0].translation.as_deref(),
        Some("A freshly applied translation for the selected passage.")
    );
    let changed = SubtitleSegment {
        text: "Replacement source must not silently rebind the inspector.".into(),
        ..second
    };
    store.set_segments("ui-media", &[first, changed]).unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Subtitles, Some("ui-media".into()));
    harness.wait_window(
        cx,
        harness.window,
        "stale captured source blocks final actions",
        |window| {
            window.find("save-meaning-phrase").disabled() == Some(true)
                && window.find("meaning-play-range").disabled() == Some(true)
                && window.find("ai-explanation").disabled() == Some(true)
        },
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn study_caption_status_distinguishes_empty_untimed_and_pre_cue_silence(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let template = commands::subtitles::list_segments(&harness.state, "ui-media".into())
        .unwrap()
        .remove(0);

    // 1. Empty segments -> "Add subtitles to display them here." + guided empty state.
    Store::open(harness.root.path().join("data-v1/learning.sqlite"))
        .unwrap()
        .set_segments("ui-media", &[])
        .unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "empty transcript guide", |window| {
        window
            .try_find("transcript-empty-state")
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, _| {
        assert_eq!(
            window.find("caption-accessible-text").value(),
            Some("Add subtitles to display them here.")
        );
        assert!(window.find("empty-import-subtitles").visible());
        assert!(window.find("empty-manage-media").visible());
        assert!(window.find("empty-ai-transcription").visible());
    })
    .unwrap();

    // 2. All source_block untimed transcript -> untimed caption status copy.
    let untimed = SubtitleSegment {
        id: "block-1".into(),
        reading: None,
        timing_precision: "source_block".into(),
        ..template.clone()
    };
    Store::open(harness.root.path().join("data-v1/learning.sqlite"))
        .unwrap()
        .set_segments("ui-media", &[untimed])
        .unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Subtitles, Some("ui-media".into()));
    harness.wait_window(cx, harness.window, "untimed caption status", |window| {
        window.find("caption-accessible-text").value()
            == Some("No timed captions. Read the full text in Transcript.")
    });

    // 3. Timed cue starting later (5000ms) -> pre-first-cue silence is empty, not "Add subtitles".
    let delayed_cue = SubtitleSegment {
        id: "delayed-1".into(),
        start_ms: 5000,
        end_ms: 6000,
        reading: None,
        timing_precision: "cue".into(),
        ..template
    };
    Store::open(harness.root.path().join("data-v1/learning.sqlite"))
        .unwrap()
        .set_segments("ui-media", &[delayed_cue])
        .unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Subtitles, Some("ui-media".into()));
    harness.wait_window(cx, harness.window, "pre-first-cue silence", |window| {
        window.find("caption-accessible-text").value() == Some("")
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn study_filter_empty_state_resets_and_shift_click_selects_visible_range_only(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let template = commands::subtitles::list_segments(&harness.state, "ui-media".into())
        .unwrap()
        .remove(0);
    let cues = [
        ("c1", "Alpha one", 0),
        ("c2", "Beta hidden", 1000),
        ("c3", "Alpha two", 2000),
    ]
    .into_iter()
    .map(|(id, text, start_ms)| SubtitleSegment {
        id: id.into(),
        text: text.into(),
        start_ms,
        end_ms: start_ms + 900,
        ..template.clone()
    })
    .collect::<Vec<_>>();
    Store::open(harness.root.path().join("data-v1/learning.sqlite"))
        .unwrap()
        .set_segments("ui-media", &cues)
        .unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "seeded transcript rows", |window| {
        window.try_find("cue-select-c3").is_some()
    });

    // Empty filter state + reset button.
    cx.update_window(harness.window, |_, window, app| {
        window.click("subtitle-search", app);
        window.input("nomatchxyz", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "filter empty state", |window| {
        window
            .try_find("transcript-filter-empty")
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("empty-reset-filters", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "restored after filter reset",
        |window| {
            window
                .try_find("cue-select-c2")
                .is_some_and(|node| node.visible())
        },
    );

    // Filter to "Alpha" (c1, c3 visible; c2 hidden), then Shift+Click c1..c3.
    cx.update_window(harness.window, |_, window, app| {
        window.click("subtitle-search", app);
        window.input("Alpha", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "filtered alpha rows", |window| {
        window.try_find("cue-select-c1").is_some() && window.try_find("cue-select-c2").is_none()
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("cue-select-c1", app);
        window.click_with_modifiers("cue-select-c3", gpui_kit::Modifiers::shift(), app);
        assert!(window.find("transcript-selection-bar").visible());
        window.click("reset-subtitle-filters", app);
        window.render_frame(app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "all rows visible after reset",
        |window| window.try_find("cue-select-c2").is_some(),
    );
    cx.update_window(harness.window, |_, window, app| {
        assert_eq!(window.find("cue-select-c1").label(), Some("Deselect"));
        assert_eq!(
            window.find("cue-select-c2").label(),
            Some("Select"),
            "Shift+Click on filtered rows must not select hidden row c2"
        );
        assert_eq!(window.find("cue-select-c3").label(), Some("Deselect"));
        window.click("clear-cue-selection", app);
        window.render_frame(app);
        assert!(window.try_find("transcript-selection-bar").is_none());
        assert_eq!(window.find("cue-select-c1").label(), Some("Select"));
        window.click("cue-select-c1", app);
        window.click_with_modifiers("cue-select-c3", gpui_kit::Modifiers::shift(), app);
        window.click("subtitle-search", app);
        window.input("Beta", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "hidden selected cues counted",
        |window| shows_text(window, "cue-selection-count", "3 selected (2 hidden)"),
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("reset-subtitle-filters", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "all selected cues visible", |window| {
        shows_text(window, "cue-selection-count", "3 selected")
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("close-study-companion", app);
        assert!(window.try_find("study-page-transcript").is_none());
        window.click("study-rail-transcript", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "reopened transcript", |window| {
        window
            .try_find("cue-select-c3")
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        assert!(window.try_find("transcript-selection-bar").is_none());
        window.click_with_modifiers("cue-select-c3", gpui_kit::Modifiers::shift(), app);
        assert_eq!(window.find("cue-select-c1").label(), Some("Select"));
        assert_eq!(window.find("cue-select-c2").label(), Some("Select"));
        assert_eq!(window.find("cue-select-c3").label(), Some("Deselect"));
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn audio_study_keeps_its_title_and_copies_the_selected_translation(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = store.media("ui-media").unwrap();
    media.kind = "audio".into();
    media.title = "A listening lesson".into();
    store.put_media(&media).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    harness.wait(cx, "audio metadata loaded", |root, cx| {
        root.session
            .read(cx)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.media.iter().any(|item| item.title == media.title))
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "audio transcript opened", |window| {
        window
            .try_find("cue-row-ui-cue")
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        assert_eq!(
            window.find("player-placeholder-title").value(),
            Some(media.title.as_str())
        );
        window.click("caption-translation", app);
        window.render_frame(app);
        let bounds = window.find("cue-translation-ui-cue").bounds();
        let start = point(bounds.left() + px(1.), bounds.center().y);
        let end = point(bounds.left() + px(140.), bounds.center().y);
        window.drag(start, end, app);
        window.render_frame(app);
        let selected = gpui_kit::base::TextSelection::selected_text(window, app);
        assert!(
            selected.contains("くつろいで"),
            "the drag should select translated text, got {selected:?}"
        );
        window.press("ctrl-c", app);
        assert_eq!(
            app.read_from_clipboard().and_then(|item| item.text()),
            Some(selected)
        );
        assert!(window.find("study-page-transcript").visible());
        assert_eq!(window.find("cue-select-ui-cue").label(), Some("Deselect"));
        assert!(window.find("cue-active-marker-ui-cue").visible());
    })
    .unwrap();
    let mut tick = harness.update(cx, |root, _, cx| {
        root.study
            .as_ref()
            .expect("open study page")
            .update(cx, |study, cx| study.mark_load_succeeded_for_test(cx));
        root.session.read(cx).player.clone()
    });
    tick.media_id = Some(media.id.clone());
    tick.ready = true;
    tick.paused = false;
    tick.position_ms = 200;
    tick.revision += 1;
    harness.host.emit(DesktopEvent::PlayerState(tick));
    harness.wait_window(
        cx,
        harness.window,
        "selected cue during playback",
        |window| {
            window.find("play-toggle").label() == Some("Pause")
                && window.find("cue-select-ui-cue").label() == Some("Deselect")
                && window.find("cue-active-marker-ui-cue").visible()
        },
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn transcript_virtualizes_a_thousand_cues_and_retains_the_scroll_anchor(cx: &mut TestAppContext) {
    const CUE_COUNT: usize = 1_000;
    const ANCHOR: usize = 500;
    const OFFSET: f32 = 12.;

    let harness = Harness::open(cx);
    let template = commands::subtitles::list_segments(&harness.state, "ui-media".into())
        .unwrap()
        .remove(0);
    let cues: Vec<_> = (0..CUE_COUNT)
        .map(|index| {
            let group = if index % 2 == 0 { "Even" } else { "Odd" };
            let line = " More text for a cue that wraps in the transcript.".repeat(index % 3);
            SubtitleSegment {
                id: format!("cue-{index}"),
                start_ms: index as u64 * 1000,
                end_ms: index as u64 * 1000 + 900,
                text: format!("{group} cue {index}.{line}"),
                translation: Some("A translation that increases the row height.".into()),
                ..template.clone()
            }
        })
        .collect();
    Store::open(harness.root.path().join("data-v1/learning.sqlite"))
        .unwrap()
        .set_segments("ui-media", &cues)
        .unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "large transcript opened", |window| {
        window
            .try_find("cue-row-cue-0")
            .is_some_and(|node| node.visible())
    });

    let assert_bounded = |cx: &mut TestAppContext, count| {
        harness.update(cx, |root, _, cx| {
            let (list, rendered) = root
                .study
                .as_ref()
                .unwrap()
                .read(cx)
                .transcript_list_for_test();
            assert_eq!(list.item_count(), count);
            assert!(
                (1..100).contains(&rendered),
                "a frame called the row renderer {rendered} times for {count} cues"
            );
            list.logical_scroll_top()
        })
    };
    assert_eq!(assert_bounded(cx, CUE_COUNT).item_ix, 0);

    cx.update_window(harness.window, |_, window, app| {
        super::keyboard::tab_to(window, app, "cue-select-cue-0");
        for (key, index) in [("end", 999), ("up", 998), ("down", 999), ("home", 0)] {
            window.press(key, app);
            window.render_frame(app);
            let focused = window.find(format!("cue-select-cue-{index}"));
            assert!(focused.visible(), "{key} shows cue {index}");
            assert_eq!(focused.focused(), Some(true), "{key} focuses cue {index}");
            assert_eq!(
                window.find(format!("cue-row-cue-{index}")).label(),
                Some(cues[index].text.as_str())
            );
        }
        window.press("space", app);
        assert_eq!(window.find("cue-select-cue-0").label(), Some("Deselect"));
        window.press("space", app);
        assert_eq!(window.find("cue-select-cue-0").label(), Some("Select"));
    })
    .unwrap();

    harness.update(cx, |root, _, cx| {
        root.study.as_ref().unwrap().update(cx, |study, cx| {
            let (list, _) = study.transcript_list_for_test();
            list.scroll_to(gpui_kit::ListOffset {
                item_ix: ANCHOR,
                offset_in_item: px(OFFSET),
            });
            cx.notify();
        });
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.find("cue-row-cue-500").visible());
        assert_eq!(window.find("cue-row-cue-0").focused(), Some(true));
        assert!(window.try_find("cue-row-cue-999").is_none());
    })
    .unwrap();
    assert_eq!(assert_bounded(cx, CUE_COUNT).item_ix, ANCHOR);

    cx.update_window(harness.window, |_, window, app| {
        window.click("subtitle-search", app);
        window.input("Even", app);
        window.render_frame(app);
        assert!(window.find("cue-row-cue-500").visible());
    })
    .unwrap();
    let retained = assert_bounded(cx, CUE_COUNT / 2);
    assert_eq!(retained.item_ix, ANCHOR / 2);
    assert_eq!(retained.offset_in_item, px(OFFSET));

    cx.update_window(harness.window, |_, window, app| {
        window.click("caption-translation", app);
        window.render_frame(app);
        assert!(window.find("cue-translation-cue-500").visible());
        assert!(window.find("cue-row-cue-500").visible());
    })
    .unwrap();
    assert_eq!(assert_bounded(cx, CUE_COUNT / 2).item_ix, ANCHOR / 2);

    cx.update_window(harness.window, |_, window, app| {
        window.click("clear-subtitle-search", app);
        assert_eq!(window.find("subtitle-search").value(), Some(""));
    })
    .unwrap();
    assert_eq!(assert_bounded(cx, CUE_COUNT).item_ix, ANCHOR);
    cx.update_window(harness.window, |_, window, app| {
        window.input("Odd", app);
        window.render_frame(app);
        assert_eq!(window.find("subtitle-search").value(), Some("Odd"));
        assert!(
            window
                .try_find("cue-row-cue-501")
                .is_some_and(|node| node.visible())
        );
    })
    .unwrap();
    let successor = assert_bounded(cx, CUE_COUNT / 2);
    assert_eq!(successor.item_ix, ANCHOR / 2);
    assert_eq!(successor.offset_in_item, px(0.));
    harness.close(cx);
}

#[gpui_kit::test]
fn study_compact_viewport_continuity_and_error_recovery(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let template = commands::subtitles::list_segments(&harness.state, "ui-media".into())
        .unwrap()
        .remove(0);
    let cues = (0..25)
        .map(|index| SubtitleSegment {
            id: format!("cue-{index}"),
            start_ms: index as u64 * 1000,
            end_ms: index as u64 * 1000 + 900,
            text: format!("Line {index}"),
            translation: Some(format!("訳 {index}")),
            ..template.clone()
        })
        .collect::<Vec<_>>();
    Store::open(harness.root.path().join("data-v1/learning.sqlite"))
        .unwrap()
        .set_segments("ui-media", &cues)
        .unwrap();
    cx.simulate_window_resize(harness.window, size(px(1024.), px(720.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "compact study loaded", |window| {
        window
            .try_find("cue-scroll-cue-0")
            .is_some_and(|node| node.visible())
    });
    harness.drain_callbacks(cx);

    // Compact 1024x720 layout: captions stay outside player-viewport and uncrushed with translation.
    cx.update_window(harness.window, |_, window, app| {
        window.click("caption-translation", app);
        window.render_frame(app);
        let video = window.find("player-viewport").bounds();
        let caption = window.find("caption-selection").bounds();
        let translation = window.find("caption-translation-text").bounds();
        assert!(
            caption.top() >= video.bottom(),
            "captions must stay outside player-viewport"
        );
        assert!(
            caption.size.height >= px(40.),
            "caption text must not be crushed: {caption:?}"
        );
        assert!(
            translation.size.height >= px(36.),
            "translation text must not be crushed: {translation:?}"
        );

        // Mouse click on caption-translation must keep page shortcuts working (e.g. 't').
        window.press("t", app);
        window.render_frame(app);
        assert!(window.try_find("caption-translation-text").is_none());

        // Right-edge activity rail unifies all 4 destinations without header button duplication.
        window.click("study-rail-tools", app);
        window.render_frame(app);
        assert_eq!(window.find("study-rail-tools").checked(), Some(true));
        assert_eq!(window.find("study-rail-transcript").checked(), Some(false));
        assert!(window.find("study-companion-header").visible());
        assert!(window.find("study-page-tools").visible());

        window.click("study-rail-transcription", app);
        window.render_frame(app);
        assert_eq!(
            window.find("study-rail-transcription").checked(),
            Some(true)
        );
        assert_eq!(window.find("study-rail-tools").checked(), Some(false));
        assert!(window.find("study-page-transcription").visible());

        window.click("study-rail-suggestions", app);
        window.render_frame(app);
        assert_eq!(window.find("study-rail-suggestions").checked(), Some(true));
        assert!(window.find("study-page-suggestions").visible());

        window.click("study-rail-transcript", app);
        window.render_frame(app);
        assert_eq!(window.find("study-rail-transcript").checked(), Some(true));
        assert!(window.find("study-page-transcript").visible());

        // Drilling into Meaning keeps Transcript active on the rail and puts Back in the fixed header.
        window.click("explore-meaning", app);
        window.render_frame(app);
        assert_eq!(window.find("study-rail-transcript").checked(), Some(true));
        assert!(window.find("meaning-back-transcript").visible());
        assert!(window.find("study-page-meaning").visible());
        window.click("meaning-back-transcript", app);
        window.render_frame(app);
        assert!(window.find("study-page-transcript").visible());
        assert!(window.try_find("meaning-back-transcript").is_none());

        // Clicking the active rail item collapses the panel; clicking again reopens it.
        window.click("study-rail-transcript", app);
        window.render_frame(app);
        assert_eq!(window.find("study-rail-transcript").checked(), Some(false));
        assert!(window.try_find("study-page-transcript").is_none());
        window.click("study-rail-transcript", app);
        window.render_frame(app);
        assert_eq!(window.find("study-rail-transcript").checked(), Some(true));
        assert!(window.find("study-page-transcript").visible());

        // Load error recovery button is shown, and error banner dismisses cleanly.
        assert!(window.find("reselect-media-file").visible());
    })
    .unwrap();

    harness.update(cx, |root, _, cx| {
        let study = root.study.as_ref().unwrap();
        study.update(cx, |study, cx| {
            study.error = Some("Test error banner".into());
            cx.notify();
        });
    });
    harness.wait_window(cx, harness.window, "study error banner", |window| {
        window.try_find("dismiss-study-error").is_some()
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("dismiss-study-error", app);
        window.render_frame(app);
        assert!(window.try_find("dismiss-study-error").is_none());
    })
    .unwrap();

    // Study continuity: save memo across navigation and jump via open_study_at.
    cx.update_window(harness.window, |_, window, app| {
        window.click("subtitle-search", app);
        window.input("Line 20", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "filtered memo query", |window| {
        window.find("subtitle-search").value() == Some("Line 20")
    });
    harness.route(cx, "cards");
    harness.route(cx, "library");
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "memo restored", |window| {
        window
            .try_find("subtitle-search")
            .is_some_and(|node| node.value() == Some("Line 20"))
    });

    // open_study_at clears filter if needed, scrolls to cue-22, and clears pending_study_target.
    harness.route(cx, "cards");
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| {
            session.open_study_at(
                super::super::session::StudyTarget {
                    media_id: "ui-media".into(),
                    cue_id: Some("cue-22".into()),
                    position_ms: None,
                },
                cx,
            );
        });
    });
    harness.wait_window(
        cx,
        harness.window,
        "target cue visible in transcript",
        |window| {
            window
                .try_find("cue-row-cue-22")
                .is_some_and(|node| node.visible())
        },
    );
    harness.update(cx, |root, _, cx| {
        assert!(root.session.read(cx).pending_study_target.is_none());
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn widened_study_companion_keeps_action_buttons_proportional(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.simulate_window_resize(harness.window, size(px(1600.), px(1000.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "study companion ready", |window| {
        window
            .try_find("cue-scroll-ui-cue")
            .is_some_and(|node| node.visible())
    });
    harness.update(cx, |root, _, cx| {
        root.study.as_ref().unwrap().update(cx, |study, cx| {
            study.companion_custom_width = Some(560.);
            cx.notify();
        });
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let panel_w = window.find("subtitle-panel").bounds().size.width;
        assert!(
            panel_w >= px(540.),
            "companion panel should be widened: {panel_w:?}"
        );

        window.click("study-rail-tools", app);
        window.render_frame(app);
        for id in ["manage-media", "study-export", "draft-study"] {
            let w = window.find(id).bounds().size.width;
            assert!(
                w < px(320.),
                "{id} must not stretch across a {panel_w:?} companion panel: {w:?}"
            );
        }

        window.click("study-rail-transcription", app);
        window.render_frame(app);
        let tx_w = window.find("ai-transcription").bounds().size.width;
        assert!(
            tx_w < px(340.),
            "ai-transcription must not stretch across a {panel_w:?} companion panel: {tx_w:?}"
        );

        window.click("study-rail-transcript", app);
        window.render_frame(app);
        window.click("explore-meaning", app);
        window.render_frame(app);
        for id in ["toggle-meaning", "save-meaning-phrase", "meaning-resume"] {
            let w = window.find(id).bounds().size.width;
            assert!(
                w < px(380.),
                "{id} must not stretch across a {panel_w:?} companion panel: {w:?}"
            );
        }
    })
    .unwrap();
    harness.close(cx);
}
