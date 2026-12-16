use super::*;
use crate::application::ai::scenes::{ReviewedExample, list};
use crate::application::models;

fn request(kind: &str, targets: &[usize]) -> QuoteRequest {
    QuoteRequest {
        kind: kind.into(),
        media_id: "vocabulary".into(),
        start_ms: 0,
        end_ms: 41_000,
        source_cue_ids: targets.iter().map(|i| format!("cue-{i}")).collect(),
        example_card_id: None,
        focus_term: None,
        model: None,
        ai_configuration_generation: None,
    }
}

fn complete(state: &AppState, quote: &AiQuote, output: ParsedOutput) {
    let approved = approve_for_execution(state, &quote.id, &quote.digest, false, true).unwrap();
    let r = state
        .ai
        .reserve_next_scoped(&quote.id, &approved.approval_id)
        .unwrap()
        .unwrap();
    state.ai.validate_dispatch(&r).unwrap();
    let usage = serde_json::json!({"promptTokenCount": 101, "candidatesTokenCount": 0});
    state
        .ai
        .settle(&r.attempt_id, &usage, Some(&output), None)
        .unwrap();
    apply_received_output(state, &quote.id, r.ordinal, &approved.plan, output).unwrap();
}

fn choice(label: &str, p: f64) -> SceneChoice {
    SceneChoice {
        choice: label.into(),
        probabilities: [(label.into(), p)].into(),
    }
}

fn notes(n: usize) -> ParsedOutput {
    ParsedOutput::SceneStudy {
        notes: (0..n)
            .map(|i| SceneNote {
                translation: format!("学習用の訳 {i}"),
                term: "sentence".into(),
                quote: "Sentence".into(),
                meaning: "文".into(),
                tip: "数えられる名詞。".into(),
            })
            .collect(),
    }
}

