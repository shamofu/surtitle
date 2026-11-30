use super::*;
use crate::{OutputFailureReason, TextFailurePolicy};
use serde_json::json;

fn plan(count: usize) -> PreparedJob {
    let original = super::tests::plan();
    PreparedJob::new(
        original.title,
        original.project_id,
        original.credential_id,
        original.binding,
        vec![original.requests[0].clone(); count],
        original.execution,
    )
    .unwrap()
    .with_text_failure_policy(TextFailurePolicy::SkipRejected)
    .unwrap()
}

fn approve(store: &AiStore, plan: PreparedJob) -> (JobQuote, String) {
    let quote = store.prepare(plan).unwrap();
    let approval = store
        .approve_scope_with_retry(&quote.id, &quote.digest, true, None)
        .unwrap();
    (quote, approval)
}

fn reserve(store: &AiStore, quote: &JobQuote, approval: &str) -> ReservedRequest {
    loop {
        match store.reserve_next_scoped(&quote.id, approval) {
            Err(AiError::PacingWaiting(at)) => store.set_test_time(at),
            Ok(Some(request)) => {
                store.validate_dispatch(&request).unwrap();
                return request;
            }
            other => panic!("unexpected reservation: {other:?}"),
        }
    }
}

fn settle(store: &AiStore, request: &ReservedRequest, rejected: bool) {
    let usage = json!({"promptTokenCount": 10, "candidatesTokenCount": 10});
    if rejected {
        store
            .settle_rejected(request, &usage, OutputFailureReason::InvalidFields)
            .unwrap();
    } else {
        store
            .settle(
                &request.attempt_id,
                &usage,
                Some(&ParsedOutput::Vocabulary { items: vec![] }),
                None,
            )
            .unwrap();
    }
}

#[test]
fn mixed_history_preserves_reported_zero_unreported_and_unknown_across_restart() {
    let (directory, store) = super::tests::store();
    let (quote, approval) = approve(&store, plan(3));
    let output = ParsedOutput::Vocabulary { items: vec![] };
    let zero = json!({"promptTokenCount":0,"candidatesTokenCount":0});
    for usage in [Some(&zero), None] {
        let request = reserve(&store, &quote, &approval);
        store
            .settle_valid_output(&request.attempt_id, usage, &output)
            .unwrap();
    }
    let in_flight = reserve(&store, &quote, &approval);
    let expected = UsageTotals {
        started_sends: 3,
        token_reports: 1,
        unreported_sends: 1,
        ..Default::default()
    };
    assert_eq!(store.quote(&quote.id).unwrap().usage, expected);
    store.mark_unknown(&in_flight.attempt_id).unwrap();
    let reopened = AiStore::open(directory.path().join("ai.db")).unwrap();
    let summary = reopened.summary_for(quote.execution.provider).unwrap();
    assert_eq!(summary.totals, expected);
    assert_eq!(summary.unknown_attempts.len(), 1);
}

#[test]
fn rejected_batches_are_skipped_once_and_drained_work_never_remains_running() {
    for rejected in [
        [false, true, false],
        [true, false, false],
        [false, false, true],
        [true, true, true],
        [false, false, false],
    ] {
        let (_directory, store) = super::tests::store();
        let (quote, approval) = approve(&store, plan(3));
        for (ordinal, failed) in rejected.into_iter().enumerate() {
            let request = reserve(&store, &quote, &approval);
            assert_eq!(request.ordinal, ordinal as u32);
            settle(&store, &request, failed);
            if ordinal < 2 {
                assert_eq!(store.quote(&quote.id).unwrap().state, "approved");
            }
        }
        let final_quote = store.quote(&quote.id).unwrap();
        let rejected_count = rejected.into_iter().filter(|failed| *failed).count() as u32;
        assert_eq!(
            final_quote.state,
            if rejected_count > 0 {
                "needs_review"
            } else {
                "completed"
            }
        );
        assert_eq!(
            final_quote.request_counts,
            RequestCounts {
                total: 3,
                succeeded: 3 - rejected_count,
                rejected: rejected_count,
                pending: 0,
                in_flight: 0
            }
        );
        let attempts: u32 = store
            .connect()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM ai_attempts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(attempts, 3);
        assert!(store.reserve_next_scoped(&quote.id, &approval).is_err());
    }
}

#[test]
fn separate_approval_retries_only_rejected_batches_and_retains_previous_usage() {
    let (_directory, store) = super::tests::store();
    let (quote, approval) = approve(&store, plan(3));
    for failed in [false, true, false] {
        settle(&store, &reserve(&store, &quote, &approval), failed);
    }
    assert_eq!(store.quote(&quote.id).unwrap().remaining_ordinals, [1]);
    let next = store
        .reapprove_scope_with_retry(&quote.id, &quote.digest, true, None)
        .unwrap();
    let request = reserve(&store, &quote, &next);
    assert_eq!(request.ordinal, 1);
    settle(&store, &request, false);
    assert_eq!(store.quote(&quote.id).unwrap().state, "completed");
}

