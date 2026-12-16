// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::application::operations::OperationContext;
use gpui_kit::component::ActiveTheme;
use gpui_kit::test::TestEventExt;

fn open_settings(
    harness: &Harness,
    width: f32,
    cx: &mut TestAppContext,
) -> (AnyWindowHandle, Entity<settings::SettingsView>) {
    open_test_window(cx, size(px(width), px(1000.)), |_, app| {
        let root = harness.view.read(app);
        let session = root.session.clone();
        let editors = root.editors.clone();
        app.new(|cx| settings::SettingsView::new(session, editors, cx))
    })
}

fn settings_window(harness: &Harness, width: f32, cx: &mut TestAppContext) -> AnyWindowHandle {
    open_settings(harness, width, cx).0
}

fn bounds(cx: &mut TestAppContext, window: AnyWindowHandle, id: &str) -> Bounds<gpui_kit::Pixels> {
    cx.update_window(window, |_, window, app| {
        window.render_frame(app);
        window.find(id.to_owned()).bounds()
    })
    .unwrap()
}

fn locale(harness: &Harness, value: &str, cx: &mut TestAppContext) {
    // Finish the preceding case's drafts before changing their canonical revision.
    harness.wait(
        cx,
        "settings edits before test language change",
        |root, app| !root.editors.read(app).pending(),
    );
    let mut settings = harness.state.settings().unwrap();
    settings.locale = value.into();
    commands::models::update_settings(&harness.state, settings).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx))
    });
    harness.wait(cx, "test interface language", |root, app| {
        // The session snapshot and editor reload have independent completions.
        let registry = root.editors.read(app);
        root.session.read(app).text("ja", "en") == value
            && !registry.pending()
            && registry
                .key_for("settings", "default")
                .and_then(|key| registry.view(&key))
                .is_some_and(|view| view.ready && view.fields["locale"] == value)
    });
}

#[gpui_kit::test]
fn notebook_search_keeps_the_visible_hint_and_keyboard_shortcut(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness.route(cx, "cards");
    let shortcut =
        gpui_kit::component::kbd::Kbd::format(&gpui_kit::Keystroke::parse("ctrl-f").unwrap());
    for (locale_id, placeholder, accessible_label) in [
        (
            "en",
            "Search notebook",
            "Search phrases, translations, notes",
        ),
        ("ja", "ノートを検索", "表現・訳・解説を検索"),
    ] {
        locale(&harness, locale_id, cx);
        for (width, height) in [(840., 443.), (1024., 720.), (1600., 1000.)] {
            cx.simulate_window_resize(harness.window, size(px(width), px(height)));
            harness.route(cx, "notebook-cards");
            cx.update_window(harness.window, |_, window, app| {
                window.render_frame(app);
                super::keyboard::tab_to(window, app, "cards-export");
                let field = window.find("card-search");
                assert!(field.visible());
                assert_eq!(field.placeholder(), Some(placeholder));
                assert_eq!(field.label(), Some(accessible_label));
                assert_eq!(field.focused(), Some(false));
                let editor = window.within("card-search").find("input-state").bounds();
                let shortcut_visible =
                    gpui_kit::base::test_support::texts(window)
                        .into_iter()
                        .any(|text| {
                            text.visible()
                                && text.text() == shortcut
                                && text
                                    .path()
                                    .contains(&gpui_kit::ElementId::from("card-search"))
                                && text.bounds().left() >= editor.right()
                        });
                assert!(shortcut_visible, "{locale_id} at {width}px");
                let run = gpui_kit::TextRun {
                    len: placeholder.len(),
                    font: gpui_kit::font(app.theme().font_family.clone()),
                    color: app.theme().foreground,
                    ..Default::default()
                };
                let text = window.text_system().shape_line(
                    placeholder.into(),
                    window.rem_size() * 0.875,
                    &[run],
                    None,
                );
                assert!(text.width <= editor.size.width, "{locale_id} at {width}px");

                window.press("ctrl-f", app);
                assert_eq!(window.find("card-search").focused(), Some(true));
                window.input("at home", app);
                assert_eq!(window.find("card-search").value(), Some("at home"));
                window.press("ctrl-a", app);
                window.press("backspace", app);
                assert_eq!(window.find("card-search").value(), Some(""));
            })
            .unwrap();
        }
    }
    harness.close(cx);
}