#[tokio::test]
async fn rank_locally_batch_selection_and_reuse_only_the_original_context() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    state
        .preferences
        .update(|p| {
            p.settings.proficiency = "B2".into();
            Ok(())
        })
        .unwrap();
    let quote = create_quote(state.clone(), request("recommend", &[]))
        .await
        .unwrap();
    assert_eq!(quote.model, DECISION_MODEL);
    assert_eq!(quote.request_count, 1);
    assert_eq!(quote.total_output_tokens, 0);
    assert_eq!(quote.subtitles.targets.as_ref().unwrap().count, 41);
    assert!(quote.subtitles.surrounding.is_none());
    assert_eq!(state.ai.summary().unwrap().totals.started_sends, 0);
    let choices = (0..41)
        .map(|i| match i {
            0 => choice("other", 0.999),
            1 => choice("a2", 0.99),
            2 => choice("c1", 0.99),
            _ => choice("b1", 0.5 + i as f64 / 100.),
        })
        .collect();
    complete(state, &quote, ParsedOutput::Decision { choices });
    let ranked = |state: &AppState| {
        let results = list(state, "vocabulary", None).unwrap();
        results
            .picks
            .iter()
            .map(|s| s.scene.cues[0].id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ranked(state), ["cue-40", "cue-39", "cue-38", "cue-37"]);
    state
        .preferences
        .update(|p| {
            p.settings.proficiency = "A1".into();
            Ok(())
        })
        .unwrap();
    assert_eq!(ranked(state), ["cue-1"]);
    state
        .preferences
        .update(|p| {
            p.settings.proficiency = "C2".into();
            Ok(())
        })
        .unwrap();
    assert_eq!(ranked(state), ["cue-2"]);
    assert!(
        create_quote(state.clone(), request("recommend", &[]))
            .await
            .is_err()
    );
    state
        .preferences
        .update(|p| {
            p.settings.proficiency = "B2".into();
            Ok(())
        })
        .unwrap();
    assert_eq!(state.ai.summary().unwrap().totals.started_sends, 1);
    let selected = [37, 38, 39, 40];
    assert!(
        create_quote(state.clone(), request("study", &[1, 2, 3, 4, 5]))
            .await
            .is_err()
    );
    let study = create_quote(state.clone(), request("study", &selected))
        .await
        .unwrap();
    assert_eq!(study.model, "gemini-offline-fixture");
    assert_eq!(study.request_count, 1);
    assert_eq!(study.subtitles.targets.as_ref().unwrap().count, 4);
    assert!(study.subtitles.surrounding.is_some());
    assert_eq!(state.ai.summary().unwrap().totals.started_sends, 1);
    complete(state, &study, notes(4));
    assert_eq!(state.ai.summary().unwrap().totals.started_sends, 2);
    let candidates = vocabulary_candidates(state.clone(), "vocabulary".into(), None).unwrap();
    assert_eq!(candidates.len(), 4);
    assert_eq!(candidates[0].translation.as_deref(), Some("学習用の訳 0"));
    assert_eq!(candidates[0].example, "Sentence 37.");
    assert!(
        lock(&state.db)
            .unwrap()
            .segment("cue-37")
            .unwrap()
            .translation
            .is_none()
    );
    assert!(
        create_quote(state.clone(), request("study", &[37]))
            .await
            .is_err()
    );
    let partial = create_quote(state.clone(), request("study", &[37, 7]))
        .await
        .unwrap();
    assert_eq!(partial.subtitles.targets.unwrap().count, 1);
    let media = lock(&state.db).unwrap().media("vocabulary").unwrap();
    let signature = serde_json::to_string(&(
        &media.path,
        media.audio_stream_index,
        &media.learning_language,
        &media.explanation_language,
    ))
    .unwrap();
    let source = lock(&state.db).unwrap().segment("cue-37").unwrap();
    crate::application::editor_drafts::prepare_candidate_editor_draft(
        state,
        &candidates[0],
        vec![source.clone()],
        signature.clone(),
    )
    .unwrap();
    let drafts = lock(&state.db).unwrap().study_candidates().unwrap();
    assert_eq!(drafts[0].draft.fields["translation"], "学習用の訳 0");
    assert_eq!(drafts[0].draft.fields["explanation"], "数えられる名詞。");
    {
        let db = lock(&state.db).unwrap();
        let mut context = db.segment("cue-35").unwrap();
        context.text = "An edit to the preceding context.".into();
        db.edit_segment(&context).unwrap();
    }
    assert!(
        crate::application::editor_drafts::prepare_candidate_editor_draft(
            state,
            &candidates[0],
            vec![source],
            signature
        )
        .is_err()
    );
    assert_eq!(
        vocabulary_candidates(state.clone(), "vocabulary".into(), None)
            .unwrap()
            .len(),
        3
    );
    assert!(
        create_quote(state.clone(), request("study", &[37]))
            .await
            .is_ok()
    );
    assert!(
        create_quote(state.clone(), request("study", &[40]))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn manual_scene_bypasses_decision_and_uses_explicit_focus_and_override() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let mut preference = models::preference_for(&models::fixture_execution(), false);
    preference.model_id = "gemini-configured-explanation".into();
    state
        .preferences
        .update(|p| {
            p.settings.vertex_location = "asia-northeast1".into();
            p.settings
                .ai_models
                .insert("explanation".into(), preference.clone());
            Ok(())
        })
        .unwrap();
    assert!(
        create_quote(state.clone(), request("recommend", &[]))
            .await
            .is_err()
    );
    let mut study = request("study", &[5]);
    study.focus_term = Some("Sentence".into());
    let focused = create_quote(state.clone(), study).await.unwrap();
    assert_eq!(focused.model, preference.model_id);
    assert_eq!(focused.focus_term.as_deref(), Some("Sentence"));
    let mut request = request("study", &[6]);
    preference.model_id = "gemini-chosen-at-runtime".into();
    request.model = Some(preference);
    let overridden = create_quote(state.clone(), request).await.unwrap();
    assert_eq!(overridden.model, "gemini-chosen-at-runtime");
    let db = lock(&state.db).unwrap();
    let mut adjacent = db.segment("cue-4").unwrap();
    adjacent.text = "Changed before approval.".into();
    db.edit_segment(&adjacent).unwrap();
    drop(db);
    assert!(approve_for_execution(state, &focused.id, &focused.digest, false, true).is_err());
    assert_eq!(state.ai.summary().unwrap().totals.started_sends, 0);
}

#[tokio::test]
async fn overlapping_confirmations_cannot_double_charge_the_same_result() {
    for kind in ["recommend", "study"] {
        let fixture = Fixture::new().await;
        let state = &fixture.state;
        let one = create_quote(state.clone(), request(kind, &[1]))
            .await
            .unwrap();
        let both = create_quote(state.clone(), request(kind, &[1, 2]))
            .await
            .unwrap();
        let approval = approve_for_execution(state, &one.id, &one.digest, false, true).unwrap();
        assert!(approve_for_execution(state, &both.id, &both.digest, false, true).is_err());
        let r = state
            .ai
            .reserve_next_scoped(&one.id, &approval.approval_id)
            .unwrap()
            .unwrap();
        state.ai.validate_dispatch(&r).unwrap();
        let output = if kind == "study" {
            notes(1)
        } else {
            ParsedOutput::Decision {
                choices: vec![choice("b1", 0.97)],
            }
        };
        state
            .ai
            .settle(
                &r.attempt_id,
                &serde_json::json!({"promptTokenCount":20,"candidatesTokenCount":0}),
                Some(&output),
                None,
            )
            .unwrap();
        assert!(approve_for_execution(state, &both.id, &both.digest, false, true).is_err());
        let fresh = create_quote(state.clone(), request(kind, &[1, 2]))
            .await
            .unwrap();
        assert_eq!(fresh.subtitles.targets.unwrap().count, 1);
        assert_eq!(state.ai.summary().unwrap().totals.started_sends, 1);
    }
}

#[tokio::test]
async fn reviewed_examples_are_bound_to_the_saved_sense_and_keep_review_progress() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let card = {
        let db = lock(&state.db).unwrap();
        let mut cue = db.segment("cue-3").unwrap();
        cue.translation = Some("別の文".into());
        db.edit_segment(&cue).unwrap();
        db.save_card(
            &surtitle_core::SaveCard {
                media_id: "vocabulary".into(),
                segment_id: "cue-0".into(),
                source_cue_ids: vec!["cue-0".into()],
                source_range: None,
                term: "sentence".into(),
                meaning: "文".into(),
                example: "Sentence 0.".into(),
                translation: Some("文ゼロ".into()),
                explanation: None,
            },
            None,
        )
        .unwrap()
    };
    let mut search = request("examples", &[]);
    search.example_card_id = Some(card.id.clone());
    let quote = create_quote(state.clone(), search).await.unwrap();
    assert_eq!(quote.subtitles.targets.as_ref().unwrap().count, 40);
    assert!(quote.warnings.iter().any(|w| w.contains("Sentence 0.")));
    let choices = (1..41)
        .map(|i| match i {
            1 => choice("match", 0.75),
            3 => choice("match", 0.99),
            _ => choice("different", 0.99),
        })
        .collect();
    complete(state, &quote, ParsedOutput::Decision { choices });
    let matches = list(state, "vocabulary", Some(&card.id)).unwrap();
    assert_eq!(matches.picks.len(), 2);
    assert_eq!(matches.picks[0].scene.cues[0].id, "cue-3");
    assert_eq!(matches.picks[0].translation.as_deref(), Some("別の文"));
    assert_eq!(
        lock(&state.db)
            .unwrap()
            .card(&card.id)
            .unwrap()
            .examples
            .len(),
        1
    );
    let example = ReviewedExample {
        media_id: "vocabulary".into(),
        media_signature: matches.media_signature,
        card: matches.card.unwrap(),
        pick: matches.picks[0].clone(),
    };
    let save = example.request(state).unwrap();
    {
        let db = lock(&state.db).unwrap();
        let mut media = db.media(&example.media_id).unwrap();
        let original_stream = media.audio_stream_index;
        media.audio_stream_index = None;
        let unresolved = ReviewedExample {
            media_signature: crate::application::ai::scenes::media_signature(&media).unwrap(),
            ..example.clone()
        };
        media.audio_stream_index = Some(2);
        db.put_media(&media).unwrap();
        assert!(unresolved.verify(&db, None).is_err());
        assert!(unresolved.verify(&db, Some(1)).is_err());
        unresolved.verify(&db, Some(2)).unwrap();
        // An actual change from one known stream to another remains stale.
        assert!(example.verify(&db, Some(2)).is_err());
        media.audio_stream_index = original_stream;
        db.put_media(&media).unwrap();
        let snapshot = db.card_source_snapshot(&save).unwrap();
        let promoted = db
            .promote_card_with_source_snapshot(
                &save,
                &snapshot,
                None,
                None,
                None,
                &surtitle_core::CardDestination::Existing(card.id.clone()),
            )
            .unwrap();
        assert_eq!(promoted.card.due_at, card.due_at);
        assert_eq!(promoted.card.review_count, card.review_count);
        assert_eq!(
            promoted
                .card
                .example_translation(&promoted.card.examples[1]),
            Some("別の文")
        );
        let mut edited = promoted.card;
        edited.meaning = "判決".into();
        db.put_card(&edited).unwrap();
    }
    assert!(example.request(state).is_err());
    assert!(
        list(state, "vocabulary", Some(&card.id))
            .unwrap()
            .picks
            .is_empty()
    );
}

