// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

const SHORT_WAVE: &[u8] = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\x04\0\0\0\x01\0\x02\0";

#[gpui_kit::test]
fn truncated_audio_and_missing_original_show_a_headword_only_prompt(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let path = harness.root.path().join("truncated.wav");
    std::fs::write(&path, &SHORT_WAVE[..SHORT_WAVE.len() - 2]).unwrap();
    let card = harness.replace_card(cx, |card| {
        card.meaning = "Legacy sense".into();
        card.example = "Edited illustration, not recorded speech.".into();
        card.examples[0].source_cues.clear();
        card.examples[0].audio_path = Some(path.to_string_lossy().into_owned());
    });
    harness.route(cx, "review");
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.find("review-audio-unavailable").visible());
        assert_eq!(
            window.find("review-prompt").label(),
            Some(card.term.as_str())
        );
        assert_eq!(
            window.find("review-original").value(),
            Some("No original text was recorded")
        );
        assert!(window.try_find("review-audio").is_none());
        assert!(window.try_find("review-meaning").is_none());
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn review_filters_examples_and_grades_only_the_revealed_scene(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let audio = harness.root.path().join("review.wav");
    std::fs::write(&audio, SHORT_WAVE).unwrap();
    let initial = harness.replace_card(cx, |card| {
        card.meaning = "Test meaning".into();
        card.example = "An editable teaching example.".into();
        card.translation = Some("Translation of scene A.".into());
        card.examples[0].source_cues[0].text = "Saved scene A.".into();
        card.examples[0].audio_path = Some(audio.to_string_lossy().into_owned());
        let mut second = card.examples[0].clone();
        second.id = "example-b".into();
        second.capture_key = "test:example-b".into();
        second.media_id = "other-media".into();
        second.source_title = "Other media".into();
        second.source_cues[0].media_id = second.media_id.clone();
        second.source_cues[0].text = "Saved scene B.".into();
        second.translation = Some("Translation of scene B.".into());
        second.audio_path = Some(
            harness
                .root
                .path()
                .join("missing.wav")
                .to_string_lossy()
                .into_owned(),
        );
        card.examples.push(second);
    });
    harness.route(cx, "review");
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_ne!(
            window.find("review-prompt").label(),
            Some(initial.term.as_str())
        );
        assert!(window.try_find("review-original").is_none());
        assert!(window.try_find("review-meaning").is_none());
        assert!(window.find("review-audio").visible());
        window.click("review-reveal", app);
        window.render_frame(app);
        assert_eq!(
            window.find("review-original").value(),
            Some("Saved scene A.")
        );
        assert_eq!(
            window.find("review-translation").value(),
            Some("Translation of scene A.")
        );
    })
    .unwrap();
    harness.route(cx, "library");
    harness.route(cx, "review");
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("review-meaning").is_none());
        assert!(window.try_find("review-original").is_none());
    })
    .unwrap();
    let view = cx.read(|app| harness.view.read(app).review.clone());
    cx.update(|app| {
        view.update(app, |v, cx| {
            v.set_scope(Some("en".into()), Some("other-media".into()), cx)
        })
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.find("review-audio-unavailable").visible());
        assert_eq!(
            window.find("review-prompt").label(),
            Some(initial.term.as_str())
        );
        assert_eq!(
            window.find("review-original").value(),
            Some("Saved scene B.")
        );
        assert!(window.try_find("review-meaning").is_none());
        window.click("review-reveal", app);
        window.render_frame(app);
        assert_eq!(
            window.find("review-translation").value(),
            Some("Translation of scene B.")
        );
        window.click("good", app);
    })
    .unwrap();
    wait_for_review_count(&harness, cx, 1);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    assert_eq!(
        store
            .card(&initial.id)
            .unwrap()
            .last_reviewed_example_id
            .as_deref(),
        Some("example-b")
    );
    harness.wait_window(cx, harness.window, "scoped grade can be undone", |window| {
        window.try_find("review-undo").is_some()
    });
    cx.update_window(harness.window, |_, window, app| {
        window.click("review-undo", app)
    })
    .unwrap();
    wait_for_review_count(&harness, cx, 0);
    assert_eq!(store.card(&initial.id).unwrap().due_at, initial.due_at);
    assert!(
        store
            .card(&initial.id)
            .unwrap()
            .last_reviewed_example_id
            .is_none()
    );
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(
            window.find("review-original").value(),
            Some("Saved scene B.")
        );
        assert!(window.try_find("review-meaning").is_none());
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn review_concealed_answers_mount_only_on_reveal_and_take_focus(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let card = harness.replace_card(cx, |card| {
        card.meaning = "Concealed meaning sentinel".into();
        card.translation = Some("Concealed translation sentinel".into());
        card.explanation = Some("Concealed notes sentinel".into());
    });
    harness.route(cx, "review");
    cx.update(|app| app.set_reduce_motion(false));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        for id in ["review-meaning", "review-translation", "review-explanation"] {
            assert!(window.try_find(id).is_none(), "concealed {id} was mounted");
        }
        window.press("space", app);
        assert_eq!(
            window.find("review-meaning").value(),
            Some(card.meaning.as_str())
        );
        assert_eq!(
            window.find("review-translation").value(),
            card.translation.as_deref()
        );
        assert_eq!(
            window.find("review-explanation").value(),
            card.explanation.as_deref()
        );
        assert_eq!(window.find("review-meaning").focused(), Some(true));
        window.press("3", app);
    })
    .unwrap();
    wait_for_review_count(&harness, cx, 1);
    harness.close(cx);
}

