// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

#[gpui_kit::test]
fn fresh_library_keyboard_can_open_media_without_a_pointer(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(window.find("library-watch-file").focused(), Some(true));
        for _ in 0..24 {
            window.press("tab", app);
            if window.find(("study", 0usize)).focused() == Some(true) {
                break;
            }
        }
        assert_eq!(window.find(("study", 0usize)).focused(), Some(true));
        window.press("enter", app);
    })
    .unwrap();
    harness.wait(cx, "keyboard opened media", |root, _| {
        root.route == Route::Study("ui-media".into())
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn library_drop_opens_one_media_but_leaves_a_batch_in_import(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let files: Vec<_> = ["one", "two", "three"]
        .into_iter()
        .map(|stem| {
            let file = harness.root.path().join(format!("{stem}.mp4"));
            std::fs::write(&file, b"import fixture; never decoded").unwrap();
            file.to_string_lossy().into_owned()
        })
        .collect();
    harness.update(cx, |root, _, cx| {
        root.library.update(cx, |library, cx| {
            library.watch_files(Some(vec![files[0].clone()]), cx);
        })
    });
    harness.wait(cx,"single-file import opened Study", |root, app| {
        matches!(&root.route, Route::Study(id) if root.session.read(app).snapshot.as_ref().is_some_and(|snapshot|
            snapshot.media.iter().any(|media| &media.id==id && media.title=="one")))
    });
    harness.route(cx, "library");
    harness.update(cx, |root, _, cx| {
        root.library.update(cx, |library, cx| {
            library.watch_files(Some(files[1..].to_vec()), cx)
        })
    });
    harness.wait(cx, "batch completed in import", |root, app| {
        root.route == Route::Library
            && root
                .session
                .read(app)
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.media.len() == 4)
            && app.windows().len() == 2
    });
    harness.close(cx);
}

fn open_study(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, app| {
        window.click(("study", 0usize), app)
    })
    .unwrap();
    harness.drain_callbacks(cx);
}

#[cfg(all(not(windows), feature = "e2e-test"))]
#[gpui_kit::test]
fn newly_registered_media_reports_its_duration_while_paused(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness
        .state
        .initialize_player(harness.root.path(), 0, || {})
        .unwrap();
    let file = harness.root.path().join("new recording.wav");
    std::fs::write(
        &file,
        crate::application::transcript::fixtures::fixture_wav(1),
    )
    .unwrap();
    harness.update(cx, |root, _, cx| {
        root.library.update(cx, |library, cx| {
            library.watch_files(Some(vec![file.to_string_lossy().into_owned()]), cx);
        })
    });
    harness.wait(cx, "registered recording loaded", |root, _| {
        matches!(&root.route, Route::Study(id) if harness.state.player_state().is_ok_and(|player|
            player.ready && player.media_id.as_ref() == Some(id)))
    });
    let player = harness.state.playback_tick(true).unwrap();
    let id = player.media_id.clone().unwrap();
    let duration = player.duration_ms;
    harness.host.emit(DesktopEvent::PlayerState(player));
    harness.wait(
        cx,
        "duration published to the open study page",
        |root, app| {
            duration > 0
                && root.session.read(app).snapshot.as_ref().is_some_and(|s| {
                    s.media
                        .iter()
                        .any(|m| m.id == id && m.duration_ms == duration)
                })
        },
    );
    harness.drain_callbacks(cx);
    let player = harness.state.player_state().unwrap();
    assert!(player.paused);
    assert_eq!(player.position_ms, 0);
    let before = commands::synchronization::get_change_checkpoint(&harness.state).unwrap();
    harness.state.playback_tick(true).unwrap();
    assert_eq!(
        commands::synchronization::get_change_checkpoint(&harness.state).unwrap(),
        before
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("play-toggle", app)
    })
    .unwrap();
    harness.wait(cx, "explicit play starts playback", |_, _| {
        harness
            .state
            .player_state()
            .is_ok_and(|player| !player.paused)
    });
    harness.close(cx);
}