#[tokio::test]
async fn interrupted_decisions_keep_completed_sentences_and_block_automatic_replay() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    {
        let mut db = lock(&state.db).unwrap();
        let mut media = db.media("vocabulary").unwrap();
        media.duration_ms = 257_000;
        db.put_media(&media).unwrap();
        let template = db.segment("cue-0").unwrap();
        let all: Vec<_> = (0..257)
            .map(|i| SubtitleSegment {
                id: format!("s-{i}"),
                text: format!("Sentence {i}."),
                start_ms: i * 1000,
                end_ms: i * 1000 + 900,
                ..template.clone()
            })
            .collect();
        db.set_segments("vocabulary", &all).unwrap();
    }
    let whole = || QuoteRequest {
        end_ms: 257_000,
        ..request("recommend", &[])
    };
    let quote = create_quote(state.clone(), whole()).await.unwrap();
    assert_eq!(quote.request_count, 2);
    let sizes: Vec<_> = quote
        .subtitles
        .blocks
        .iter()
        .map(|b| b.targets.len())
        .collect();
    assert_eq!(sizes, [256, 1]);
    complete(
        state,
        &quote,
        ParsedOutput::Decision {
            choices: vec![choice("other", 1.); 256],
        },
    );
    let outstanding = state.ai.reserve_next(&quote.id).unwrap().unwrap();
    assert_eq!(outstanding.ordinal, 1);
    state.ai.validate_dispatch(&outstanding).unwrap();
    state.ai.recover_interrupted().unwrap();
    let listing = list(state, "vocabulary", None).unwrap();
    assert_eq!(listing.classified, 256);
    assert_eq!(listing.remaining, 1);
    assert!(listing.picks.is_empty());
    let next = create_quote(state.clone(), whole()).await.unwrap();
    assert_eq!(next.subtitles.targets.as_ref().unwrap().count, 1);
    assert!(!next.can_approve);
    assert!(approve_for_execution(state, &next.id, &next.digest, false, true).is_err());
    state
        .ai
        .acknowledge_unknown(&outstanding.attempt_id)
        .unwrap();
    assert_eq!(state.ai.summary().unwrap().totals.started_sends, 2);
    complete(
        state,
        &next,
        ParsedOutput::Decision {
            choices: vec![choice("other", 1.)],
        },
    );
    let done = list(state, "vocabulary", None).unwrap();
    assert_eq!(
        (done.remaining, done.classified, done.picks.len()),
        (0, 257, 0)
    );
    assert!(create_quote(state.clone(), whole()).await.is_err());
    assert_eq!(state.ai.summary().unwrap().totals.started_sends, 3);
}