#[gpui_kit::test]
fn grading_rotates_playable_examples_in_saved_order_and_wraps(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let audio = harness.root.path().join("cycle.wav");
    std::fs::write(&audio, SHORT_WAVE).unwrap();
    let card = harness.replace_card(cx, |card| {
        card.meaning = "Shared sense".into();
        let first = &mut card.examples[0];
        first.source_cues[0].text = "First saved scene".into();
        first.audio_path = Some(audio.to_string_lossy().into_owned());
        let mut silent = first.clone();
        silent.id = "silent".into();
        silent.capture_key = "test:silent".into();
        silent.audio_path = None;
        let mut second = first.clone();
        second.id = "second".into();
        second.capture_key = "test:second".into();
        second.source_cues[0].text = "Second playable scene".into();
        card.examples.extend([silent, second]);
    });
    let backend = cx.read(|app| harness.view.read(app).session.read(app).backend.clone());
    let path = harness.root.path().join("data-v1/learning.sqlite");
    for (index, original) in [
        "First saved scene",
        "Second playable scene",
        "First saved scene",
    ]
    .into_iter()
    .enumerate()
    {
        harness.route(cx, "review");
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            assert!(window.find("review-audio").visible());
            assert!(window.try_find("review-original").is_none());
            window.click("review-reveal", app);
            window.render_frame(app);
            assert_eq!(window.find("review-original").value(), Some(original));
            window.click("again", app);
        })
        .unwrap();
        wait_for_review_count(&harness, cx, index as u32 + 1);
        let stored = Store::open(&path).unwrap().card(&card.id).unwrap();
        let due = surtitle_core::datetime::parse_rfc3339(&stored.due_at).unwrap();
        harness.route(cx, "library");
        // The test clock has millisecond resolution; persisted due dates can contain nanoseconds.
        backend.set_test_utc(due.datetime() + time::Duration::MILLISECOND);
    }
    assert_eq!(Store::open(&path).unwrap().list_reviews().unwrap().len(), 3);
    harness.close(cx);
}

fn long_answer(card: &mut StudyCard) {
    card.meaning = (0..80)
        .map(|line| format!("Opaque answer line {line}: keep the complete scroll range.\n"))
        .collect();
    card.explanation = Some("Final opaque answer note".into());
}

// GPUI Fast keeps the contents of rounded clips in nested scenes.
fn find_quad<'a>(
    scene: &'a gpui_kit::Scene,
    matches: &impl Fn(&gpui_kit::Quad) -> bool,
) -> Option<&'a gpui_kit::Quad> {
    scene.quads.iter().find(|quad| matches(quad)).or_else(|| {
        scene
            .layers
            .frames
            .iter()
            .filter_map(|layer| layer.content.scene())
            .find_map(|child| find_quad(child, matches))
    })
}

// Observe the actual long answer's background and its composed paint mask,
// rather than a transition's configuration or un-clipped element metadata.
fn answer_surface_pose(window: &Window, app: &App) -> (f32, f32, f32) {
    use gpui_kit::component::ActiveTheme;
    let secondary = app.theme().secondary;
    let quad = find_quad(window.painted_scene(), &|quad| {
        quad.bounds.size.height.0 > 1_000. * window.scale_factor()
            && quad.bounds.size.width.0 > 500. * window.scale_factor()
            && quad.background.as_solid().is_some_and(|color| {
                color.h == secondary.h && color.s == secondary.s && color.l == secondary.l
            })
    })
    .expect("actual long answer background must be painted");
    let visible = quad.bounds.intersect(&quad.content_mask.bounds);
    (
        visible.top().0 / window.scale_factor(),
        visible.size.height.0 / window.scale_factor(),
        quad.background.as_solid().unwrap().a,
    )
}