fn wait_for_library_playback(
    harness: &Harness,
    cx: &mut TestAppContext,
    duration_ms: u64,
    position_ms: u64,
) {
    harness.wait(cx, "persisted playback in Library snapshot", |root, app| {
        root.route == Route::Library
            && root
                .session
                .read(app)
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| {
                    snapshot.media.iter().any(|media| {
                        media.id == "ui-media"
                            && media.duration_ms == duration_ms
                            && media.last_position_ms == position_ms
                    })
                })
    });
    harness.wait_window(cx, harness.window, "visible resume action", |window| {
        window
            .try_find("resume-ui-media")
            .is_some_and(|button| button.visible())
    });
}

#[gpui_kit::test]
fn library_navigation_refreshes_persisted_playback_without_using_unrelated_player_events(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    open_study(&harness, cx);
    // Persist through the real store, just as a successful playback tick does.
    // No native Windows player is installed by this fake-platform harness.
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = store.media("ui-media").unwrap();
    media.duration_ms = 8000;
    media.last_position_ms = 6500;
    store.put_media(&media).unwrap();
    let checkpoint = commands::synchronization::get_change_checkpoint(&harness.state).unwrap();
    // Playback events need not belong to the row being displayed. They must not
    // overwrite persisted metadata or turn every sample into a full DB refresh.
    harness
        .host
        .emit(DesktopEvent::PlayerState(crate::player::PlayerState {
            revision: 50,
            media_id: Some("previous-media".into()),
            ready: true,
            duration_ms: 120_000,
            position_ms: 90_000,
            ..Default::default()
        }));
    harness.wait(cx, "unrelated sampled player", |root, app| {
        root.session.read(app).player.revision == 50
    });
    harness.drain_callbacks(cx);
    assert_eq!(
        cx.read(|app| harness
            .view
            .read(app)
            .session
            .read(app)
            .snapshot
            .as_ref()
            .unwrap()
            .media[0]
            .duration_ms),
        1000
    );
    harness.route(cx, "library");
    wait_for_library_playback(&harness, cx, 8000, 6500);
    assert_eq!(
        commands::synchronization::get_change_checkpoint(&harness.state).unwrap(),
        checkpoint
    );
    let saved = store.media("ui-media").unwrap();
    assert_eq!((saved.duration_ms, saved.last_position_ms), (8000, 6500));
    cx.update_window(harness.window, |_, window, app| {
        window.click("resume-ui-media", app)
    })
    .unwrap();
    harness.wait(cx, "resume opens the saved media", |root, _| {
        root.route == Route::Study("ui-media".into())
    });
    harness.close(cx);
}

