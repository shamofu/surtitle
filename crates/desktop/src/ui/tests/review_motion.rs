// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;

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

fn long_answer(card: &mut StudyCard) {
    card.meaning = (0..80)
        .map(|line| format!("Opaque answer line {line}: keep the complete scroll range.\n"))
        .collect();
    card.explanation = Some("Final opaque answer note".into());
}

// Observe the actual long answer's background and its composed paint mask,
// rather than a transition's configuration or un-clipped element metadata.
fn answer_surface_pose(window: &Window, app: &App) -> (f32, f32, f32) {
    use gpui_kit::component::ActiveTheme;
    let secondary = app.theme().secondary;
    let quad = window
        .painted_quads()
        .into_iter()
        .find(|quad| {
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
    let (reserved, prompt) = cx
        .update_window(harness.window, |_, window, app| {
            window.render_frame(app);
            let reserved = window.find("review-answer-scroll").bounds();
            let prompt = window.find("review-prompt").bounds();
            window.press("space", app);
            (reserved, prompt)
        })
        .unwrap();
    let half_disclose = super::super::motion::DISCLOSE_ENTER / 2;
    cx.executor().advance_clock(half_disclose);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let before_scroll = answer_surface_pose(window, app);
        let expected = f32::from(reserved.size.height)
            * super::super::motion::entering_easing().sample(0.5);
        assert!(
            (before_scroll.1 - expected).abs() < 1.1,
            "reveal must expand over the scroll viewport, not the intrinsic long answer: {before_scroll:?} vs {expected}"
        );
        assert_eq!(before_scroll.2, 1., "revealed pixels must be opaque");
        assert_eq!(window.find("review-answer-scroll").bounds(), reserved);
        assert_eq!(window.find("review-prompt").bounds(), prompt);
        let meaning_top = window.find("review-meaning").bounds().top();
        window.scroll(
            "review-answer-scroll",
            ScrollDelta::Pixels(point(px(0.), px(-300.))),
            app,
        );
        let after_scroll = answer_surface_pose(window, app);
        assert!((after_scroll.0 - before_scroll.0).abs() < 1.1);
        assert!((after_scroll.1 - before_scroll.1).abs() < 1.1);
        assert!(window.find("review-meaning").bounds().top() < meaning_top);
    })
    .unwrap();
    cx.executor().advance_clock(half_disclose);
    cx.update_window(harness.window, |_, window, app| {
        window.render_frame(app);
        let complete = answer_surface_pose(window, app);
        assert!((complete.1 - f32::from(reserved.size.height)).abs() < 1.1);
        window.scroll(
            "review-answer-scroll",
            ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
            app,
        );
        assert!(window.find("review-explanation").visible());
        assert_eq!(window.find("review-answer-scroll").bounds(), reserved);
    })
    .unwrap();
    harness.close(cx);
}

#[gpui_kit::test]
fn grading_during_reveal_unmounts_the_answer_before_the_next_prompt(cx: &mut TestAppContext) {
    let harness = Harness::open(cx);
    let first = harness.replace_card(cx, long_answer);
    let mut next = first.clone();
    next.id = "early-grade-next".into();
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
fn review_reveal_reserves_answer_geometry_and_rapid_grades_keep_one_active_card(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(cx);
    let store = Store::open(harness.root.path().join("data-v1/learning.sqlite")).unwrap();
    let mut next = commands::cards::get_card_edit_state(&harness.state, "ui-card".into())
        .unwrap()
        .card;
    next.id = "motion-next".into();
    next.term = "Next prompt".into();
    next.due_at = "2001-01-01T00:00:00Z".into();
    store.put_card(&next).unwrap();
    next.id = "motion-third".into();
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
            let reserved = window.find("review-answer-scroll").bounds();
            window.press("space", app);
            assert_eq!(window.find("review-answer-scroll").bounds(), reserved);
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