#[test]
fn legacy_plans_still_stop_on_rejected_output_and_keep_their_serialized_identity() {
    let new = plan(2);
    let legacy = new
        .with_text_failure_policy(TextFailurePolicy::FailFast)
        .unwrap();
    let serialized = serde_json::to_value(&legacy).unwrap();
    assert!(serialized.get("text_failure_policy").is_none());
    let restored: PreparedJob = serde_json::from_value(serialized).unwrap();
    assert_eq!(legacy.digest().unwrap(), restored.digest().unwrap());
    assert_eq!(restored.text_failure_policy, TextFailurePolicy::FailFast);
    let (_directory, store) = super::tests::store();
    let (quote, approval) = approve(&store, restored);
    settle(&store, &reserve(&store, &quote, &approval), true);
    assert_eq!(store.quote(&quote.id).unwrap().state, "needs_review");
    assert!(store.reserve_next_scoped(&quote.id, &approval).is_err());
}

#[test]
fn skip_policy_survives_execution_changes_allows_translation_and_rejects_audio() {
    let original = plan(2);
    let changed = original
        .clone()
        .with_execution(original.execution.clone())
        .unwrap();
    assert_eq!(original.digest().unwrap(), changed.digest().unwrap());
    let mut tasks = original.requests.clone();
    let RequestTask::Vocabulary { cues, .. } = tasks.remove(0) else {
        unreachable!()
    };
    let translation = PreparedJob::new(
        original.title.clone(),
        original.project_id.clone(),
        original.credential_id.clone(),
        original.binding.clone(),
        vec![RequestTask::Translation {
            target_language: "ja".into(),
            cues,
            context_cues: vec![],
        }],
        original.execution.clone(),
    )
    .unwrap();
    assert!(translation
        .with_text_failure_policy(TextFailurePolicy::SkipRejected)
        .is_ok());

    let audio = PreparedJob::fixture(
        original.title,
        original.project_id,
        original.credential_id,
        original.binding,
        vec![RequestTask::AudioTranscription {
            language: "en".into(),
            audio: crate::AudioAttachment {
                path: "unused.flac".into(),
                sha256: crate::sha256_bytes(b"audio"),
                byte_len: 5,
                mime_type: "audio/flac".into(),
                source_start_ms: 0,
                duration_ms: 1000,
            },
        }],
    );
    assert!(audio
        .with_text_failure_policy(TextFailurePolicy::SkipRejected)
        .is_err());
}

#[test]
fn unsettled_or_over_budget_rejections_never_allow_the_next_request() {
    for block in ["unknown", "tokens", "usage", "paused", "cancelled"] {
        let (_directory, store) = super::tests::store();
        let (quote, approval) = approve(&store, plan(2));
        let request = reserve(&store, &quote, &approval);
        let mut usage = json!({"promptTokenCount": 10, "candidatesTokenCount": 10});
        match block {
            "unknown" => {
                store.mark_unknown(&request.attempt_id).unwrap();
            }
            _ => {
                match block {
                    "tokens" => {
                        usage["candidatesTokenCount"] =
                            json!(request.execution.max_output_tokens + 1)
                    }
                    "usage" => usage = json!({}),
                    "paused" => store.pause(&quote.id).unwrap(),
                    "cancelled" => store.cancel(&quote.id).unwrap(),
                    _ => unreachable!(),
                }
                store
                    .settle_rejected(&request, &usage, OutputFailureReason::InvalidFields)
                    .unwrap();
            }
        }
        assert_ne!(store.quote(&quote.id).unwrap().state, "approved", "{block}");
        assert!(
            store.reserve_next_scoped(&quote.id, &approval).is_err(),
            "{block}"
        );
    }
}

#[test]
fn known_usage_can_continue_within_the_approved_scope() {
    let (_directory, store) = super::tests::store();
    let original = plan(2);
    let execution = original.execution.clone();
    let quote = store
        .prepare(original.with_execution(execution).unwrap())
        .unwrap();
    let approval = store
        .approve_scope_with_retry(&quote.id, &quote.digest, true, None)
        .unwrap();
    let request = reserve(&store, &quote, &approval);
    store
        .settle_rejected(
            &request,
            &json!({"promptTokenCount":10,"candidatesTokenCount":10}),
            OutputFailureReason::InvalidFields,
        )
        .unwrap();
    assert_eq!(store.quote(&quote.id).unwrap().state, "approved");
    assert_eq!(reserve(&store, &quote, &approval).ordinal, 1);
}