#[tokio::test]
async fn group_whole_sentences_and_keep_alternate_ranges_with_the_same_start() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    {
        let db = lock(&state.db).unwrap();
        for (i, text) in [
            (1, "Sentence one"),
            (2, "continues."),
            (3, "Sentence one continues."),
            (4, "SENTENCE  ONE  continues."),
        ] {
            let mut cue = db.segment(&format!("cue-{i}")).unwrap();
            cue.text = text.into();
            db.edit_segment(&cue).unwrap();
        }
    }
    let quote = create_quote(state.clone(), request("recommend", &[1, 2, 3, 4]))
        .await
        .unwrap();
    let plan = state.ai.prepared_job(&quote.id).unwrap();
    let RequestTask::Decision { scenes, .. } = &plan.requests[0] else {
        panic!()
    };
    assert_eq!(scenes.len(), 1);
    assert_eq!(scenes[0].text("en"), "Sentence one continues.");
    assert_eq!(scenes[0].cues.len(), 2);
    complete(
        state,
        &quote,
        ParsedOutput::Decision {
            choices: vec![choice("b1", 0.91)],
        },
    );
    let whole = create_quote(state.clone(), request("study", &[1, 2]))
        .await
        .unwrap();
    complete(state, &whole, notes(1));
    let partial = create_quote(state.clone(), request("study", &[1]))
        .await
        .unwrap();
    complete(state, &partial, notes(1));
    assert!(
        create_quote(state.clone(), request("study", &[1]))
            .await
            .is_err()
    );
    assert!(
        create_quote(state.clone(), request("study", &[1, 2]))
            .await
            .is_err()
    );
    assert!(list(state, "vocabulary", None).unwrap().picks.is_empty());
}

