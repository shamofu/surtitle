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
fn library_toolbar_fits_both_locales_and_the_activity_drawer(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = store.media("ui-media").unwrap();
    media.duration_ms = 8000;
    media.last_position_ms = 4000;
    store.put_media(&media).unwrap();

    for (locale, more) in [("en", "More"), ("ja", "その他")] {
        let mut settings = harness.state.settings().unwrap();
        settings.locale = locale.into();
        commands::models::update_settings(&harness.state, settings).unwrap();
        harness.update(cx, |root, _, cx| {
            root.session.update(cx, |session, cx| session.refresh(cx));
        });
        harness.wait(cx, "requested locale and resume card", |root, app| {
            root.session
                .read(app)
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| {
                    snapshot.settings.locale == locale && snapshot.media[0].last_position_ms == 4000
                })
        });
        for (width, columns) in [(999., 1.), (1000., 2.), (1440., 3.), (1600., 3.)] {
            cx.simulate_window_resize(harness.window, size(px(width), px(830.)));
            harness.wait_window(
                cx,
                harness.window,
                "single resume card keeps its column",
                |window| {
                    let frame = window.find("library-header").bounds();
                    let card = window.find("resume-ui-media").bounds();
                    let expected_width = (frame.size.width - px(12. * (columns - 1.))) / columns;
                    (card.size.width - expected_width).abs() <= px(1.)
                        && card.left() == frame.left()
                        && window.find("library-progress-ui-media").bounds().size.width == px(240.)
                },
            );
        }
        cx.simulate_window_resize(harness.window, size(px(1120.), px(830.)));
        harness.wait_window(cx, harness.window, "direct Library actions", |window| {
            window
                .try_find("library-transfer")
                .is_some_and(|node| node.visible())
                && window
                    .try_find("open-import")
                    .is_some_and(|node| node.visible())
                && window.try_find("library-more").is_none()
        });
        harness.update(cx, |root, window, cx| root.open_activity(window, cx));
        harness.wait_window(
            cx,
            harness.window,
            "actions folded beside Activity",
            |window| {
                window
                    .try_find("library-more")
                    .is_some_and(|node| node.visible())
                    && window.try_find("library-transfer").is_none()
                    && window.try_find("open-import").is_none()
            },
        );
        cx.simulate_window_resize(harness.window, size(px(800.), px(830.)));
        let last_layout = std::cell::RefCell::new(String::new());
        harness.wait_window_with_diagnostics(
            cx,
            harness.window,
            "search shrinks beside Activity",
            |window| {
                let header = window.find("library-header").bounds();
                let search_frame = window.find("library-search-frame");
                let search = search_frame.bounds();
                *last_layout.borrow_mut() = format!(
                    "{locale}, header {header:?}, search {search_frame:?}, filter {:?}, all {:?}",
                    window.find("library-filter"),
                    window.find("all"),
                );
                search.size.width > px(100.)
                    && search.size.width < px(238.)
                    && search.right() <= header.right()
                    && search_frame.visible()
            },
            |_, _| last_layout.borrow().clone(),
        );
        cx.simulate_window_resize(harness.window, size(px(740.), px(830.)));
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            assert_eq!(window.find("library-more").label(), Some(more));
            let right = window.find("library-header").bounds().right();
            for id in [
                "all",
                "library-watch-file",
                "resume-ui-media",
                "library-search-frame",
            ] {
                let control = window.find(id);
                assert!(control.visible(), "{id} in {locale}");
                assert!(
                    control.bounds().right() <= right,
                    "{id} stays in the Library pane"
                );
            }
        })
        .unwrap();
        harness.update(cx, |root, window, cx| {
            root.close_activity(false, window, cx)
        });
        harness.wait_window(
            cx,
            harness.window,
            "full search width without Activity",
            |window| window.find("library-search-frame").bounds().size.width == px(238.),
        );
    }
    harness.close(cx);
}

