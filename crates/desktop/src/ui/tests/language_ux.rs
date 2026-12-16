// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use gpui_kit::{
    component::{WindowExt, input::AnyInputState},
    test::TestInput,
};

fn advance(harness: &Harness, cx: &mut TestAppContext, millis: u64) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.update_window(harness.window, |_, window, app| window.render_frame(app))
        .unwrap();
}

fn open_study(harness: &Harness, cx: &mut TestAppContext) {
    cx.update_window(harness.window, |_, window, app| {
        window.click(("study", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "study transcript ready", |window| {
        window
            .try_find("subtitle-search")
            .is_some_and(|node| node.visible())
    });
    harness.drain_callbacks(cx);
}

fn textarea_value(input: &AnyInputState, app: &gpui_kit::App) -> String {
    match input {
        AnyInputState::Input(state) => state.read(app).value().to_string(),
        AnyInputState::Textarea(state) => state.read(app).value().to_string(),
        _ => String::new(),
    }
}

fn with_focused_test_input<R>(
    window: &mut Window,
    bounds: Bounds<gpui_kit::Pixels>,
    app: &mut gpui_kit::App,
    run: impl FnOnce(&mut TestInput<'_>, &mut gpui_kit::App) -> R,
) -> R {
    match window.focused_input(app).expect("expected focused input") {
        AnyInputState::Input(state) => {
            let mut ime = TestInput::new(gpui_kit::ElementInputHandler::new(bounds, state), window);
            run(&mut ime, app)
        }
        AnyInputState::Textarea(state) => {
            let mut ime = TestInput::new(gpui_kit::ElementInputHandler::new(bounds, state), window);
            run(&mut ime, app)
        }
        _ => panic!("unexpected focused input type"),
    }
}

fn input_entity_id(window: &Window, label: &'static str) -> gpui_kit::ElementId {
    window
        .find_by_label(label)
        .path()
        .iter()
        .find(|element_id| {
            matches!(
                element_id,
                gpui_kit::ElementId::NamedInteger(name, _) if name.as_ref() == "input"
            )
        })
        .expect("expected Textarea parent NamedInteger(\"input\", _) id")
        .clone()
}

fn is_textarea_focused(window: &mut Window, label: &'static str) -> bool {
    if window.find_by_label(label).focused() == Some(true) {
        return true;
    }
    let input_id = input_entity_id(window, label);
    window
        .within(input_id)
        .try_find("input-state")
        .and_then(|node| node.focused())
        == Some(true)
}

#[gpui_kit::test]
fn study_shortcuts_and_non_fullscreen_escape_respect_ime_and_companion_toggle(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    open_study(&harness, cx);

    // 1. Focus subtitle-search and verify Escape during IME composition keeps search focus.
    cx.update_window(harness.window, |_, window, app| {
        window.click("subtitle-search", app);
        let bounds = window.find("subtitle-search").bounds();
        with_focused_test_input(window, bounds, app, |ime, app| {
            ime.compose_text(None, "にほん", Some(0..3), app);
            assert_eq!(ime.marked_text_range(app), Some(0..3));
        });
        window.press("escape", app);
        assert_eq!(
            window.find("subtitle-search").focused(),
            Some(true),
            "Escape during IME preedit must not exit subtitle-search"
        );
        window.press("ctrl-a", app);
        window.press("backspace", app);
        with_focused_test_input(window, bounds, app, |ime, app| {
            assert_eq!(ime.marked_text_range(app), None);
        });
    })
    .unwrap();

    cx.update_window(harness.window, |_, window, app| {
        assert_eq!(window.find("subtitle-search").focused(), Some(true));
        window.press("escape", app);
        window.render_frame(app);
        assert_ne!(
            window.find("subtitle-search").focused(),
            Some(true),
            "Escape outside IME preedit must return focus to StudyView surface"
        );
    })
    .unwrap();

    // 2. Press 't' on StudyView surface to toggle translation visibility.
    cx.update_window(harness.window, |_, window, app| {
        assert!(
            window
                .try_find("caption-translation-text")
                .is_none_or(|node| !node.visible())
        );
        window.press("t", app);
    })
    .unwrap();
    advance(&harness, cx, 320);
    cx.update_window(harness.window, |_, window, app| {
        assert!(
            window
                .try_find("caption-translation-text")
                .is_some_and(|node| node.visible()),
            "'t' shortcut must toggle subtitle translation visible"
        );
        window.press("m", app);
    })
    .unwrap();
    advance(&harness, cx, 320);
    cx.update_window(harness.window, |_, window, app| {
        assert!(
            window
                .try_find("study-page-meaning")
                .is_some_and(|node| node.visible()),
            "'m' shortcut must open Meaning panel"
        );
        window.click("close-study-companion", app);
    })
    .unwrap();
    advance(&harness, cx, 320);
    cx.update_window(harness.window, |_, window, app| {
        assert!(window.try_find("study-page-meaning").is_none());
        window.press("m", app);
    })
    .unwrap();
    advance(&harness, cx, 320);
    cx.update_window(harness.window, |_, window, app| {
        assert!(
            window
                .try_find("study-page-meaning")
                .is_some_and(|node| node.visible()),
            "'m' shortcut must reopen Meaning even when companion was closed"
        );
        window.press("s", app);
    })
    .unwrap();

    harness.wait_window(cx, harness.window, "saved candidate feedback", |window| {
        window.find("save-meaning-phrase").label() == Some("Saved")
    });
    cx.update_window(harness.window, |_, window, app| {
        window.press("s", app);
    })
    .unwrap();
    harness.drain_callbacks(cx);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(window.find("save-meaning-phrase").label(), Some("Saved"));
        assert!(window.try_find("undo-save-candidate").is_none());
        window.click("save-meaning-phrase", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "undo after repeated S", |window| {
        window
            .try_find("undo-save-candidate")
            .is_some_and(|node| node.visible())
    });
    let db = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    assert_eq!(db.study_candidates().unwrap().len(), 1);
    assert_eq!(db.list_cards().unwrap().len(), 1);
    cx.update_window(harness.window, |_, window, app| {
        window.click("undo-save-candidate", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "candidate capture undone", |window| {
        window.try_find("undo-save-candidate").is_none()
            && window.find("save-meaning-phrase").label() == Some("Save as candidate")
    });
    assert!(db.study_candidates().unwrap().is_empty());
    harness.close(cx);
}

#[gpui_kit::test]
fn already_saved_caption_in_japanese_opens_notebook_without_offering_undo(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let db = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut settings = harness.state.settings().unwrap();
    settings.locale = "ja".into();
    commands::models::update_settings(&harness.state, settings).unwrap();
    harness.update(cx, |root, _, cx| {
        root.session.update(cx, |session, cx| session.refresh(cx))
    });
    harness.wait(cx, "Japanese interface", |root, app| {
        root.session.read(app).text("ja", "en") == "ja"
    });
    open_study(&harness, cx);
    // Another capture wins before Study receives the next notebook snapshot.
    db.capture_candidate(&db.list_segments("ui-media").unwrap(), None)
        .unwrap();
    let before = cx
        .update_window(harness.window, |_, window, app| {
            assert_eq!(window.find("save-phrase").label(), Some("候補に残す"));
            let before = window.find("save-phrase").bounds();
            window.click("save-phrase", app);
            before
        })
        .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "existing candidate in Japanese",
        |window| window.find("save-phrase").label() == Some("保存済み"),
    );
    cx.update_window(harness.window, |_, window, app| {
        assert_eq!(window.find("save-phrase").bounds(), before);
        window.click("save-phrase", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "existing candidate actions", |window| {
        window
            .try_find("open-candidate-notebook")
            .is_some_and(|button| button.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        assert!(window.try_find("undo-save-candidate").is_none());
        window.click("open-candidate-notebook", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "notebook opened", |window| {
        window
            .try_find("notebook-candidates")
            .is_some_and(|button| button.visible())
    });
    assert_eq!(db.study_candidates().unwrap().len(), 1);
    harness.close(cx);
}

#[gpui_kit::test]
fn undo_preserves_candidate_edited_after_capture(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    open_study(&harness, cx);
    cx.update_window(harness.window, |_, window, app| {
        window.click("save-phrase", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "caption saved", |window| {
        window.find("save-phrase").label() == Some("Saved")
    });
    harness.wait(cx, "notebook reflects capture", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.candidates.len() == 1)
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("save-phrase", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "undo available", |window| {
        window
            .try_find("undo-save-candidate")
            .is_some_and(|button| button.visible())
    });
    let db = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut draft = db.study_candidates().unwrap().remove(0).draft;
    draft
        .fields
        .insert("meaning".into(), "Edited in notebook".into());
    let edited = db
        .save_editor_draft(&surtitle_core::SaveEditorDraft {
            id: draft.id,
            media_id: draft.media_id,
            kind: draft.kind,
            source_key: draft.source_key,
            expected_version: draft.version,
            fields: draft.fields,
            source_cues: draft.source_cues,
        })
        .unwrap()
        .draft;
    cx.update_window(harness.window, |_, window, app| {
        assert!(window.try_find("study-error-banner").is_none());
        window.click("undo-save-candidate", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "stale undo reported", |window| {
        window
            .find("notifications")
            .label()
            .is_some_and(|label| label.contains("Error"))
            && window.try_find("study-error-banner").is_none()
    });
    let retained = db.editor_draft(&edited.id).unwrap();
    assert_eq!(retained.version, edited.version);
    assert_eq!(retained.fields["meaning"], "Edited in notebook");
    harness.close(cx);
}

#[gpui_kit::test]
fn transcript_drag_preserves_selection_cue_save_opens_directly_and_shift_click_selects_range(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let template = commands::subtitles::list_segments(&harness.state, "ui-media".into())
        .unwrap()
        .remove(0);
    let cues: Vec<SubtitleSegment> = [
        ("c1", "First transcript line.", 0, 900),
        ("c2", "Second transcript line.", 1000, 1900),
        ("c3", "Third transcript line.", 2000, 2900),
    ]
    .into_iter()
    .map(|(id, text, start_ms, end_ms)| SubtitleSegment {
        id: id.into(),
        text: text.into(),
        start_ms,
        end_ms,
        ..template.clone()
    })
    .collect();
    Store::open(harness.root.path().join("data-v1/learning.sqlite"))
        .unwrap()
        .set_segments("ui-media", &cues)
        .unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Subtitles, Some("ui-media".into()));

    open_study(&harness, cx);
    harness.wait_window(cx, harness.window, "seeded cues rendered", |window| {
        window.try_find("cue-row-c1").is_some()
            && window.try_find("cue-row-c2").is_some()
            && window.try_find("cue-row-c3").is_some()
    });

    // 1. Shift+click on cue-select-c3 after selecting cue-select-c1 selects c1..=c3.
    cx.update_window(harness.window, |_, window, app| {
        window.click("cue-select-c1", app);
        window.click_with_modifiers("cue-select-c3", gpui_kit::Modifiers::shift(), app);
    })
    .unwrap();
    cx.run_until_parked();

    // Open cue-save-c1 while c1..=c3 are selected: should stay on Transcript & include all 3 cues.
    cx.update_window(harness.window, |_, window, app| {
        window.click("cue-save-c1", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "multi-cue candidate saved in Study",
        |window| {
            window.find("cue-save-c1").label() == Some("Saved")
                && window.find("save-phrase").label() == Some("Saved")
        },
    );
    let db = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let candidates = db.study_candidates().unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].draft.source_cues.len(), 3);
    assert!(candidates[0].draft.fields["example"].contains("First"));
    assert!(candidates[0].draft.fields["example"].contains("Third"));
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    cx.update_window(harness.window, |_, window, app| {
        window.click("save-phrase", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "saved range details", |window| {
        window
            .try_find("undo-save-candidate")
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        assert!(study_layout::shows_text(
            window,
            "saved-candidate-time",
            "0:00–0:02"
        ));
        assert!(study_layout::shows_text(
            window,
            "saved-candidate-term",
            "First transcript line. Second transcript line. Third transcript line.",
        ));
        window.press("escape", app);
        assert!(window.try_find("undo-save-candidate").is_none());
    })
    .unwrap();
    // 2. Drag across cue-accessible-text-c1 (>= 5 px): creates TextSelection and stays on Transcript.
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let bounds = window.find("cue-accessible-text-c1").bounds();
        window.drag(
            point(bounds.left() + px(2.), bounds.top() + px(12.)),
            point(bounds.left() + px(140.), bounds.top() + px(12.)),
            app,
        );
        window.render_frame(app);
        let selected = gpui_kit::base::TextSelection::selected_text(window, app);
        assert!(
            !selected.trim().is_empty(),
            "dragging across cue-scroll must create a TextSelection"
        );
    })
    .unwrap();
    advance(&harness, cx, 120);
    cx.update_window(harness.window, |_, window, app| {
        assert!(
            window
                .try_find("study-page-transcript")
                .is_some_and(|node| node.visible()),
            "dragging cue text must not switch companion tab to Meaning"
        );
        assert!(window.try_find("study-page-meaning").is_none());

        gpui_kit::base::TextSelection::clear(window, app);
        window.click("cue-scroll-c2", app);
    })
    .unwrap();
    advance(&harness, cx, 320);
    cx.update_window(harness.window, |_, window, _| {
        assert!(
            window
                .try_find("study-page-meaning")
                .is_some_and(|node| node.visible()),
            "plain click on cue-scroll must still open Meaning"
        );
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn source_form_focus_quick_fill_and_ctrl_enter_respects_ime(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let template = commands::subtitles::list_segments(&harness.state, "ui-media".into())
        .unwrap()
        .remove(0);
    let cues: Vec<SubtitleSegment> = [
        ("c1", "Make yourself at home.", 0, 900),
        ("c2", "Help yourself to tea.", 1000, 1900),
    ]
    .into_iter()
    .map(|(id, text, start_ms, end_ms)| SubtitleSegment {
        id: id.into(),
        text: text.into(),
        start_ms,
        end_ms,
        ..template.clone()
    })
    .collect();
    Store::open(harness.root.path().join("data-v1/learning.sqlite"))
        .unwrap()
        .set_segments("ui-media", &cues)
        .unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Subtitles, Some("ui-media".into()));

    open_study(&harness, cx);
    harness.wait_window(cx, harness.window, "seeded cues rendered", |window| {
        window.try_find("cue-row-c1").is_some() && window.try_find("cue-row-c2").is_some()
    });

    // 1. Open phrase SourceForm without preselection on c2 -> initial focus lands on source-term,
    // source-preview-audio is visible, and source-use-example fills term.
    // Existing unfinished phrase forms still support quick fill and accessible focus.
    harness.update(cx, |root, _, cx| {
        crate::ui::source_form::open_with_term(
            root.session.clone(),
            root.sources.clone(),
            "phrase",
            vec![cues[1].clone()],
            None,
            cx,
        )
        .unwrap();
    });
    harness.wait(cx, "SourceForm modal opened", |root, app| {
        app.windows().len() == 1 && root.modals.read(app).is_open()
    });
    harness.wait_window(
        cx,
        harness.window,
        "SourceForm ready with source-term",
        |window| {
            window
                .try_find("source-preview-audio")
                .is_some_and(|node| node.visible())
                && window
                    .try_find("save-source")
                    .is_some_and(|node| node.disabled() != Some(true))
                && window
                    .try_find_by_label("Word or phrase")
                    .is_some_and(|node| node.visible())
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(
            is_textarea_focused(window, "Word or phrase"),
            "SourceForm with empty term must focus source-term initially"
        );
    })
    .unwrap();

    // Expand window viewport cleanly so the scrolled "source-use-example" control is visible.
    cx.simulate_window_resize(harness.window, size(px(900.), px(980.)));

    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("source-use-example", app);
        window.render_frame(app);
        let focused = window
            .focused_input(app)
            .expect("source-use-example keeps focus on source-term");
        assert_eq!(textarea_value(&focused, app), "Help yourself to tea.");

        let bounds = window.find(("source-cue-accessible", 0usize)).bounds();
        window.drag(
            point(bounds.left() + px(2.), bounds.center().y),
            point(bounds.left() + px(80.), bounds.center().y),
            app,
        );
        window.render_frame(app);
        let cue_selected = gpui_kit::base::TextSelection::selected_text(window, app)
            .trim()
            .to_owned();
        assert!(
            !cue_selected.is_empty() && cue_selected.len() < "Help yourself to tea.".len(),
            "expected partial cue text selection in SourceForm, got {cue_selected:?}"
        );
        window.click("source-use-selection", app);
        window.render_frame(app);
        assert_eq!(
            window.find_by_label("Word or phrase").value(),
            Some(cue_selected.as_str())
        );
        window.click("close-source", app);
    })
    .unwrap();
    harness.wait(cx, "phrase SourceForm closed", |root, app| {
        app.windows().len() == 1 && !root.modals.read(app).is_open()
    });
    cx.simulate_window_resize(harness.window, size(px(1280.), px(980.)));

    // 2. Prefilled term (via text selection on c1) starts initial focus on source-meaning.
    let selected = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let bounds = window.find("caption-accessible-text").bounds();
            window.drag(
                point(bounds.left() + px(2.), bounds.center().y),
                point(bounds.left() + px(90.), bounds.center().y),
                app,
            );
            let selected = gpui_kit::base::TextSelection::selected_text(window, app)
                .trim()
                .to_owned();
            assert!(!selected.is_empty());
            window.click("save-phrase", app);
            selected
        })
        .unwrap();
    harness.wait_window(cx, harness.window, "partial selection saved", |window| {
        window.find("save-phrase").label() == Some("Saved")
    });
    cx.update_window(harness.window, |_, window, _| {
        assert_eq!(window.find("cue-save-c1").label(), Some("Saved"));
        assert_eq!(
            window.find("cue-save-c2").label(),
            Some("Save as candidate")
        );
    })
    .unwrap();
    let captured = Store::open(harness.root.path().join("data-v1/learning.sqlite"))
        .unwrap()
        .study_candidates()
        .unwrap()
        .remove(0);
    assert_eq!(captured.draft.fields["term"], selected);
    harness.update(cx, |root, _, cx| {
        crate::ui::source_form::open_saved(root.session.clone(), root.sources.clone(), captured, cx)
            .unwrap()
    });
    harness.wait(cx, "prefilled SourceForm opened", |root, app| {
        app.windows().len() == 1 && root.modals.read(app).is_open()
    });
    harness.wait_window(cx, harness.window, "prefilled SourceForm ready", |window| {
        window
            .try_find("save-source")
            .is_some_and(|node| node.disabled() != Some(true))
            && window
                .try_find_by_label("Meaning")
                .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(
            is_textarea_focused(window, "Meaning"),
            "SourceForm with prefilled term must focus source-meaning initially"
        );
        assert_eq!(
            window.find_by_label("Word or phrase").value(),
            Some(selected.as_str())
        );
        window.click("close-source", app);
    })
    .unwrap();
    harness.wait(cx, "second SourceForm closed", |root, app| {
        app.windows().len() == 1 && !root.modals.read(app).is_open()
    });

    // 3. Open subtitle SourceForm via cue-more-c1 -> "Edit subtitle": verify initial focus on
    // Subtitle, IME marked_text_range protection on Ctrl+Enter, and commit via Ctrl+Enter.
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("cue-more-c1", app);
        window.render_frame(app);
        window.press("down", app);
        window.press("enter", app);
    })
    .unwrap();
    harness.wait(cx, "subtitle SourceForm opened", |root, app| {
        app.windows().len() == 1 && root.modals.read(app).is_open()
    });
    harness.wait_window(cx, harness.window, "subtitle SourceForm ready", |window| {
        window
            .try_find("save-source")
            .is_some_and(|node| node.disabled() != Some(true))
            && window
                .try_find_by_label("Subtitle")
                .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(
            is_textarea_focused(window, "Subtitle"),
            "subtitle SourceForm must focus source-text initially"
        );
        window.input(" Updated", app);
        let bounds = window.find_by_label("Subtitle").bounds();
        with_focused_test_input(window, bounds, app, |ime, app| {
            ime.compose_text(None, "てすと", Some(0..3), app);
            assert!(ime.marked_text_range(app).is_some());
        });
        window.press("ctrl-enter", app);
        assert!(
            window.find("save-source").disabled() != Some(true),
            "Ctrl+Enter during IME composition must not save SourceForm"
        );
        with_focused_test_input(window, bounds, app, |ime, app| {
            assert!(
                ime.marked_text_range(app).is_some(),
                "Ctrl+Enter during IME composition must preserve marked_text_range"
            );
            ime.commit_text("", app);
            assert_eq!(ime.marked_text_range(app), None);
        });
    })
    .unwrap();
    assert_eq!(
        commands::subtitles::list_segments(&harness.state, "ui-media".into()).unwrap()[0].text,
        "Make yourself at home."
    );

    cx.update_window(harness.window, |_, window, app| {
        window.press("ctrl-enter", app);
    })
    .unwrap();
    harness.wait(
        cx,
        "clean subtitle SourceForm save closes modal",
        |root, app| app.windows().len() == 1 && !root.modals.read(app).is_open(),
    );
    let updated_c1 = commands::subtitles::list_segments(&harness.state, "ui-media".into())
        .unwrap()
        .into_iter()
        .find(|cue| cue.id == "c1")
        .expect("c1 subtitle exists");
    assert!(
        updated_c1.text != "Make yourself at home." && updated_c1.text.contains("Updated"),
        "expected updated c1 text, got {:?}",
        updated_c1.text
    );
    harness.close(cx);
}

#[gpui_kit::test]
fn notebook_moves_an_example_only_after_its_destination_is_chosen(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut source = store.card("ui-card").unwrap();
    source.id = "source-card".into();
    source.examples[0].id = "example-to-move".into();
    source.examples[0].capture_key = "test:example-to-move".into();
    source.examples[0].capture_key = "test:example-to-move".into();
    source.term = "Another headword".into();
    store.put_card(&source).unwrap();
    harness.state.changes.publish(ChangeDomain::Cards, None);
    harness.wait(cx, "two cards in notebook", |view, app| {
        view.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|s| s.cards.len() == 2)
    });
    harness.route(cx, "cards");
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click(("card-details", 0usize), app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "example move button", |window| {
        window
            .try_find(("example-move", 0usize))
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click(("example-move", 0usize), app);
        window.render_frame(app);
        assert!(window.find("move-example-new").visible());
        window.input("unmatched phrase", app);
        window.render_frame(app);
        assert!(window.try_find(("choose-card", 1usize)).is_none());
        window.press("ctrl-a", app);
        window.input("at home", app);
        window.render_frame(app);
        assert!(window.find(("choose-card", 1usize)).visible());
        assert_eq!(store.card("source-card").unwrap().examples.len(), 1);
        window.click(("choose-card", 1usize), app);
    })
    .unwrap();
    harness.wait(cx, "selected card acquired the example", |view, app| {
        view.session.read(app).snapshot.as_ref().is_some_and(|s| {
            s.cards
                .iter()
                .any(|c| c.id == "ui-card" && c.examples.len() == 2)
        })
    });
    assert!(store.card("source-card").unwrap().examples.is_empty());
    assert!(store.list_reviews().unwrap().is_empty());
    harness.close(cx);
}

#[gpui_kit::test]
fn review_and_cards_source_jumps_record_study_target(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let backend = cx.read(|app| harness.view.read(app).session.read(app).backend.clone());

    for review_mode in [false, true] {
        let session =
            cx.update(|app| app.new(|cx| super::super::session::Session::new(backend.clone(), cx)));
        let editors = cx.update(|app| {
            app.new(|cx| super::super::editors::EditorRegistry::new(backend.clone(), cx))
        });
        let (window, _) = open_test_window(cx, size(px(1280.), px(900.)), |window, app| {
            let s = session.clone();
            let e = editors.clone();
            let sources = harness.view.read(app).sources.clone();
            app.new(|cx| {
                super::super::cards::CardsView::new(s, e, sources, review_mode, window, cx)
            })
        });
        if review_mode {
            harness.wait_window(cx, window, "review-source visible", |window| {
                window
                    .try_find("review-source")
                    .is_some_and(|node| node.visible() && node.disabled() != Some(true))
            });
            cx.update_window(window, |_, window, app| window.click("review-source", app))
                .unwrap();
        } else {
            harness.wait_window(cx, window, "card-source visible", |window| {
                window
                    .try_find(("card-source", 0usize))
                    .is_some_and(|node| node.visible() && node.disabled() != Some(true))
            });
            cx.update_window(window, |_, window, app| {
                window.click(("card-source", 0usize), app)
            })
            .unwrap();
        }
        cx.run_until_parked();
        let target = cx.read(|app| session.read(app).pending_study_target.clone());
        assert_eq!(
            target,
            Some(super::super::session::StudyTarget {
                media_id: "ui-media".into(),
                cue_id: Some("ui-cue".into()),
                position_ms: Some(0),
            })
        );
        cx.update_window(window, |_, window, _| window.remove_window())
            .unwrap();
    }

    harness.close(cx);
}

#[gpui_kit::test]
fn review_intervals_undo_scope_card_audio_and_autoplay_setting(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);

    let fr_file = harness.root.path().join("french-fixture.mp4");
    let clip_file = harness.root.path().join("fr-clip.flac");
    std::fs::write(&fr_file, b"French media fixture").unwrap();
    std::fs::write(&clip_file, b"Audio clip fixture").unwrap();
    {
        let mut store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
        store
            .put_media(&Media {
                id: "ui-media-fr".into(),
                title: "French clip".into(),
                path: fr_file.to_string_lossy().into_owned(),
                kind: "video".into(),
                duration_ms: 2000,
                learning_language: "fr".into(),
                explanation_language: "ja".into(),
                created_at: surtitle_core::now(),
                last_position_ms: 0,
                audio_stream_index: None,
                subtitle_stream_index: None,
                segment_count: 1,
                card_count: 1,
                status: "ready".into(),
                error: None,
            })
            .unwrap();
        let fr_cue = SubtitleSegment {
            reading: None,
            timing_precision: "cue".into(),
            id: "fr-cue".into(),
            media_id: "ui-media-fr".into(),
            start_ms: 0,
            end_ms: 900,
            text: "Bonjour tout le monde.".into(),
            translation: Some("みなさんこんにちは。".into()),
            status: "confirmed".into(),
            review_issues: vec![],
        };
        store
            .set_segments("ui-media-fr", std::slice::from_ref(&fr_cue))
            .unwrap();
        store
            .put_card(&StudyCard {
                translation_example_id: Some("example-fr".into()),
                id: "card-fr".into(),
                examples: vec![surtitle_core::CardExample {
                    id: "example-fr".into(),
                    capture_key: "test:example-fr".into(),
                    saved_at: surtitle_core::now(),
                    media_id: "ui-media-fr".into(),
                    segment_id: fr_cue.id.clone(),
                    source_cues: vec![fr_cue.clone()],
                    translation: fr_cue.translation.clone(),
                    audio_path: Some(clip_file.to_string_lossy().into_owned()),
                    audio_clip_range: Some(surtitle_core::AudioClipRange {
                        start_ms: 0,
                        end_ms: 900,
                    }),
                    audio_stream_index: None,
                    source_title: "French clip".into(),
                    start_ms: 0,
                    end_ms: 900,
                }],
                last_reviewed_example_id: None,
                term: "bonjour".into(),
                meaning: "hello".into(),
                example: fr_cue.text,
                language: "fr".into(),
                due_at: "1999-01-01T00:00:00Z".into(),
                created_at: surtitle_core::now(),
                review_count: 0,
                suspended: false,
                translation: fr_cue.translation,
                explanation: None,
                memory: None,
                last_review: None,
            })
            .unwrap();
    }
    harness
        .state
        .changes
        .publish(ChangeDomain::Media, Some("ui-media-fr".into()));
    harness
        .state
        .changes
        .publish(ChangeDomain::Cards, Some("card-fr".into()));
    harness.wait(cx, "both cards and media synced", |view, app| {
        view.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snap| snap.cards.len() == 2 && snap.media.len() == 2)
    });

    // 1. Filter Phrases by media ("French clip") and verify card-form-audio in CardForm.
    harness.route(cx, "cards");
    harness.wait_window(
        cx,
        harness.window,
        "card-media dropdown visible",
        |window| {
            window
                .try_find("card-media")
                .is_some_and(|node| node.visible())
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("card-media", app);
        window.render_frame(app);
        window.press("down", app);
        window.press("down", app);
        window.press("enter", app);
        window.render_frame(app);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find(("edit-card", 1usize)).is_none());
        window.click(("edit-card", 0usize), app);
    })
    .unwrap();
    harness.wait(cx, "CardForm opened for audio-backed card", |root, app| {
        app.windows().len() == 1 && root.modals.read(app).is_open()
    });
    harness.wait_window(cx, harness.window, "card-form-audio visible", |window| {
        window
            .try_find("card-form-audio")
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("close-card", app)
    })
    .unwrap();
    harness.wait(cx, "CardForm closed", |root, app| {
        app.windows().len() == 1 && !root.modals.read(app).is_open()
    });

    // 2. Carry filtered scope from Cards into Review via cards-review.
    cx.update_window(harness.window, |_, window, app| {
        window.click("cards-review", app);
    })
    .unwrap();
    harness.wait_window(cx, harness.window, "scoped review opened", |window| {
        window
            .try_find("review-reveal")
            .is_some_and(|node| node.visible())
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("review-reveal", app);
        window.render_frame(app);
        assert_eq!(window.find("review-prompt").label(), Some("bonjour"));
        assert!(
            window
                .find("again")
                .label()
                .is_some_and(|label| label.starts_with("1 Again (1m)"))
        );
        assert!(
            window
                .find("good")
                .label()
                .is_some_and(|label| label.starts_with("3 Good ("))
        );
        window.click("good", app);
    })
    .unwrap();

    harness.wait_window(cx, harness.window, "review complete with undo", |window| {
        window
            .try_find("review-complete")
            .is_some_and(|node| node.visible())
            && window
                .try_find("review-undo")
                .is_some_and(|node| node.visible())
    });

    // Concurrent text edit while at review-complete, then undo with 'z' -> schedule reverts & text edit remains!
    {
        let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
        let mut card = store.card_edit_state("card-fr").unwrap().card;
        card.meaning = "hello updated concurrently".into();
        store.put_card(&card).unwrap();
    }
    harness
        .state
        .changes
        .publish(ChangeDomain::Cards, Some("card-fr".into()));
    harness.wait(cx, "concurrent card edit reflected", |view, app| {
        view.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snap| {
                snap.cards
                    .iter()
                    .any(|c| c.id == "card-fr" && c.meaning == "hello updated concurrently")
            })
    });

    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.click("review-complete", app);
        window.press("z", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "undone card restored to review",
        |window| {
            window
                .try_find("review-reveal")
                .is_some_and(|node| node.visible())
        },
    );
    let restored = commands::cards::get_card_edit_state(&harness.state, "card-fr".into())
        .unwrap()
        .card;
    assert_eq!(restored.review_count, 0);
    assert_eq!(restored.due_at, "1999-01-01T00:00:00Z");
    assert_eq!(restored.meaning, "hello updated concurrently");

    // Clear scope from active Review via review-media ("All media"), rate card-fr to check
    // review-clear-scope too after undo, and test mid-session review-undo button.
    cx.update_window(harness.window, |_, window, app| {
        window.click("review-reveal", app);
        window.click("good", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "review complete with clear scope",
        |window| {
            window
                .try_find("review-clear-scope")
                .is_some_and(|node| node.visible())
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("review-clear-scope", app);
    })
    .unwrap();
    harness.wait_window(
        cx,
        harness.window,
        "remaining due card after clearing scope",
        |window| {
            window
                .try_find("review-reveal")
                .is_some_and(|node| node.visible())
        },
    );
    cx.update_window(harness.window, |_, window, app| {
        window.click("review-undo", app);
    })
    .unwrap();
    harness.wait(
        cx,
        "mid-session undo restored both due cards",
        |view, app| {
            view.session
                .read(app)
                .snapshot
                .as_ref()
                .is_some_and(|snap| snap.cards.iter().all(|card| card.review_count == 0))
        },
    );
    harness.wait_window(
        cx,
        harness.window,
        "mid-session undo rendered restored review card",
        |window| {
            window.try_find("review-undo").is_none()
                && window
                    .try_find("review-reveal")
                    .is_some_and(|node| node.visible())
        },
    );

    // Verify disabled review_autoplay_audio never attempted playback earlier.
    cx.update_window(harness.window, |_, window, _| {
        assert!(
            window.try_find("review-error").is_none(),
            "autoplay must not fire when reviewAutoplayAudio is disabled"
        );
    })
    .unwrap();

    // 3. Toggle settings-review-autoplay-audio and verify returning to Review triggers autoplay.
    harness.route(cx, "settings");
    harness.wait_window(
        cx,
        harness.window,
        "settings-review-autoplay-audio visible",
        |window| {
            window
                .try_find("settings-review-autoplay-audio")
                .is_some_and(|node| node.visible())
        },
    );
    assert!(!harness.state.settings().unwrap().review_autoplay_audio);
    cx.update_window(harness.window, |_, window, app| {
        window.click("settings-review-autoplay-audio", app);
    })
    .unwrap();
    harness.wait(
        cx,
        "reviewAutoplayAudio saved to preferences",
        |view, app| {
            harness.state.settings().unwrap().review_autoplay_audio
                && !view.editors.read(app).pending()
                && view
                    .session
                    .read(app)
                    .snapshot
                    .as_ref()
                    .is_some_and(|snap| snap.settings.review_autoplay_audio)
        },
    );

    harness.route(cx, "review");
    harness.wait_window(
        cx,
        harness.window,
        "review re-entered with autoplay",
        |window| {
            window
                .try_find("review-reveal")
                .is_some_and(|node| node.visible())
        },
    );
    harness.wait_window(
        cx,
        harness.window,
        "autoplay dispatched audio attempt for active audio card",
        |window| {
            window
                .try_find("review-error")
                .is_some_and(|node| node.visible())
        },
    );

    harness.close(cx);
}