#[cfg(all(not(windows), feature = "e2e-test"))]
#[gpui_kit::test]
fn library_navigation_persists_the_latest_player_clock_before_refresh_and_resume(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    harness
        .state
        .initialize_player(harness.root.path(), 0, || {})
        .unwrap();
    open_study(&harness, cx);
    harness.host.emit(DesktopEvent::PlayerState(
        harness.state.player_state().unwrap(),
    ));
    harness.wait_window(cx, harness.window, "ready seek action", |window| {
        window.find("forward-five").disabled() != Some(true)
    });
    // The native host normally publishes the initial duration before this seek.
    // Only subsequent position changes should leave the media revision alone.
    harness.pause_playback_at(cx, 0);
    harness.state.playback_tick(true).unwrap();
    cx.update_window(harness.window, |_, window, app| {
        window.click("forward-five", app)
    })
    .unwrap();
    harness.drain_callbacks(cx);
    let player = harness.state.player_state().unwrap();
    assert_eq!(player.position_ms, 5000);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    assert_eq!(store.media("ui-media").unwrap().last_position_ms, 0);
    let checkpoint = commands::synchronization::get_change_checkpoint(&harness.state).unwrap();
    // There is no periodic native tick in this harness. Navigation must save the
    // final sampled clock before its asynchronous Library snapshot can read it.
    harness.route(cx, "library");
    wait_for_library_playback(&harness, cx, player.duration_ms, 5000);
    let saved = store.media("ui-media").unwrap();
    assert_eq!(
        (saved.duration_ms, saved.last_position_ms),
        (player.duration_ms, 5000)
    );
    assert_eq!(
        commands::synchronization::get_change_checkpoint(&harness.state).unwrap(),
        checkpoint
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("resume-ui-media", app)
    })
    .unwrap();
    harness.drain_callbacks(cx);
    let resumed = harness.state.player_state().unwrap();
    assert!(resumed.position_ms == 5000 && resumed.paused);
    cx.update_window(harness.window, |_, window, app| {
        window.click("play-toggle", app)
    })
    .unwrap();
    harness.wait(cx, "explicit play after resume starts playback", |_, _| {
        harness
            .state
            .player_state()
            .is_ok_and(|player| !player.paused)
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn library_row_manage_button_filters_and_error_dismiss_preserve_study_click(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = store.media("ui-media").unwrap();
    media.duration_ms = 8000;
    media.last_position_ms = 4000;
    store.put_media(&media).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    wait_for_library_playback(&harness, cx, 8000, 4000);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.find("library-resume-progress-ui-media").visible());
        assert!(window.find("manage-media-ui-media").visible());
        window.click("manage-media-ui-media", app);
    })
    .unwrap();
    harness.wait(cx, "per-row manage opens media dialog", |root, app| {
        root.route == Route::Library && app.windows().len() == 2
    });
    let dialog = cx.read(|app| {
        app.windows()
            .into_iter()
            .find(|window| *window != harness.window)
            .unwrap()
    });
    harness.wait_window(cx, dialog, "media management content", |window| {
        window
            .try_find("media-relink")
            .is_some_and(|view| view.visible())
    });
    cx.update_window(dialog, |_, window, _| window.remove_window())
        .unwrap();
    harness.wait(cx, "media dialog closed", |_, app| app.windows().len() == 1);

    harness.update(cx, |root, _, cx| {
        root.library.update(cx, |library, cx| {
            library.set_error(Some("Library error".into()), cx);
        });
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(
            window.try_find("library-manage-media").is_none(),
            "ambiguous top-level Manage media button is removed when media is healthy"
        );
        assert!(
            window.try_find("library-broken-media-banner").is_none(),
            "broken media warning alert stays hidden when all media is ready"
        );
        assert!(window.find("dismiss-library-error").visible());
        window.click("dismiss-library-error", app);
        window.render_frame(app);
        assert!(window.try_find("dismiss-library-error").is_none());
        window.click("audio", app);
        window.render_frame(app);
        assert!(window.find("library-empty-action").visible());
        window.click("all", app);
        window.render_frame(app);
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait(cx, "study still opens after filter reset", |root, _| {
        root.route == Route::Study("ui-media".into())
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn library_shows_contextual_alert_for_missing_media_and_segmented_controls_work_with_keyboard(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = store.media("ui-media").unwrap();
    media.status = "missing".into();
    store.put_media(&media).unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Media, Some("ui-media".into()));
    harness.wait_window(
        cx,
        harness.window,
        "missing media contextual alert",
        |window| {
            window
                .try_find("library-broken-media-banner")
                .is_some_and(|node| node.visible())
                && window
                    .try_find("library-fix-media")
                    .is_some_and(|node| node.visible())
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.find("library-broken-media-banner").visible());
        // Roving keyboard focus: Shift+Tab from library search lands directly on the
        // active Tab, ArrowRight/Home navigate and select, and Tab exits in one stop.
        window.click("input-state", app);
        window.press("shift-tab", app);
        window.render_frame(app);
        window.press("right", app);
        window.render_frame(app);
        window.press("right", app);
        window.render_frame(app);
        assert!(
            window.find("library-empty-action").visible(),
            "ArrowRight twice moves from All -> Video -> Audio and filters out video"
        );
        window.press("home", app);
        window.render_frame(app);
        assert!(
            window.try_find("library-empty-action").is_none(),
            "Home returns to All"
        );
        window.press("tab", app);
        window.render_frame(app);
        assert_eq!(
            window.find("input-state").focused(),
            Some(true),
            "SegmentedControl exposes a single roving Tab stop"
        );
        window.click("library-fix-media", app);
    })
    .unwrap();
    harness.wait(cx, "fix media opens media dialog", |_, app| {
        app.windows().len() == 2
    });
    let dialog = cx.read(|app| {
        app.windows()
            .into_iter()
            .find(|window| *window != harness.window)
            .unwrap()
    });
    cx.update_window(dialog, |_, window, _| window.remove_window())
        .unwrap();
    harness.wait(cx, "media dialog closed", |_, app| app.windows().len() == 1);

    // Cards status filter bar works as a segmented control.
    harness.route(cx, "cards");
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.find("card-status").visible());
        window.click("card-status-suspended", app);
        window.render_frame(app);
        assert!(window.try_find(("edit-card", 0usize)).is_none());
        window.click("card-status-all", app);
        window.render_frame(app);
        assert!(window.find(("edit-card", 0usize)).visible());
    })
    .unwrap();

    // Settings Appearance segmented controls and ButtonGroup presets render cleanly.
    harness.route(cx, "settings");
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("settings-tab-appearance", app);
        window.render_frame(app);
        assert!(window.find("setting-locale").visible());
        assert!(window.find("setting-theme").visible());
        assert!(window.find("setting-motionPreference").visible());
        assert!(window.find("hd").visible());
        assert!(window.find("standard").visible());
        assert!(window.find("full-hd").visible());
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn media_dialog_exposes_active_audio_track_to_accessibility(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = store.media("ui-media").unwrap();
    media.audio_stream_index = Some(1);
    store.put_media(&media).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    harness.wait(cx, "initial audio track in snapshot", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.media.iter().find(|item| item.id == "ui-media"))
            .is_some_and(|item| item.audio_stream_index == Some(1))
    });
    let streams = vec![
        crate::application::media_tools::MediaStream {
            index: 1,
            kind: "audio".into(),
            codec: "aac".into(),
            language: Some("en".into()),
            title: None,
            is_default: true,
            supported_text: false,
        },
        crate::application::media_tools::MediaStream {
            index: 2,
            kind: "audio".into(),
            codec: "aac".into(),
            language: Some("ja".into()),
            title: None,
            is_default: false,
            supported_text: false,
        },
        crate::application::media_tools::MediaStream {
            index: 3,
            kind: "subtitle".into(),
            codec: "mov_text".into(),
            language: Some("en".into()),
            title: None,
            is_default: false,
            supported_text: true,
        },
    ];
    let (dialog, _) = harness.update(cx, |root, _, cx| {
        media::open_with_streams(
            cx.entity().downgrade(),
            root.session.clone(),
            root.editors.clone(),
            "ui-media".into(),
            streams,
            cx,
        )
        .unwrap()
    });
    harness.wait_window(cx, dialog, "active audio track 1 badge", |window| {
        window
            .try_find(("active-audio-track", 1usize))
            .is_some_and(|node| node.visible())
    });
    cx.update_window(dialog, |_, window, _| {
        let active = window.find(("active-audio-track", 1usize));
        assert_eq!(active.role(), Some(gpui_kit::Role::Label));
        assert_eq!(active.value(), Some("Active"));
        assert!(window.try_find(("active-audio-track", 2usize)).is_none());
    })
    .unwrap();

    media.audio_stream_index = Some(2);
    store.put_media(&media).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    harness.wait_window(cx, dialog, "active audio track 2 badge", |window| {
        window
            .try_find(("active-audio-track", 2usize))
            .is_some_and(|node| node.visible())
    });
    cx.update_window(dialog, |_, window, _| {
        let active = window.find(("active-audio-track", 2usize));
        assert_eq!(active.role(), Some(gpui_kit::Role::Label));
        assert_eq!(active.value(), Some("Active"));
        assert!(window.try_find(("active-audio-track", 1usize)).is_none());
        window.remove_window();
    })
    .unwrap();
    harness.wait(cx, "media dialog closed", |_, app| app.windows().len() == 1);
    harness.close(cx);
}