#[gpui_kit::test]
fn review_long_answer_expands_opaque_clip_over_the_viewport_and_keeps_scroll_range(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    harness.replace_card(cx, long_answer);
    harness.route(cx, "review");
    cx.update(|app| app.set_reduce_motion(false));
    let concealed_height = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let height = window.find("review-content-scroll").bounds().size.height;
            window.press("space", app);
            assert_eq!(window.find("review-meaning").focused(), Some(true));
            height
        })
        .unwrap();
    let half_disclose = super::super::motion::DISCLOSE_ENTER / 2;
    cx.executor().advance_clock(half_disclose);
    let (reading, actions) = cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let reading = window.find("review-content-scroll").bounds();
        let actions = window.find("review-actions").bounds();
        assert!(reading.size.height > concealed_height);
        assert!(reading.bottom() <= actions.top());
        let before_scroll = answer_surface_pose(window, app);
        let expected = f32::from(reading.size.height)
            * super::super::motion::entering_easing().sample(0.5);
        assert!(
            (before_scroll.1 - expected).abs() < 1.1,
            "reveal must expand over the scroll viewport, not the intrinsic long answer: {before_scroll:?} vs {expected}"
        );
        assert_eq!(before_scroll.2, 1., "revealed pixels must be opaque");
        let meaning_top = window.find("review-meaning").bounds().top();
        window.scroll(
            "review-content-scroll",
            ScrollDelta::Pixels(point(px(0.), px(-300.))),
            app,
        );
        let after_scroll = answer_surface_pose(window, app);
        assert!((after_scroll.0 - before_scroll.0).abs() < 1.1);
        assert!((after_scroll.1 - before_scroll.1).abs() < 1.1);
        assert!(window.find("review-meaning").bounds().top() < meaning_top);
        (reading, actions)
    })
    .unwrap();
    cx.executor().advance_clock(half_disclose);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let complete = answer_surface_pose(window, app);
        assert!((complete.1 - f32::from(reading.size.height)).abs() < 1.1);
        window.press("end", app);
        assert!(window.find("review-explanation").visible());
        assert!(window.find("review-source").visible());
        assert_eq!(window.find("review-content-scroll").bounds(), reading);
        assert_eq!(window.find("review-actions").bounds(), actions);
        window.press("home", app);
        assert!(
            window
                .try_find("review-source")
                .is_none_or(|target| !target.visible())
        );
        keyboard::tab_to(window, app, "review-source");
        window.render_frame(app);
        assert!(window.find("review-source").visible());
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn compact_review_keeps_its_answer_and_ratings_usable_with_a_long_error(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    cx.simulate_window_resize(harness.window, size(px(840.), px(443.)));
    harness.route(cx, "review");
    cx.update_window(harness.window, |_, window, app| {
        window.press("space", app);
    })
    .unwrap();
    let error = ["Review could not be saved. Check the local data and try again."; 32].join("\n");
    harness.update(cx, |root, _, cx| {
        root.review
            .update(cx, |review, cx| review.set_error(error.clone(), cx));
    });
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let alert = window.find("review-error");
        assert_eq!(alert.label(), Some(error.as_str()));
        assert!(alert.visible());
        assert!(window.find("review-meaning").visible());
        for label in ["again", "hard", "good", "easy"] {
            let rating = window.find(label);
            assert!(rating.visible() && rating.bounds().bottom() <= px(443.));
        }
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn review_short_card_ends_at_its_content_with_centered_equal_ratings(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness.replace_card(cx, |card| {
        card.translation = Some("Stay a little while.".into());
        card.explanation = Some("A welcoming expression.".into());
    });
    for viewport in [
        size(px(1600.), px(1000.)),
        size(px(1024.), px(720.)),
        size(px(840.), px(443.)),
    ] {
        cx.simulate_window_resize(harness.window, viewport);
        harness.route(cx, "review");
        cx.update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            if window.try_find("review-meaning").is_none() {
                window.press("space", app);
            }
            let reading = window.find("review-content-scroll").bounds();
            let actions = window.find("review-actions").bounds();
            let ratings = ["again", "hard", "good", "easy"].map(|id| window.find(id));
            for rating in &ratings {
                assert!(rating.visible());
                assert!(
                    (rating.bounds().size.width - ratings[0].bounds().size.width).abs() <= px(1.)
                );
                assert!(rating.bounds().bottom() <= viewport.height);
            }
            assert_eq!(actions.size.width, px(640.));
            assert!((actions.center().x - reading.center().x).abs() <= px(1.));
            assert!((px(8.)..=px(24.)).contains(&(actions.top() - reading.bottom())));

            if viewport.height >= px(720.) {
                let explanation = window.find("review-explanation");
                let source = window.find("review-source");
                assert!(explanation.visible() && source.visible());
                assert!(source.bounds().size.width < px(280.));
                assert!(
                    (px(8.)..=px(50.))
                        .contains(&(source.bounds().top() - explanation.bounds().bottom()))
                );
                let explanation_y = explanation.bounds().top();
                window.scroll(
                    "review-content-scroll",
                    ScrollDelta::Pixels(point(px(0.), px(-100.))),
                    app,
                );
                window.render_frame(app);
                assert_eq!(
                    window.find("review-explanation").bounds().top(),
                    explanation_y,
                    "the short card needs no scrolling at {viewport:?}"
                );
            }
        })
        .unwrap();
        harness.route(cx, "library");
    }
    harness.close(cx);
}

