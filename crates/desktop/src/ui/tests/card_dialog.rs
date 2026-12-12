// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use gpui_kit::{
    component::{WindowExt, input::AnyInputState},
    test::TestInput,
};

#[gpui_kit::test]
fn recovery_discard_confirms_above_the_draft_and_escape_preserves_it(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let draft = commands::ui_drafts::save_ui_draft(
        &harness.state,
        surtitle_core::workspace::SaveUiDraft {
            kind: "settings".into(),
            entity_id: "default".into(),
            expected_revision: 0,
            fields: [("retentionInput".into(), "89.".into())].into(),
        },
    )
    .unwrap();
    let saved = || {
        commands::ui_drafts::get_ui_draft(
            &harness.state,
            draft.kind.clone(),
            draft.entity_id.clone(),
        )
        .unwrap()
    };
    harness.update(cx, |root, window, cx| root.open_recovery(window, cx));
    harness.wait_window(cx, harness.window, "recovery draft loaded", |window| {
        window
            .try_find("recovery-discard")
            .is_some_and(|action| action.visible())
    });
    for accept in [false, true] {
        cx.update_window(harness.window, |_, window, app| {
            window.click("recovery-discard", app);
        })
        .unwrap();
        harness.wait_window(
            cx,
            harness.window,
            "discard confirmation above draft",
            |window| {
                window
                    .try_find("confirm-discard-draft")
                    .is_some_and(|action| action.visible())
            },
        );
        cx.update_window(harness.window, |_, window, app| {
            if accept {
                window.click("confirm-discard-draft", app);
            } else {
                window.press("escape", app);
            }
        })
        .unwrap();
        harness.wait_window(
            cx,
            harness.window,
            "discard confirmation closed",
            |window| {
                window.try_find("confirm-discard-draft").is_none()
                    && window.try_find("recovery-close").is_some()
            },
        );
        if !accept {
            assert_eq!(saved().unwrap().revision, draft.revision);
        }
    }
    harness.wait(cx, "confirmed draft discarded", |_, _| saved().is_none());
    harness.wait_window(cx, harness.window, "draft discard announced", |window| {
        window.try_find_by_label("Draft discarded").is_some()
            && window
                .try_find("recovery-result")
                .is_some_and(|result| result.visible())
            && window.try_find(("notification-live", 0_usize)).is_none()
    });
    cx.executor().advance_clock(Duration::from_secs(10));
    cx.update_window(harness.window, |_, window, app| {
        window.click("recovery-close", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "draft result in the title bar",
        |window| {
            window.try_find("recovery-close").is_none()
                && window.try_find("notifications").is_some_and(|button| {
                    button
                        .label()
                        .is_some_and(|text| text.ends_with("Draft discarded"))
                })
                && window.try_find("notification-history").is_none()
        },
    );
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    harness.close(cx);
}

#[gpui_kit::test]
fn card_dialog_escape_closes_without_a_click_and_from_its_editing_field(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness.route(cx, "cards");
    for edited in [false, true] {
        cx.update_window(harness.window, |_, window, app| {
            window.click(("edit-card", 0usize), app);
        })
        .unwrap();
        harness.wait_window(cx, harness.window, "card editor modal loaded", |window| {
            window
                .try_find_by_label("Phrase")
                .is_some_and(|field| field.value() == Some("at home"))
        });
        assert_eq!(cx.read(|app| app.windows().len()), 1);
        assert!(cx.read(|app| harness.view.read(app).session.read(app).modal_open));
        cx.update_window(harness.window, |_, window, app| {
            if edited {
                let field = window.find_by_label("Phrase");
                let input_id = field
                    .path()
                    .iter()
                    .find(|id| {
                        matches!(id, gpui::ElementId::NamedInteger(name, _) if name.as_ref() == "input")
                    })
                    .unwrap()
                    .clone();
                window.within(input_id).click("input-state", app);
                let Some(AnyInputState::Textarea(textarea)) = window.focused_input(app) else {
                    panic!("Phrase textarea must own input focus");
                };
                // IME composition owns the first Escape; the modal must stay open.
                TestInput::new(
                    gpui_kit::ElementInputHandler::new(field.bounds(), textarea.clone()),
                    window,
                )
                .compose_text(None, "にほん", Some(0..3), app);
                window.press("escape", app);
            } else {
                window.press("escape", app);
            }
        })
        .unwrap();
        if edited {
            cx.run_until_parked();
            cx.update_window(harness.window, |_, window, app| {
                window.render_frame(app);
                assert!(
                    window.try_find("card-form").is_some(),
                    "IME composition must block Escape from closing ModalHost"
                );
                assert!(harness.view.read(app).session.read(app).modal_open);
                window.press("ctrl-a", app);
                window.input("saved from Escape", app);
                window.press("escape", app);
            })
            .unwrap();
        }
        harness.wait_window(
            cx,
            harness.window,
            "Escape closes in-window card editor modal",
            |window| window.try_find("card-form").is_none(),
        );
        assert_eq!(cx.read(|app| app.windows().len()), 1);
        assert!(!cx.read(|app| harness.view.read(app).session.read(app).modal_open));
    }
    harness.wait(cx, "Escape retains the card edit", |_, _| {
        commands::cards::get_card_edit_state(&harness.state, "ui-card".into())
            .is_ok_and(|state| state.card.term == "saved from Escape")
    });
    harness.close(cx);
}

#[gpui_kit::test]
fn playback_settings_escape_preserves_menu_priority_and_closes_the_owned_dialog(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    cx.update_window(harness.window, |_, window, app| {
        window.click(("study", 0usize), app)
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "playback settings trigger", |window| {
        window
            .try_find("playback-settings")
            .is_some_and(|button| button.visible())
    });
    harness.update(cx, |root, _, cx| {
        if let Some(study) = &root.study {
            study.update(cx, |study, cx| study.mark_load_succeeded_for_test(cx));
        }
        root.session.update(cx, |session, cx| {
            session.player.ready = true;
            session.player.media_id = Some("ui-media".into());
            session.player.tracks = vec![crate::player::Track {
                id: 1,
                kind: "audio".into(),
                title: "Main".into(),
                language: Some("en".into()),
                selected: true,
                ff_index: Some(0),
                external: false,
            }];
            cx.notify();
        });
    });
    for nested_menu in [true, false] {
        cx.update_window(harness.window, |_, window, app| {
            window.click("playback-settings", app)
        })
        .unwrap();
        harness.wait_window(cx, harness.window, "playback settings popover", |window| {
            window
                .try_find("caption-gap-mode")
                .is_some_and(|node| node.visible())
        });
        assert_eq!(
            cx.read(|app| app.windows().len()),
            1,
            "playback settings opens as an in-window popover"
        );
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let gap_mode = window.find("caption-gap-mode");
            assert!(gap_mode.visible());
            let bounds = gap_mode.bounds();
            let footprint = harness
                .view
                .read(app)
                .study
                .as_ref()
                .unwrap()
                .read(app)
                .settings_footprint_for_test()
                .expect("the playback settings popover must occlude the native video");
            let as_f64 = |value: gpui_kit::Pixels| f64::from(f32::from(value));
            assert!(
                footprint.x <= as_f64(bounds.left())
                    && footprint.y <= as_f64(bounds.top())
                    && (footprint.x + footprint.width) >= as_f64(bounds.right())
                    && (footprint.y + footprint.height) >= as_f64(bounds.bottom()),
                "native occlusion {footprint:?} should contain playback control {bounds:?}"
            );
            if nested_menu {
                window.click("playback-track-audio", app);
                assert!(
                    !window
                        .find_all_by_role(gpui_kit::accesskit::Role::Menu)
                        .is_empty()
                );
                window.press("escape", app);
            }
        })
        .unwrap();
        if nested_menu {
            cx.run_until_parked();
            cx.update_window(harness.window, |_, window, app| {
                window.render_frame(app);
                assert!(
                    window
                        .find_all_by_role(gpui_kit::accesskit::Role::Menu)
                        .is_empty()
                );
                assert!(
                    window
                        .try_find("caption-gap-mode")
                        .is_some_and(|node| node.visible()),
                    "first Escape dismisses only the nested menu"
                );
            })
            .unwrap();
        }
        cx.update_window(harness.window, |_, window, app| window.press("escape", app))
            .unwrap();
        harness.wait_window(
            cx,
            harness.window,
            "Escape closes playback settings popover",
            |window| window.try_find("caption-gap-mode").is_none(),
        );
        harness.update(cx, |root, _, app| {
            assert!(
                root.study
                    .as_ref()
                    .unwrap()
                    .read(app)
                    .settings_footprint_for_test()
                    .is_none(),
                "dismissing playback settings restores the native video region"
            );
        });
    }
    harness.close(cx);
}

#[gpui_kit::test]
fn card_textareas_navigate_with_tab_without_changing_ime_or_multiline_input(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    harness.route(cx, "cards");
    cx.update_window(harness.window, |_, window, app| {
        window.click(("edit-card", 0usize), app)
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "loaded meaning", |window| {
        window
            .try_find_by_label("Meaning")
            .is_some_and(|field| field.value() == Some("くつろいで"))
    });
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    cx.update_window(harness.window, |_, window, app| {
        let field = window.find_by_label("Meaning");
        let input_id = field.path().iter().find(|id| matches!(id, gpui::ElementId::NamedInteger(name, _) if name.as_ref() == "input")).unwrap().clone();
        window.within(input_id).click("input-state", app);
        window.press("ctrl-a", app);
        let Some(AnyInputState::Textarea(input)) = window.focused_input(app) else { panic!("actual meaning textarea must own input focus") };
        TestInput::new(gpui_kit::ElementInputHandler::new(field.bounds(), input.clone()), window)
            .compose_text(None, "にほんご", Some(0..4), app);
        // Simulate the text protocol only; this is not native IME evidence.
        TestInput::new(gpui_kit::ElementInputHandler::new(field.bounds(), input.clone()), window)
            .commit_text("日本語", app);
        window.press("tab", app);
        assert_eq!(window.find_by_label("Meaning").value(), Some("日本語"), "Tab must not insert indentation into a form value");
        assert_eq!(window.find_by_label("Example").focused(), Some(true));
        window.press("shift-tab", app);
        assert_eq!(window.find_by_label("Meaning").focused(), Some(true));
        window.press("shift-tab", app);
        assert_eq!(window.find_by_label("Phrase").focused(), Some(true));
        window.press("tab", app);
        assert_eq!(window.find_by_label("Meaning").focused(), Some(true));

        // Tab delivered during preedit must neither indent nor blur composition.
        window.press("ctrl-a", app);
        let mut ime = TestInput::new(gpui_kit::ElementInputHandler::new(field.bounds(), input.clone()), window);
        ime.compose_text(None, "にほんご", Some(0..4), app);
        window.press("tab", app);
        assert_eq!(window.find_by_label("Meaning").focused(), Some(true));
        assert_eq!(window.find_by_label("Meaning").value(), Some("にほんご"));
        let mut ime = TestInput::new(gpui_kit::ElementInputHandler::new(field.bounds(), input), window);
        assert_eq!(ime.marked_text_range(app), Some(0..4));
        ime.commit_text("日本語", app);
        window.press("enter", app);
        window.input("second line", app);
        window.press("tab", app);
        assert_eq!(window.find_by_label("Example").focused(), Some(true));
        assert_eq!(window.find_by_label("Meaning").value(), Some("日本語\nsecond line"));
    }).unwrap();
    harness.wait(
        cx,
        "multiline meaning is durable without Tab whitespace",
        |_, _| {
            commands::cards::get_card_edit_state(&harness.state, "ui-card".into())
                .unwrap()
                .card
                .meaning
                == "日本語\nsecond line"
        },
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn card_dialog_keeps_unfinished_input_and_editor_owner_across_close_and_reopen(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    harness.route(cx, "cards");
    cx.update_window(harness.window, |_, window, app| {
        window.click(("edit-card", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "loaded phrase editor", |window| {
        window
            .try_find_by_label("Phrase")
            .is_some_and(|field| field.value() == Some("at home"))
    });
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    let owner = cx.read(|app| {
        harness
            .view
            .read(app)
            .editors
            .read(app)
            .key_for("card", "ui-card")
            .unwrap()
    });
    let lock =
        rusqlite::Connection::open(harness.root.path().join("data-v1/workspace.sqlite")).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    let raw = "   "; // Invalid canonical term, but meaningful unfinished input.
    cx.update_window(harness.window, |_, window, app| {
        let input = window.find_by_label("Phrase").path().iter()
            .find(|id| matches!(id, gpui::ElementId::NamedInteger(name, _) if name.as_ref() == "input"))
            .unwrap().clone();
        window.within(input).click("input-state", app);
        window.press("ctrl-a", app);
        window.input(raw, app);
    }).unwrap();
    cx.run_until_parked();
    harness.wait(
        cx,
        "unfinished phrase reaches its existing editor",
        |root, app| {
            root.editors
                .read(app)
                .view(&owner)
                .is_some_and(|editor| editor.fields.get("term").is_some_and(|term| term == raw))
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("close-card", app)
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "card modal closed", |window| {
        window.try_find("card-form").is_none()
    });
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    assert!(!cx.read(|app| harness.view.read(app).session.read(app).modal_open));
    harness.route(cx, "library");
    lock.execute_batch("ROLLBACK").unwrap();
    harness.wait(cx, "closed dialog input is durable", |root, app| {
        !root.editors.read(app).pending()
            && commands::ui_drafts::get_ui_draft(&harness.state, "card".into(), "ui-card".into())
                .unwrap()
                .is_some_and(|draft| draft.fields.get("term").is_some_and(|term| term == raw))
    });
    harness.route(cx, "cards");
    cx.update_window(harness.window, |_, window, app| {
        window.click(("edit-card", 0usize), app)
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "exact unfinished phrase restored",
        |window| {
            window
                .try_find_by_label("Phrase")
                .is_some_and(|field| field.value() == Some(raw))
        },
    );
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    assert_eq!(
        cx.read(|app| harness
            .view
            .read(app)
            .editors
            .read(app)
            .key_for("card", "ui-card")),
        Some(owner)
    );
    assert_eq!(
        commands::cards::get_card_edit_state(&harness.state, "ui-card".into())
            .unwrap()
            .card
            .term,
        "at home"
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn card_dialog_clean_delete_closes_without_error_and_suspend_updates_label(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    harness.route(cx, "cards");
    cx.update_window(harness.window, |_, window, app| {
        window.click(("edit-card", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "card editor ready", |window| {
        window.try_find("suspend-card").is_some_and(|btn| {
            btn.disabled() != Some(true) && btn.label() == Some("Suspend review")
        })
    });
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    cx.update_window(harness.window, |_, window, app| {
        window.click("suspend-card", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "suspend label flips to Resume review",
        |window| {
            window
                .try_find("suspend-card")
                .is_some_and(|btn| btn.label() == Some("Resume review"))
        },
    );

    cx.update_window(harness.window, |_, window, app| {
        window.click("delete-card", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "delete ConfirmModal opened", |window| {
        window.try_find("cancel-delete-card").is_some()
            && window.try_find("confirm-delete-card").is_some()
    });
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    cx.update_window(harness.window, |_, window, app| {
        window.click("cancel-delete-card", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "cancelling delete ConfirmModal keeps CardForm open",
        |window| window.try_find("confirm-delete-card").is_none(),
    );
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    assert!(
        cx.update_window(harness.window, |_, window, _| window
            .try_find("card-form")
            .is_some())
            .unwrap()
    );
    assert_eq!(
        cx.read(|app| harness
            .view
            .read(app)
            .cards
            .read(app)
            .error()
            .map(str::to_owned)),
        None
    );

    cx.update_window(harness.window, |_, window, app| {
        window.click("delete-card", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "second delete ConfirmModal", |window| {
        window.try_find("confirm-delete-card").is_some()
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("confirm-delete-card", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "confirmed delete closes card modal",
        |window| window.try_find("card-form").is_none(),
    );
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    assert!(!cx.read(|app| harness.view.read(app).session.read(app).modal_open));
    assert_eq!(
        cx.read(|app| harness
            .view
            .read(app)
            .cards
            .read(app)
            .error()
            .map(str::to_owned)),
        None
    );
    assert!(
        commands::ai::get_app_snapshot(&harness.state)
            .unwrap()
            .cards
            .is_empty()
    );
    harness.close(cx);
}