#[gpui_kit::test]
fn opening_media_from_library_resume_and_import_does_not_autoplay(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = store.media("ui-media").unwrap();
    media.duration_ms = 12_000;
    media.last_position_ms = 4_000;
    store.put_media(&media).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    wait_for_library_playback(&harness, cx, 12_000, 4_000);

    for trigger in [
        gpui_kit::ElementId::from(("study", 0usize)),
        gpui_kit::ElementId::from("resume-ui-media"),
    ] {
        harness.route(cx, "library");
        harness.wait_window(cx, harness.window, "library ready", |window| {
            window
                .try_find(trigger.clone())
                .is_some_and(|node| node.visible())
        });
        cx.update_window(harness.window, |_, window, app| {
            window.click(trigger.clone(), app);
        })
        .unwrap();
        harness.wait(cx, "study opened from library", |root, _| {
            root.route == Route::Study("ui-media".into()) && root.study.is_some()
        });
        harness.drain_callbacks(cx);
        harness.update(cx, |root, _, cx| {
            let study = root.study.as_ref().unwrap().clone();
            study.update(cx, |study, cx| {
                study.error = None;
                study.mark_load_succeeded_for_test(cx);
            });
        });
        let revision = cx.read(|app| harness.view.read(app).session.read(app).player.revision) + 1;
        harness
            .host
            .emit(DesktopEvent::PlayerState(crate::player::PlayerState {
                revision,
                media_id: Some("ui-media".into()),
                ready: true,
                paused: true,
                position_ms: 4_000,
                duration_ms: 12_000,
                volume: 80.,
                rate: 1.,
                ..Default::default()
            }));
        harness.wait(cx, "ready paused player state delivered", |root, app| {
            root.session.read(app).player.revision == revision
        });
        harness.drain_callbacks(cx);
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            assert_eq!(
                window.find("play-toggle").label(),
                Some("Play"),
                "opening via {trigger:?} must remain paused"
            );
        })
        .unwrap();
        let play_error = cx.read(|app| {
            harness
                .view
                .read(app)
                .study
                .as_ref()
                .and_then(|study| study.read(app).error.clone())
        });
        assert!(
            play_error.is_none(),
            "opening via {trigger:?} must not dispatch an automatic play control: {play_error:?}"
        );
    }

    harness.route(cx, "library");
    let file = harness.root.path().join("import-paused.mp4");
    std::fs::write(&file, b"import fixture; never decoded").unwrap();
    let (dialog, workspace) = harness.update(cx, |root, _, cx| {
        let backend = root.session.read(cx).backend.clone();
        let workspace = cx.new(|cx| import::ImportWorkspace::new(backend, cx));
        let dialog = import::open(root.session.clone(), workspace.clone(), cx).unwrap();
        (dialog, workspace)
    });
    harness.wait(cx, "import workspace ready", |_, app| {
        workspace.read(app).view().ready
    });
    cx.update(|app| {
        workspace.update(app, |workspace, cx| {
            workspace.add(vec![file.to_string_lossy().into_owned()], true, cx);
        });
    });
    harness.wait(cx, "import row imported", |_, app| {
        workspace
            .read(app)
            .view()
            .rows
            .first()
            .is_some_and(|row| row.media_id.is_some())
    });
    let imported_id = cx.read(|app| workspace.read(app).view().rows[0].id as usize);
    let media_id = cx.read(|app| workspace.read(app).view().rows[0].media_id.clone().unwrap());
    cx.update_window(dialog, |_, window, app| {
        window.render_frame(app);
        assert_eq!(
            window.find(("open-import", imported_id)).label(),
            Some("Open")
        );
        window.click(("open-import", imported_id), app);
    })
    .unwrap();
    harness.wait(cx, "import open navigated to Study", |root, _| {
        root.route == Route::Study(media_id.clone()) && root.study.is_some()
    });
    harness.drain_callbacks(cx);
    harness.update(cx, |root, _, cx| {
        let study = root.study.as_ref().unwrap().clone();
        study.update(cx, |study, cx| {
            study.error = None;
            study.mark_load_succeeded_for_test(cx);
        });
    });
    let revision = cx.read(|app| harness.view.read(app).session.read(app).player.revision) + 1;
    harness
        .host
        .emit(DesktopEvent::PlayerState(crate::player::PlayerState {
            revision,
            media_id: Some(media_id),
            ready: true,
            paused: true,
            position_ms: 0,
            duration_ms: 8_000,
            volume: 80.,
            rate: 1.,
            ..Default::default()
        }));
    harness.wait(cx, "imported player state delivered", |root, app| {
        root.session.read(app).player.revision == revision
    });
    harness.drain_callbacks(cx);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(window.find("play-toggle").label(), Some("Play"));
    })
    .unwrap();
    let import_play_error = cx.read(|app| {
        harness
            .view
            .read(app)
            .study
            .as_ref()
            .and_then(|study| study.read(app).error.clone())
    });
    assert!(
        import_play_error.is_none(),
        "opening from import dialog must not dispatch automatic play: {import_play_error:?}"
    );
    harness.close(cx);
}