#[gpui_kit::test]
fn grading_during_reveal_unmounts_the_answer_before_the_next_prompt(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let first = harness.replace_card(cx, long_answer);
    let mut next = first.clone();
    next.id = "early-grade-next".into();
    next.examples[0].id = "early-grade-example".into();
    next.examples[0].capture_key = "test:early-grade-example".into();
    next.term = "Next concealed prompt".into();
    next.due_at = "2001-01-01T00:00:00Z".into();
    Store::open(harness.root.path().join("data-v1/learning.sqlite"))
        .unwrap()
        .put_card(&next)
        .unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Cards, Some(next.id));
    harness.wait(cx, "two early-grade cards", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.cards.len() == 2)
    });
    harness.route(cx, "review");
    cx.update(|app| app.set_reduce_motion(false));
    cx.update_window(harness.window, |_, window, app| window.press("space", app))
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(80));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(answer_surface_pose(window, app).1 > 0.);
        window.press("3", app);
    })
    .unwrap();
    wait_for_review_count(&harness, cx, 1);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("review-meaning").is_none());
        assert_eq!(window.find("review-prompt").focused(), Some(true));
        assert!(window.try_find("good").is_none());
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn review_reveal_keeps_the_card_origin_and_rapid_grades_keep_one_active_card(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut next = commands::cards::get_card_edit_state(&harness.state, "ui-card".into())
        .unwrap()
        .card;
    next.id = "motion-next".into();
    next.examples[0].id = "motion-next-example".into();
    next.examples[0].capture_key = "test:motion-next-example".into();
    next.term = "Next prompt".into();
    next.due_at = "2001-01-01T00:00:00Z".into();
    store.put_card(&next).unwrap();
    next.id = "motion-third".into();
    next.examples[0].id = "motion-third-example".into();
    next.examples[0].capture_key = "test:motion-third-example".into();
    next.term = "Third prompt".into();
    store.put_card(&next).unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Cards, Some(next.id));
    harness.wait(cx, "three review cards", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.cards.len() == 3)
    });
    harness.route(cx, "review");
    cx.update(|app| app.set_reduce_motion(false));
    let previous_prompt = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let previous = window.find("review-prompt").label().unwrap().to_owned();
            let concealed = window.find("review-content-scroll").bounds();
            window.press("space", app);
            let revealed = window.find("review-content-scroll").bounds();
            assert_eq!(revealed.origin, concealed.origin);
            assert!(revealed.size.height > concealed.size.height);
            assert_eq!(window.find("review-meaning").focused(), Some(true));
            window.press("3", app);
            window.press("3", app);
            previous
        })
        .unwrap();
    wait_for_review_count(&harness, cx, 1);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let current_prompt = commands::ai::get_app_snapshot(&harness.state)
            .unwrap()
            .cards
            .into_iter()
            .find(|card| card.review_count == 0)
            .unwrap()
            .term;
        assert_ne!(current_prompt, previous_prompt);
        assert_eq!(window.find_all("review-prompt").len(), 1);
        let current_node = window
            .find_all("review-prompt")
            .into_iter()
            .find(|node| node.label() == Some(current_prompt.as_str()))
            .expect("current prompt snapshot");
        assert_eq!(current_node.focused(), Some(true));
        assert!(
            window.try_find("good").is_none(),
            "next card does not retain old grading controls"
        );
    })
    .unwrap();
    cx.executor().advance_clock(Duration::from_millis(80));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.press("space", app);
        window.press("3", app);
    })
    .unwrap();
    wait_for_review_count(&harness, cx, 2);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(window.find_all("review-prompt").len(), 1);
        assert_eq!(window.find("review-prompt").focused(), Some(true));
        assert!(window.try_find("review-meaning").is_none());
    })
    .unwrap();
    harness.close(cx);
}