#[cfg(feature = "e2e-test")]
#[tokio::test]
async fn mock_desktop_sends_only_after_separate_approvals_and_reopens_the_same_notes() {
    use crate::application::ai::fixtures;
    let dir = tempfile::tempdir().unwrap();
    let state = Services::open(dir.path().to_path_buf()).unwrap();
    fixtures::configure_mock(&state, MockScenario::Success).unwrap();
    fixtures::seed_saved_translation(&state).unwrap();
    state.ai.set_pacing_interval_ms(0).unwrap();
    const MEDIA: &str = "e2e-ai-recovery";
    let before = state.ai.summary().unwrap().totals.started_sends;
    for (i, kind) in ["recommend", "study"].into_iter().enumerate() {
        let request = QuoteRequest {
            media_id: MEDIA.into(),
            end_ms: 2000,
            ..request(kind, &[])
        };
        let q = create_quote(state.clone(), request).await.unwrap();
        assert!(q.can_approve);
        assert_eq!(
            state.ai.summary().unwrap().totals.started_sends,
            before + i as u64
        );
        let approval = approve_for_execution(&state, &q.id, &q.digest, false, true).unwrap();
        run_approved(state.clone(), q.id.clone(), approval)
            .await
            .unwrap();
        let quote = state.ai.quote(&q.id).unwrap();
        assert_eq!(quote.usage.started_sends, 1);
        assert_eq!(quote.usage.token_reports, 1);
        assert_eq!(quote.request_counts.succeeded, 1);
        if i == 0 {
            assert_eq!(list(&state, MEDIA, None).unwrap().picks.len(), 2);
            assert!(
                vocabulary_candidates(state.clone(), MEDIA.into(), None)
                    .unwrap()
                    .is_empty()
            );
        }
    }
    assert_eq!(state.ai.summary().unwrap().totals.started_sends, before + 2);
    assert!(
        lock(&state.db)
            .unwrap()
            .segment("e2e-ai-recovery-1")
            .unwrap()
            .translation
            .is_none()
    );
    drop(state);
    let reopened = Services::open(dir.path().to_path_buf()).unwrap();
    let notes = vocabulary_candidates(reopened.clone(), MEDIA.into(), None).unwrap();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].translation.as_deref(), Some("模擬訳：Hello."));
    assert_eq!(notes[1].example, "See you tomorrow.");
    assert!(list(&reopened, MEDIA, None).unwrap().picks.is_empty());
    assert_eq!(
        reopened.ai.summary().unwrap().totals.started_sends,
        before + 2
    );
}

#[tokio::test]
async fn a_saved_notebook_candidate_is_not_recommended_or_charged_again() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    {
        let db = lock(&state.db).unwrap();
        db.capture_candidate(&[db.segment("cue-1").unwrap()], Some("Sentence"))
            .unwrap();
    }
    assert_eq!(list(state, "vocabulary", None).unwrap().remaining, 40);
    let quote = create_quote(state.clone(), request("recommend", &[]))
        .await
        .unwrap();
    assert_eq!(quote.subtitles.targets.as_ref().unwrap().count, 40);
    assert!(
        quote.subtitles.blocks[0]
            .targets
            .iter()
            .all(|c| c.id != "cue-1")
    );
    // Manual study remains available for a saved excerpt with no study notes.
    assert!(
        create_quote(state.clone(), request("study", &[1]))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn long_sentences_respect_the_decision_byte_budget_and_keep_original_order() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    {
        let db = lock(&state.db).unwrap();
        for mut cue in db.list_segments("vocabulary").unwrap() {
            cue.text = format!("{} {}.", "漢".repeat(1000), cue.id);
            db.edit_segment(&cue).unwrap();
        }
    }
    let quote = create_quote(state.clone(), request("recommend", &[]))
        .await
        .unwrap();
    assert_eq!(quote.request_count, 2);
    let blocks = &quote.subtitles.blocks;
    assert_eq!(blocks[0].targets.len(), 33);
    assert_eq!(blocks[1].targets.len(), 8);
    assert_eq!(blocks[1].targets[0].id, "cue-33");
    assert_eq!(state.ai.summary().unwrap().totals.started_sends, 0);
}