#[gpui_kit::test]
fn settings_tool_progress_switches_when_the_total_becomes_known(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness.route(cx, "settings");
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("settings-tab-tools", app);
    })
    .unwrap();
    let operation = harness
        .state
        .test_operations()
        .start(
            "tool_download",
            "FFmpeg download",
            OperationContext {
                tool_id: Some("ffmpeg"),
                ..Default::default()
            },
        )
        .unwrap();
    let reporter = operation.reporter();
    let progress_id = format!("tool-operation-progress-ffmpeg-{}", reporter.id());
    let bar = cx.read(|app| *app.theme().tokens.progress_bar);
    let paints_progress = |window: &Window, fraction: f32, start_fraction: f32| {
        let Some(progress) = window.try_find(progress_id.clone()) else {
            return false;
        };
        assert_eq!(progress.role(), Some(gpui_kit::Role::ProgressIndicator));
        assert_eq!(progress.label(), Some("FFmpeg download"));
        assert!(progress.visible());
        let bounds = progress.bounds();
        let scale = window.scale_factor();
        window.painted_quads().into_iter().any(|quad| {
            quad.background.as_solid() == Some(bar)
                && (px(quad.bounds.origin.y.0 / scale) - bounds.top()).abs() <= px(1.)
                && (px(quad.bounds.origin.x.0 / scale)
                    - (bounds.left() + bounds.size.width * start_fraction))
                    .abs()
                    <= px(1.)
                && (px(quad.bounds.size.width.0 / scale) - bounds.size.width * fraction).abs()
                    <= px(1.)
        })
    };

    reporter.progress("downloading", Some(60), None, Some("bytes"));
    harness.wait_window(
        cx,
        harness.window,
        "indeterminate tool progress",
        |window| paints_progress(window, 0.35, 0.325),
    );
    let before = bounds(cx, harness.window, &progress_id);

    reporter.progress("downloading", Some(60), Some(100), Some("bytes"));
    harness.wait_window(cx, harness.window, "60% tool progress", |window| {
        paints_progress(window, 0.6, 0.)
    });
    assert_eq!(bounds(cx, harness.window, &progress_id), before);

    operation.finish(&Ok(()), false, None);
    harness.wait_window(
        cx,
        harness.window,
        "finished tool progress clears",
        |window| window.try_find(progress_id.clone()).is_none(),
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn recovery_copies_only_the_selected_part_of_saved_input(cx: &mut TestAppContext) {
    const SAVED: &str = "89.123456789012345678901234567890";
    let harness = Harness::open(cx);
    commands::ui_drafts::save_ui_draft(
        &harness.state,
        surtitle_core::workspace::SaveUiDraft {
            kind: "settings".into(),
            entity_id: "default".into(),
            expected_revision: 0,
            fields: [("retentionInput".into(), SAVED.into())].into(),
        },
    )
    .unwrap();
    harness.update(cx, |root, window, cx| root.open_recovery(window, cx));
    harness.wait_window(cx, harness.window, "saved recovery input", |window| {
        window.try_find("recovery-content").is_some_and(|document| {
            document.visible() && document.value().is_some_and(|s| s.contains(SAVED))
        })
    });
    cx.update_window(harness.window, |_, window, app| {
        let document = window.find("recovery-content");
        let raw = document.value().unwrap();
        let bounds = document.bounds();
        let first_line = bounds.top() + px(20.);
        window.drag(
            point(bounds.left() + px(13.), first_line),
            point(bounds.left() + px(172.), first_line),
            app,
        );
        let selected = gpui_kit::base::TextSelection::selected_text(window, app);
        assert!(selected.contains("89."), "selected text: {selected:?}");
        assert!(selected.len() < raw.len() && raw.contains(&selected));
        window.press("ctrl-c", app);
        assert_eq!(
            app.read_from_clipboard().and_then(|item| item.text()),
            Some(selected)
        );
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn settings_language_picker_searches_both_names_and_keeps_custom_codes(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    locale(&harness, "en", cx);
    let window = settings_window(&harness, 1024., cx);
    harness.wait_window(cx, window, "settings language loaded", |window| {
        window
            .try_find("settings-learningLanguage")
            .is_some_and(|field| field.value() == Some("en") && field.disabled() != Some(true))
    });
    cx.update_window(window, |_, window, app| {
        window.click("language-options-learningLanguage", app);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, app| window.input("イタリア", app))
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    cx.update_window(window, |_, window, app| {
        window.render_frame(app);
        window.press("down", app);
        window.press("enter", app);
    })
    .unwrap();
    harness.wait_window(cx, window, "language selection committed", |window| {
        window.find("settings-learningLanguage").value() == Some("it")
    });
    cx.update_window(window, |_, window, app| {
        window.click("settings-learningLanguage", app);
        window.press("ctrl-a", app);
        window.input("pt-BR", app);
        window.press("tab", app);
    })
    .unwrap();
    harness.wait_window(cx, window, "custom language code survives blur", |window| {
        window.find("settings-learningLanguage").value() == Some("pt-BR")
    });
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn settings_validation_does_not_move_later_fields(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    for language in ["en", "ja"] {
        locale(&harness, language, cx);
        for width in [720., 1280.] {
            let window = settings_window(&harness, width, cx);
            let before = bounds(cx, window, "setting-proficiency");
            cx.update_window(window, |_, window, app| {
                window.click("settings-learningLanguage", app);
                window.press("ctrl-a", app);
                window.press("backspace", app);
            })
            .unwrap();
            harness.wait_window(cx, window, "empty language input", |window| {
                window.find("settings-learningLanguage").value() == Some("")
            });
            assert_eq!(
                before,
                bounds(cx, window, "setting-proficiency"),
                "validation moved later controls: {language}, {width}"
            );
            cx.update_window(window, |_, window, app| window.input("en", app))
                .unwrap();
            harness.wait_window(cx, window, "valid language restored", |window| {
                window.find("settings-learningLanguage").value() == Some("en")
            });
            assert_eq!(before, bounds(cx, window, "setting-proficiency"));
            cx.update_window(window, |_, window, _| window.remove_window())
                .unwrap();
        }
    }
    harness.close(cx);
}

#[gpui_kit::test]
fn import_language_search_keeps_file_controls_in_place(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    for language in ["en", "ja"] {
        locale(&harness, language, cx);
        for width in [480., 1000.] {
            harness.update(cx, |root, window, cx| {
                let workspace = cx.new(|cx| import::ImportWorkspace::new(root.session.clone(), cx));
                let dialog = import::open(root.session.clone(), workspace, window, cx);
                root.modals.update(cx, |modals, cx| {
                    modals.open_primary(modals::ActiveModal::Import(dialog), window, cx);
                });
            });
            cx.simulate_window_resize(harness.window, size(px(width), px(780.)));
            harness.wait_window(cx, harness.window, "import ready", |window| {
                window
                    .try_find("import-pick")
                    .is_some_and(|node| node.disabled() != Some(true))
            });
            cx.update_window(harness.window, |_, window, app| {
                window.click("import-language-options", app)
            })
            .unwrap();
            let before = bounds(cx, harness.window, "import-pick");
            for text in ["", "language-with-no-match", "a", "en"] {
                cx.update_window(harness.window, |_, window, app| {
                    let label = if language == "ja" {
                        "学習する言語"
                    } else {
                        "Learning language"
                    };
                    let position = window.find_by_label(label).bounds().center();
                    window.pointer_down(position, gpui_kit::MouseButton::Left, app);
                    window.pointer_up(position, gpui_kit::MouseButton::Left, app);
                    window.press("ctrl-a", app);
                    window.press("backspace", app);
                    if !text.is_empty() {
                        window.input(text, app);
                    }
                })
                .unwrap();
                harness.wait_window(cx, harness.window, "language search updated", |window| {
                    window
                        .find_by_label(if language == "ja" {
                            "学習する言語"
                        } else {
                            "Learning language"
                        })
                        .value()
                        == Some(text)
                });
                assert_eq!(
                    before,
                    bounds(cx, harness.window, "import-pick"),
                    "suggestions moved file picker: {language}, {text}"
                );
            }
            cx.update_window(harness.window, |_, window, app| {
                assert!(modals::request_close(window, app));
            })
            .unwrap();
            harness.wait(cx, "import modal closed", |root, app| {
                !root.modals.read(app).is_open()
            });
        }
    }
    harness.close(cx);
}

#[gpui_kit::test]
fn source_save_completion_keeps_action_bounds(cx: &mut TestAppContext) {
    for language in ["en", "ja"] {
        for width in [420., 850.] {
            // Each geometry case owns its source writer; closing a dialog queues
            // a final flush that can still be running when the next case starts.
            let harness = Harness::open(cx);
            locale(&harness, language, cx);
            let cues =
                commands::subtitles::list_segments(&harness.state, "ui-media".into()).unwrap();
            harness.update(cx, |root, _, cx| {
                source_form::open_with_term(
                    root.session.clone(),
                    root.sources.clone(),
                    "subtitle",
                    vec![cues[0].clone()],
                    None,
                    cx,
                )
                .unwrap();
            });
            harness.wait(cx, "source modal opened", |root, app| {
                app.windows().len() == 1 && root.modals.read(app).is_open()
            });
            cx.simulate_window_resize(harness.window, size(px(width), px(780.)));
            harness.wait_window(cx, harness.window, "source ready", |window| {
                window
                    .try_find("save-source")
                    .is_some_and(|node| node.disabled() != Some(true))
            });
            let before_close = bounds(cx, harness.window, "close-source");
            let before_save = bounds(cx, harness.window, "save-source");
            let before_viewport = bounds(cx, harness.window, "source-editor-scroll");
            let lock =
                rusqlite::Connection::open(harness.root.path().join("data-v1/learning.sqlite"))
                    .unwrap();
            lock.execute_batch("BEGIN IMMEDIATE").unwrap();
            cx.update_window(harness.window, |_, window, app| {
                window.click("save-source", app)
            })
            .unwrap();
            harness.wait_window(cx, harness.window, "source save in flight", |window| {
                window.find("save-source").disabled() == Some(true)
                    && window.find("close-source").disabled() == Some(true)
            });
            assert_eq!(
                before_close,
                bounds(cx, harness.window, "close-source"),
                "save in flight moved close: {language}, {width}"
            );
            assert_eq!(before_save, bounds(cx, harness.window, "save-source"));
            assert_eq!(
                before_viewport,
                bounds(cx, harness.window, "source-editor-scroll"),
                "save in flight resized editor viewport: {language}, {width}"
            );
            lock.execute_batch("ROLLBACK").unwrap();
            harness.wait(cx, "clean source save closes modal", |root, app| {
                app.windows().len() == 1 && !root.modals.read(app).is_open()
            });
            harness.close(cx);
        }
    }
}

#[gpui_kit::test]
fn settings_autosave_and_freeze_preserve_the_form_viewport(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    for language in ["en", "ja"] {
        locale(&harness, language, cx);
        for width in [480., 1280.] {
            let window = settings_window(&harness, width, cx);
            let before = bounds(cx, window, "settings-scroll");
            let backend = cx.read(|app| harness.view.read(app).session.read(app).backend.clone());
            backend.exclusive.store(true, Ordering::Release);
            assert_eq!(
                before,
                bounds(cx, window, "settings-scroll"),
                "freeze resized form viewport: {language}, {width}"
            );
            backend.exclusive.store(false, Ordering::Release);
            // Autosave persists the raw draft in workspace.sqlite before the
            // preferences.json commit; learning.sqlite does not block this save.
            let database =
                rusqlite::Connection::open(harness.root.path().join("data-v1/workspace.sqlite"))
                    .unwrap();
            database.execute_batch("BEGIN IMMEDIATE").unwrap();
            cx.update_window(window, |_, window, app| {
                window.click("settings-learningLanguage", app);
                window.press("ctrl-a", app);
                window.input("fr", app);
                window.click("settings-explanationLanguage", app);
            })
            .unwrap();
            harness.wait(cx, "settings save in flight", |root, app| {
                let registry = root.editors.read(app);
                registry
                    .key_for("settings", "default")
                    .and_then(|key| registry.view(&key))
                    .is_some_and(|view| {
                        view.saving
                            && view
                                .fields
                                .get("learningLanguage")
                                .is_some_and(|raw| raw == "fr")
                    })
            });
            assert_eq!(harness.state.settings().unwrap().learning_language, "en");
            assert_eq!(
                before,
                bounds(cx, window, "settings-scroll"),
                "saving resized form viewport: {language}, {width}"
            );
            database.execute_batch("COMMIT").unwrap();
            harness.wait(cx, "settings save finished", |root, app| {
                !root.editors.read(app).pending()
            });
            cx.read(|app| {
                let registry = harness.view.read(app).editors.read(app);
                let key = registry.key_for("settings", "default").unwrap();
                let view = registry.view(&key).unwrap();
                assert!(
                    !view.saving && !view.dirty && view.error.is_none(),
                    "autosave did not finish cleanly: {language}, {width}: {view:?}"
                );
                assert_eq!(view.fields["learningLanguage"], "fr");
            });
            let saved: crate::application::Preferences = serde_json::from_reader(
                std::fs::File::open(harness.root.path().join("preferences.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(saved.settings.learning_language, "fr");
            assert_eq!(before, bounds(cx, window, "settings-scroll"));
            cx.update_window(window, |_, window, _| window.remove_window())
                .unwrap();
            // Give each repetition a real change to save.
            let mut settings = harness.state.settings().unwrap();
            settings.learning_language = "en".into();
            commands::models::update_settings(&harness.state, settings).unwrap();
            harness.update(cx, |root, _, cx| {
                let key = root
                    .editors
                    .read(cx)
                    .key_for("settings", "default")
                    .unwrap();
                root.editors.update(cx, |registry, cx| {
                    registry.refresh(&key, cx);
                });
            });
            harness.wait(cx, "settings reset", |root, app| {
                !root.editors.read(app).pending()
            });
        }
    }
    harness.close(cx);
}

#[gpui_kit::test]
fn completed_imports_preserve_row_bounds(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    for language in ["en", "ja"] {
        locale(&harness, language, cx);
        for width in [480., 1000.] {
            let workspace = harness.update(cx, |root, window, cx| {
                let workspace = cx.new(|cx| import::ImportWorkspace::new(root.session.clone(), cx));
                let dialog = import::open(root.session.clone(), workspace.clone(), window, cx);
                root.modals.update(cx, |modals, cx| {
                    modals.open_primary(modals::ActiveModal::Import(dialog), window, cx);
                });
                workspace
            });
            cx.simulate_window_resize(harness.window, size(px(width), px(1000.)));
            harness.wait(cx, "import workspace ready", |_, app| {
                workspace.read(app).view().ready
            });
            let paths: Vec<_> = ["one", "two"]
                .iter()
                .map(|name| {
                    let path = harness
                        .root
                        .path()
                        .join(format!("{language}-{width}-{name}.mp4"));
                    std::fs::write(&path, b"import fixture; never decoded").unwrap();
                    path.to_string_lossy().into_owned()
                })
                .collect();
            cx.update(|app| {
                workspace.update(app, |workspace, cx| {
                    workspace.clear(cx);
                    workspace.add(paths, false, cx);
                })
            });
            harness.wait(cx, "reviewable files", |_, app| {
                let view = workspace.read(app).view();
                view.rows.len() == 2
                    && view
                        .rows
                        .iter()
                        .all(|row| row.status == import::Status::Ready)
            });
            let row_ids: Vec<_> = cx.read(|app| {
                workspace
                    .read(app)
                    .view()
                    .rows
                    .iter()
                    .map(|row| row.id)
                    .collect()
            });
            let measure = |cx: &mut TestAppContext| {
                cx.update_window(harness.window, |_, window, app| {
                    window.render_frame(app);
                    row_ids
                        .iter()
                        .map(|id| window.find(("import-row", *id as usize)).bounds())
                        .collect::<Vec<_>>()
                })
                .unwrap()
            };
            let before = measure(cx);
            cx.update(|app| workspace.update(app, |workspace, cx| workspace.submit(cx)));
            harness.wait(cx, "imported files", |_, app| {
                workspace
                    .read(app)
                    .view()
                    .rows
                    .iter()
                    .all(|row| row.status == import::Status::Imported)
            });
            assert_eq!(
                before,
                measure(cx),
                "completed rows moved: {language}, {width}"
            );
            cx.update_window(harness.window, |_, window, app| {
                assert!(modals::request_close(window, app));
            })
            .unwrap();
            harness.wait(cx, "import modal closed", |root, app| {
                !root.modals.read(app).is_open()
            });
        }
    }
    harness.close(cx);
}

#[gpui_kit::test]
fn settings_model_search_is_independent_of_the_selected_model(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let (window, settings) = open_settings(&harness, 1280., cx);
    cx.simulate_window_resize(window, size(px(1280.), px(1450.)));
    cx.update_window(window, |_, window, app| {
        window.render_frame(app);
        window.click("settings-tab-ai", app);
        window.render_frame(app);
        window.click("vertex-recommended-models", app);
        window.render_frame(app);
        window.click("model-choice-transcription-thinkingMode-budget", app);
        window.render_frame(app);
        window.click("settings-model:transcription:thinkingBudget", app);
        window.press("ctrl-a", app);
        window.input("-", app);
    })
    .unwrap();
    let seed = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, app| {
            settings.update(app, |view, cx| {
                view.seed_catalogue_for_test(
                    (0..15)
                        .map(|index| surtitle_ai::DiscoveredModel {
                            id: format!("gemini-4-model-{index}"),
                            display_name: format!("Fixture name {index}"),
                            launch_stage: None,
                            version: None,
                        })
                        .collect(),
                    window,
                    cx,
                );
            });
        })
        .unwrap();
    };
    seed(cx);
    harness.wait_window(cx, window, "model candidates", |window| {
        window.try_find("model-discovery-dismiss").is_some()
    });
    let before = harness.raw_settings(cx, "aiModels");
    let inputs = harness.raw_settings(cx, "modelInputs");
    cx.update_window(window, |_, window, app| {
        assert_eq!(
            window.find("settings-model:transcription:modelId").value(),
            Some("gemini-3.5-transcribe")
        );
        assert!(window.try_find(("model-candidate", 11usize)).is_some());
        assert!(window.try_find(("model-candidate", 12usize)).is_none());
        window.click("model-candidate-search", app);
        window.input("NaMe ", app);
        window.render_frame(app);
        window.input("14", app);
        window.render_frame(app);
        assert_eq!(window.find("model-candidate-search").focused(), Some(true));
        assert_eq!(
            window.find(("model-candidate", 0usize)).label(),
            Some("gemini-4-model-14")
        );
        assert!(window.try_find(("model-candidate", 1usize)).is_none());
    })
    .unwrap();
    assert_eq!(harness.raw_settings(cx, "aiModels"), before);
    assert_eq!(harness.raw_settings(cx, "modelInputs"), inputs);
    cx.update_window(window, |_, window, app| {
        window.press("ctrl-a", app);
        window.input("MODEL-13", app);
        window.render_frame(app);
        window.click(("model-candidate", 0usize), app);
        window.render_frame(app);
        assert_eq!(
            window.find("settings-model:transcription:modelId").value(),
            Some("gemini-4-model-13")
        );
        assert!(
            window
                .try_find("settings-model:transcription:thinkingBudget")
                .is_none()
        );
        let notice = window.find("settings-notice");
        assert!(notice.visible());
        assert!(
            notice
                .label()
                .unwrap()
                .contains("cleared the thinking token budget")
        );
        window.click("model-discovery-dismiss", app);
        window.render_frame(app);
        assert!(window.try_find("model-candidate-search").is_none());
    })
    .unwrap();
    seed(cx);
    harness.wait_window(cx, window, "fresh search", |window| {
        window
            .try_find("model-candidate-search")
            .is_some_and(|s| s.value() == Some(""))
            && window.try_find(("model-candidate", 11usize)).is_some()
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn settings_model_candidates_survive_autosave_and_clear_on_connection_change(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let (window, settings_view) = open_settings(&harness, 1280., cx);
    let seed_candidates = |cx: &mut TestAppContext| {
        cx.update_window(window, |_, window, app| {
            settings_view.update(app, |view, cx| {
                view.seed_catalogue_for_test(
                    vec![surtitle_ai::DiscoveredModel {
                        id: "gemini-3.5-transcribe".into(),
                        display_name: "Offline fixture model".into(),
                        launch_stage: None,
                        version: None,
                    }],
                    window,
                    cx,
                );
            });
        })
        .unwrap();
    };

    harness.wait_window(cx, window, "settings AI tab", |window| {
        window
            .try_find("settings-tab-ai")
            .is_some_and(|node| node.visible())
    });
    cx.update_window(window, |_, window, app| {
        window.click("settings-tab-ai", app);
        window.render_frame(app);
    })
    .unwrap();

    let before_generation = cx.read(|app| {
        harness
            .view
            .read(app)
            .session
            .read(app)
            .snapshot
            .as_ref()
            .unwrap()
            .settings
            .ai_configuration_generation
    });
    seed_candidates(cx);
    harness.wait_window(cx, window, "Vertex AI candidates visible", |window| {
        window
            .try_find("model-discovery-dismiss")
            .is_some_and(|node| node.visible())
    });

    cx.update_window(window, |_, window, app| {
        window.click("vertex-recommended-models", app);
    })
    .unwrap();
    harness.update(cx, |root, _, cx| {
        if let Some(key) = root.editors.read(cx).key_for("settings", "default") {
            root.editors
                .update(cx, |registry, cx| registry.blur(&key, cx));
        }
    });
    harness.wait(
        cx,
        "model autosave updates AI configuration generation",
        |root, app| {
            !root.editors.read(app).pending()
                && root
                    .session
                    .read(app)
                    .snapshot
                    .as_ref()
                    .is_some_and(|snapshot| {
                        snapshot.settings.ai_configuration_generation > before_generation
                    })
        },
    );
    cx.update_window(window, |_, window, app| {
        window.render_frame(app);
        assert!(
            window
                .try_find("model-discovery-dismiss")
                .is_some_and(|node| node.visible()),
            "model candidates must remain visible after model autosave completes"
        );
    })
    .unwrap();

    crate::application::ai::fixtures::configure_offline_translation(&harness.state).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx));
    });
    harness.wait_window(
        cx,
        window,
        "Vertex AI credential change clears candidates",
        |window| window.try_find("model-discovery-dismiss").is_none(),
    );

    seed_candidates(cx);
    harness.wait_window(
        cx,
        window,
        "models discovered with the new credential",
        |window| {
            window
                .try_find("model-discovery-dismiss")
                .is_some_and(|node| node.visible())
        },
    );
    cx.update_window(window, |_, window, app| {
        window.click("settings-vertexLocation", app);
        window.press("ctrl-a", app);
        window.input("us-central1", app);
        window.press("tab", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        window,
        "Vertex AI location change clears candidates",
        |window| window.try_find("model-discovery-dismiss").is_none(),
    );
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    harness.close(cx);
}