fn wait_for_review_count(harness: &Harness, cx: &mut TestAppContext, expected: u32) {
    // Persistence and snapshot delivery use real I/O, independently of the fake clock.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        let ready = cx.read(|app| {
            harness
                .view
                .read(app)
                .session
                .read(app)
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| {
                    snapshot
                        .cards
                        .iter()
                        .map(|card| card.review_count)
                        .sum::<u32>()
                        == expected
                })
        });
        if ready {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "grade callback did not finish for review count {expected}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[gpui_kit::test]
fn review_undo_restores_a_single_focused_prompt_mid_session_and_after_completion(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut second = commands::cards::get_card_edit_state(&harness.state, "ui-card".into())
        .unwrap()
        .card;
    second.id = "undo-wipe-second".into();
    second.examples[0].id = "undo-wipe-example".into();
    second.examples[0].capture_key = "test:undo-wipe-example".into();
    second.term = "Second undo prompt".into();
    second.due_at = "2001-01-01T00:00:00Z".into();
    store.put_card(&second).unwrap();
    harness
        .state
        .changes
        .publish(ChangeDomain::Cards, Some(second.id));
    harness.wait(cx, "two undo wipe cards", |root, app| {
        root.session
            .read(app)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.cards.len() == 2)
    });

    harness.route(cx, "review");
    cx.update(|app| app.set_reduce_motion(false));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.press("space", app);
        window.press("3", app);
    })
    .unwrap();
    wait_for_review_count(&harness, cx, 1);

    cx.executor().advance_clock(Duration::from_millis(500));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.press("z", app);
    })
    .unwrap();
    wait_for_review_count(&harness, cx, 0);
    cx.update_window(harness.window, |_, window, app| window.render_frame(app))
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(120));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(window.find_all("review-prompt").len(), 1);
        assert_eq!(window.find("review-prompt").focused(), Some(true));
    })
    .unwrap();

    // Rate both cards, then undo from the completion screen.
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.press("space", app);
        window.press("3", app);
    })
    .unwrap();
    wait_for_review_count(&harness, cx, 1);
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.press("space", app);
        window.press("3", app);
    })
    .unwrap();
    wait_for_review_count(&harness, cx, 2);
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert_eq!(window.find("review-complete").focused(), Some(true));
        window.press("z", app);
    })
    .unwrap();
    wait_for_review_count(&harness, cx, 1);
    cx.update_window(harness.window, |_, window, app| window.render_frame(app))
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(120));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        assert!(window.try_find("review-complete").is_none());
        assert_eq!(window.find_all("review-prompt").len(), 1);
        assert_eq!(window.find("review-prompt").focused(), Some(true));
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn review_ratings_reveal_stays_opaque_without_alpha_bleed(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    harness.route(cx, "review");
    cx.update(|app| app.set_reduce_motion(false));
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        window.press("space", app);
    })
    .unwrap();
    cx.executor()
        .advance_clock(super::super::motion::DISCLOSE_ENTER / 2);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let good = window.find("good").bounds();
        let scale = window.scale_factor();
        let button_quads: Vec<_> = window
            .painted_quads()
            .into_iter()
            .filter(|quad| {
                let left = quad.bounds.origin.x.0 / scale;
                let top = quad.bounds.origin.y.0 / scale;
                let width = quad.bounds.size.width.0 / scale;
                let height = quad.bounds.size.height.0 / scale;
                (left - f32::from(good.origin.x)).abs() < 4.
                    && (top - f32::from(good.origin.y)).abs() < 4.
                    && (width - f32::from(good.size.width)).abs() < 6.
                    && (height - f32::from(good.size.height)).abs() < 6.
                    && quad.background.as_solid().is_some_and(|c| c.a > 0.)
            })
            .collect();
        assert!(
            !button_quads.is_empty(),
            "rating button surface must paint mid-reveal"
        );
        for quad in button_quads {
            let color = quad.background.as_solid().unwrap();
            assert_eq!(
                color.a, 1.,
                "rating surface must stay opaque inside reveal_vertical instead of non-composited opacity fade: {quad:?}"
            );
            assert!(
                quad.content_mask.bounds.size.height.0 < f32::from(good.size.height) * scale,
                "mid-reveal clip mask must still be expanding over the ratings row: {quad:?}"
            );
        }
    })
    .unwrap();
    harness.close(cx);
}