#[gpui_kit::test]
fn library_more_dismisses_and_restores_focus_after_resizing_or_closing_a_dialog(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    cx.simulate_window_resize(harness.window, size(px(840.), px(830.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.press("shift-tab", app);
        window.render_frame(app);
        assert_eq!(window.find("library-more").focused(), Some(true));
        window.press("space", app);
    })
    .unwrap();
    let more_is_open = |window: &Window| {
        window
            .try_find("open-import")
            .is_some_and(|node| node.visible())
            && window
                .try_find("library-transfer")
                .is_some_and(|node| node.visible())
    };
    harness.wait_window(cx, harness.window, "keyboard opens More", more_is_open);
    cx.update_window(harness.window, |_, window, _| {
        assert_eq!(window.find("library-more").expanded(), Some(true));
    })
    .unwrap();
    cx.update_window(harness.window, |_, window, app| window.press("escape", app))
        .unwrap();
    harness.wait_window(cx, harness.window, "Escape restores More focus", |window| {
        !more_is_open(window) && window.find("library-more").focused() == Some(true)
    });

    cx.update_window(harness.window, |_, window, app| window.press("enter", app))
        .unwrap();
    harness.wait_window(cx, harness.window, "Enter opens More", more_is_open);
    cx.update_window(harness.window, |_, window, app| {
        window.click("library-search-frame", app)
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "outside click dismisses More and focuses search",
        |window| !more_is_open(window) && window.find("input-state").focused() == Some(true),
    );

    cx.update_window(harness.window, |_, window, app| {
        window.click("library-more", app)
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "More before resize", more_is_open);
    cx.simulate_window_resize(harness.window, size(px(1600.), px(830.)));
    harness.wait_window(
        cx,
        harness.window,
        "wide Import options replaces More focus",
        |window| {
            window.try_find("library-more").is_none()
                && window.find("open-import").focused() == Some(true)
        },
    );

    cx.simulate_window_resize(harness.window, size(px(840.), px(830.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("library-more", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "More before Backups & export",
        more_is_open,
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("library-transfer", app)
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "library backup dialog", |window| {
        window
            .try_find("close-transfer")
            .is_some_and(|node| node.visible())
    });
    cx.simulate_window_resize(harness.window, size(px(1600.), px(830.)));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("close-transfer", app);
    })
    .unwrap();
    harness.wait_window_with_diagnostics(
        cx,
        harness.window,
        "wide Backups & export receives restored focus",
        |window| {
            window.try_find("library-more").is_none()
                && window.find("library-transfer").focused() == Some(true)
        },
        |root, app| format!("modal open: {}", root.modals.read(app).is_open()),
    );

    cx.simulate_window_resize(harness.window, size(px(840.), px(830.)));
    cx.update_window(harness.window, |_, window, app| {
        window.click("library-more", app);
        window.click("open-import", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "library import dialog", |window| {
        window
            .try_find("close-import")
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("close-import", app)
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "Import returns focus to More",
        |window| !more_is_open(window) && window.find("library-more").focused() == Some(true),
    );

    cx.update_window(harness.window, |_, window, app| {
        window.click("library-more", app)
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "More before freeze", more_is_open);
    harness.update(cx, |root, _, cx| {
        root.library
            .update(cx, |library, cx| library.freeze(true, cx));
    });
    harness.wait_window(
        cx,
        harness.window,
        "freeze dismisses More and gives search focus",
        |window| !more_is_open(window) && window.find("input-state").focused() == Some(true),
    );
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("library-more", app);
        window.render_frame(app);
        assert!(
            !more_is_open(window),
            "frozen Library keeps secondary actions closed"
        );
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn library_resume_cards_follow_width_and_refresh_when_media_becomes_unavailable(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut workspace = surtitle_core::workspace::WorkspaceStore::open(
        harness.root.path().join("data-v1/workspace.sqlite"),
    )
    .unwrap();
    let generation = store.learning_generation().unwrap();
    let template = store.media("ui-media").unwrap();
    for index in 0..48 {
        let mut media = template.clone();
        media.id = format!("resume-fixture-{index}");
        media.title = format!("Continue fixture {index}");
        media.duration_ms = if index == 23 { 0 } else { 4000 };
        media.last_position_ms = match index {
            44 => 0,
            45 => media.duration_ms,
            _ => 1500,
        };
        if index == 46 {
            media.status = "error".into();
        }
        store.put_media(&media).unwrap();
    }
    for index in [7, 15, 23, 44, 45, 46] {
        workspace
            .record_watch(&format!("resume-fixture-{index}"), &generation)
            .unwrap();
    }
    harness.state.changes.publish(ChangeDomain::Media, None);
    harness.wait(cx, "fixture media and recorded watch order", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| {
                snapshot.media.len() == 49
                    && snapshot
                        .recently_watched
                        .first()
                        .is_some_and(|id| id == "resume-fixture-46")
            })
    });

    let resume_buttons = [
        "resume-resume-fixture-23",
        "resume-resume-fixture-15",
        "resume-resume-fixture-7",
    ];
    for (width, count) in [
        (840., 1),
        (999., 1),
        (1000., 2),
        (1439., 2),
        (1440., 3),
        (1600., 3),
    ] {
        cx.simulate_window_resize(harness.window, size(px(width), px(830.)));
        harness.wait_window(
            cx,
            harness.window,
            &format!("{count} resume cards at {width}px"),
            |window| {
                resume_buttons[..count]
                    .iter()
                    .all(|&id| window.try_find(id).is_some_and(|node| node.visible()))
            },
        );
        cx.update_window(harness.window, |_, window, _| {
            let rendered = window
                .elements()
                .into_iter()
                .filter(|element| {
                    element.visible()
                        && element
                            .label()
                            .is_some_and(|label| label.ends_with(": Continue"))
                })
                .count();
            assert_eq!(rendered, count, "visible resume cards at {width}px");
            for pair in resume_buttons[..count].windows(2) {
                let left = window.find(pair[0]).bounds();
                let right = window.find(pair[1]).bounds();
                assert_eq!(left.top(), right.top());
                assert!(left.right() < right.left());
            }
            assert!(window.find("library-watch-file").visible());
            if width == 840. {
                assert!(window.find("library-more").visible());
            } else if width == 1600. {
                assert!(window.find("open-import").visible());
            }
        })
        .unwrap();
    }

    let mut newest = store.media("resume-fixture-23").unwrap();
    newest.path = harness
        .root
        .path()
        .join("missing-resume-media.mp4")
        .to_string_lossy()
        .into_owned();
    store.put_media(&newest).unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Media, Some(newest.id));
    harness.wait_window(
        cx,
        harness.window,
        "resume candidates refresh after media validation",
        |window| {
            window.try_find(resume_buttons[0]).is_none()
                && window
                    .try_find("resume-resume-fixture-47")
                    .is_some_and(|node| node.visible())
                && window.find("library-broken-media-banner").visible()
        },
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn library_virtualizes_one_hundred_rows_and_retains_the_filter_anchor(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut media = store.media("ui-media").unwrap();
    let long_title = "A library title that wraps across several lines "
        .repeat(12)
        .trim_end()
        .to_owned();
    for index in 0..99 {
        media.id = format!("library-fixture-{index}");
        media.title = if index == 98 {
            long_title.clone()
        } else {
            format!("Practice {index}")
        };
        media.kind = if index % 2 == 0 { "audio" } else { "video" }.into();
        store.put_media(&media).unwrap();
    }
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    harness.wait(cx, "100 material rows", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.media.len() == 100)
    });
    harness.drain_callbacks(cx);
    cx.simulate_window_resize(harness.window, size(px(840.), px(830.)));
    let (retained_title, offset) = cx
        .update_window(harness.window, |_, window, app| {
            let row_work = |app: &gpui_kit::App| {
                harness
                    .view
                    .read(app)
                    .library
                    .read(app)
                    .list_observation_for_test()
            };
            window.render_frame(app);
            let (list, _, _) = row_work(app);
            list.scroll_to(gpui_kit::ListOffset::default());
            window.refresh();
            window.render_frame(app);
            assert!(window.try_find(("study", 99usize)).is_none());
            let long_row = window.find(("study", 0usize));
            assert_eq!(long_row.label(), Some(long_title.as_str()));
            assert!(long_row.bounds().size.height > px(90.));
            let (_, rendered, projected) = row_work(app);
            assert!((1..80).contains(&rendered), "built {rendered} library rows");

            for _ in 0..24 {
                if window.find(("study", 0usize)).focused() == Some(true) {
                    break;
                }
                window.press("tab", app);
                window.render_frame(app);
            }
            assert_eq!(window.find(("study", 0usize)).focused(), Some(true));
            for (key, index) in [("end", 99usize), ("up", 98), ("down", 99), ("home", 0)] {
                window.press(key, app);
                window.render_frame(app);
                let target = window.find(("study", index));
                assert!(target.visible(), "{key} shows material {index}");
                assert_eq!(
                    target.focused(),
                    Some(true),
                    "{key} focuses material {index}"
                );
            }
            for _ in 0..4 {
                window.scroll(
                    "library-media",
                    ScrollDelta::Pixels(point(px(0.), px(-600.))),
                    app,
                );
                window.render_frame(app);
            }
            window.scroll(
                "library-media",
                ScrollDelta::Pixels(point(px(0.), px(-13.))),
                app,
            );
            window.render_frame(app);
            let (_, rendered, projected_after_scroll) = row_work(app);
            assert!((1..80).contains(&rendered), "built {rendered} library rows");
            assert_eq!(projected_after_scroll, projected);
            for index in [0usize, 99] {
                assert!(
                    window
                        .try_find(("study", index))
                        .is_none_or(|row| !row.visible())
                );
            }
            let list_top = window.find("library-media").bounds().top();
            let (index, anchor) = (0..99usize)
                .rev()
                .find_map(|index| {
                    let row = window.try_find_by_label(&format!("Practice {index}"))?;
                    (row.visible() && row.bounds().bottom() > list_top)
                        .then_some((index, row.bounds()))
                })
                .expect("middle of the material list is visible");
            assert!((15..85).contains(&index), "scrolled anchor index {index}");
            let offset = list_top - anchor.top();
            assert!(offset > px(0.), "the anchor is partway through its row");
            window.click("audio", app);
            window.render_frame(app);
            let retained_title = format!("Practice {}", index - index % 2);
            let retained = window.find_by_label(&retained_title);
            assert!(retained.visible());
            assert_eq!(
                window.find("library-media").bounds().top() - retained.bounds().top(),
                offset
            );
            assert!(window.try_find(("study", 49usize)).is_none());
            window.click("all", app);
            window.render_frame(app);
            assert_eq!(
                window.find("library-media").bounds().top()
                    - window.find_by_label(&retained_title).bounds().top(),
                offset
            );
            assert_eq!(row_work(app).2, projected);
            for _ in 0..16 {
                if window.find_by_label(&retained_title).focused() == Some(true) {
                    break;
                }
                window.press("tab", app);
                window.render_frame(app);
            }
            assert_eq!(window.find_by_label(&retained_title).focused(), Some(true));
            (retained_title, offset)
        })
        .unwrap();

    let moved = store.media("library-fixture-0").unwrap();
    store.remove_media(&moved.id).unwrap();
    store.put_media(&moved).unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Media, Some(moved.id.clone()));
    harness.wait(cx, "reordered material rows", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| {
                snapshot
                    .media
                    .first()
                    .is_some_and(|first| first.id == moved.id)
            })
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let retained = window.find_by_label(&retained_title);
        assert!(retained.visible());
        assert_eq!(retained.focused(), Some(true));
        assert_eq!(
            window.find("library-media").bounds().top() - retained.bounds().top(),
            offset
        );
    })
    .unwrap();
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
            && root.modals.read(app).is_open()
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
        root.route == Route::Library && root.modals.read(app).is_open()
    });
    harness.wait_window(cx, harness.window, "media management content", |window| {
        window
            .try_find("media-relink")
            .is_some_and(|view| view.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("close-media", app)
    })
    .unwrap();
    harness.wait(cx, "media dialog closed", |root, app| {
        !root.modals.read(app).is_open()
    });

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
    harness.wait_window(
        cx,
        harness.window,
        "fix media opens media dialog",
        |window| {
            window
                .try_find("close-media")
                .is_some_and(|node| node.visible())
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("close-media", app)
    })
    .unwrap();
    harness.wait(cx, "media dialog closed", |root, app| {
        !root.modals.read(app).is_open()
    });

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
    harness.update(cx, |root, window, cx| {
        let view = media::open_with_streams(
            cx.entity().downgrade(),
            root.session.clone(),
            root.editors.clone(),
            "ui-media".into(),
            streams,
            cx,
        );
        root.modals.update(cx, |modals, cx| {
            modals.open_primary(modals::ActiveModal::Media(view), window, cx);
        });
    });
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    harness.wait_window(cx, harness.window, "active audio track 1 badge", |window| {
        window
            .try_find(("active-audio-track", 1usize))
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, _| {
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
    harness.wait_window(cx, harness.window, "active audio track 2 badge", |window| {
        window
            .try_find(("active-audio-track", 2usize))
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        let active = window.find(("active-audio-track", 2usize));
        assert_eq!(active.role(), Some(gpui_kit::Role::Label));
        assert_eq!(active.value(), Some("Active"));
        assert!(window.try_find(("active-audio-track", 1usize)).is_none());
        assert!(modals::request_close(window, app));
    })
    .unwrap();
    harness.wait(cx, "media dialog closed", |root, app| {
        app.windows().len() == 1 && !root.modals.read(app).is_open()
    });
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
    let workspace = harness.update(cx, |root, window, cx| {
        let workspace = root.library.read(cx).imports().clone();
        let dialog = import::open(root.session.clone(), workspace.clone(), window, cx);
        root.modals.update(cx, |modals, cx| {
            modals.open_primary(modals::ActiveModal::Import(dialog), window, cx);
        });
        workspace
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
    cx.update_window(harness.window, |_, window, app| {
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