#[tokio::test]
async fn missing_example_card_does_not_hide_or_resend_saved_manual_study() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let quote = create_quote(state.clone(), request("study", &[3]))
        .await
        .unwrap();
    complete(state, &quote, notes(1));
    let panel =
        crate::application::ai::scenes::panel(state, "vocabulary", Some("missing-card")).unwrap();
    assert!(panel.scenes.is_err());
    assert_eq!(panel.candidates.len(), 1);
    assert_eq!(panel.candidates[0].cues[0].id, "cue-3");
    assert_eq!(
        panel.candidates[0].value.translation.as_deref(),
        Some("学習用の訳 0")
    );
    assert_eq!(state.ai.summary().unwrap().totals.started_sends, 1);
}

#[tokio::test]
async fn replacing_a_file_in_place_invalidates_notes_picks_and_pending_approval() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let media = lock(&state.db).unwrap().media("vocabulary").unwrap();
    std::fs::write(&media.path, b"first audio").unwrap();
    let search = create_quote(state.clone(), request("recommend", &[0, 1]))
        .await
        .unwrap();
    complete(
        state,
        &search,
        ParsedOutput::Decision {
            choices: vec![choice("b1", 0.95); 2],
        },
    );
    let first = create_quote(state.clone(), request("study", &[0]))
        .await
        .unwrap();
    complete(state, &first, notes(1));
    let pending = create_quote(state.clone(), request("study", &[1]))
        .await
        .unwrap();
    let panel = || crate::application::ai::scenes::panel(state, "vocabulary", None).unwrap();
    let original = panel();
    assert_eq!(original.scenes.unwrap().picks.len(), 1);
    let candidate = &original.candidates[0];
    for change in ["source", "translation"] {
        let mut switched = media.clone();
        if change == "source" {
            switched.learning_language = "fr".into();
        } else {
            switched.explanation_language = "fr".into();
        }
        lock(&state.db).unwrap().put_media(&switched).unwrap();
        let current = panel();
        assert!(current.scenes.unwrap().picks.is_empty());
        assert!(current.candidates.is_empty());
    }
    lock(&state.db).unwrap().put_media(&media).unwrap();
    assert_eq!(panel().candidates.len(), 1);
    std::fs::write(&media.path, b"replacement media with a different size").unwrap();
    let current = panel();
    assert!(current.scenes.unwrap().picks.is_empty());
    assert!(current.candidates.is_empty());
    assert!(
        crate::application::editor_drafts::prepare_candidate_editor_draft(
            state,
            &candidate.value,
            candidate.cues.clone(),
            candidate.media_signature.clone()
        )
        .is_err()
    );
    assert!(approve_for_execution(state, &pending.id, &pending.digest, false, true).is_err());
    assert_eq!(state.ai.summary().unwrap().totals.started_sends, 2);
}

#[tokio::test]
async fn translation_only_note_saves_the_original_scene_for_manual_editing() {
    let fixture = Fixture::new().await;
    let state = &fixture.state;
    let quote = create_quote(state.clone(), request("study", &[5]))
        .await
        .unwrap();
    complete(
        state,
        &quote,
        ParsedOutput::SceneStudy {
            notes: vec![SceneNote {
                translation: "5番目の文。".into(),
                quote: String::new(),
                term: String::new(),
                meaning: String::new(),
                tip: String::new(),
            }],
        },
    );
    let panel = crate::application::ai::scenes::panel(state, "vocabulary", None).unwrap();
    let item = &panel.candidates[0];
    crate::application::editor_drafts::prepare_candidate_editor_draft(
        state,
        &item.value,
        item.cues.clone(),
        item.media_signature.clone(),
    )
    .unwrap();
    let drafts = lock(&state.db).unwrap().study_candidates().unwrap();
    let fields = &drafts[0].draft.fields;
    assert_eq!(fields["term"], "Sentence 5.");
    assert_eq!(fields["translation"], "5番目の文。");
    assert!(fields["meaning"].is_empty() && fields["explanation"].is_empty());
}
