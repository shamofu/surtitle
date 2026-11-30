use super::*;
use crate::sha256_bytes;
const AT: i64 = 1_788_825_600_000;
pub(super) fn plan() -> PreparedJob {
    PreparedJob::fixture(
        "Sample".into(),
        "sample-project".into(),
        "key1".into(),
        PreparationBinding {
            media_id: "media".into(),
            transcript_revision: "1".into(),
            source_sha256: sha256_bytes(b"source"),
            settings_sha256: sha256_bytes(b"settings"),
        },
        vec![RequestTask::Vocabulary {
            learning_language: "en".into(),
            explanation_language: "ja".into(),
            proficiency: None,
            cues: vec![SourceCue {
                id: "cue".into(),
                start_ms: 0,
                end_ms: 1000,
                text: "I look forward to it.".into(),
            }],
            context_cues: vec![],
            max_items: 5,
        }],
    )
}
pub(super) fn store() -> (tempfile::TempDir, AiStore) {
    let d = tempfile::tempdir().unwrap();
    let s = AiStore::open(d.path().join("ai.db")).unwrap();
    (d, s)
}
#[test]
fn default_store_cannot_approve_reserve_or_dispatch_a_validation_database() {
    for marker in [
        "ai_validation_settings",
        "ai_validation_campaigns",
        "ai_validation_campaign_jobs",
    ] {
        for stage in 0..3 {
            let (directory, store) = store();
            let quote = store.prepare(plan()).unwrap();
            if stage > 0 {
                store.approve(&quote.id, &quote.digest).unwrap();
            }
            let reserved = if stage == 2 {
                store.reserve_next(&quote.id).unwrap()
            } else {
                None
            };
            // A hand-authored marker is sufficient to prove that builds
            // without development-validation also reject this database.
            store
                .connect()
                .unwrap()
                .execute_batch(&format!("CREATE TABLE {marker} (id INTEGER)"))
                .unwrap();
            let reopened = AiStore::open(directory.path().join("ai.db")).unwrap();
            let before = serde_json::to_value(reopened.summary().unwrap()).unwrap();
            let result = match stage {
                0 => reopened.approve(&quote.id, &quote.digest),
                1 => reopened.reserve_next(&quote.id).map(|_| ()),
                _ => reopened.validate_dispatch(reserved.as_ref().unwrap()),
            };
            assert!(matches!(result, Err(AiError::ApprovalRequired)));
            assert_eq!(
                serde_json::to_value(reopened.summary().unwrap()).unwrap(),
                before
            );
            let dispatched: i64 = reopened
                .connect()
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM ai_attempts WHERE dispatched_at_ms IS NOT NULL",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(dispatched, 0);
        }
    }
}

#[cfg(feature = "development-validation")]
#[test]
fn untimed_diagnostic_cannot_use_an_ordinary_store_after_feature_unification() {
    let (_directory, store) = store();
    let source = plan();
    let request = RequestTask::TranscribeDiagnostic {
        language: "en".into(),
        audio: AudioAttachment {
            path: "unused.wav".into(),
            sha256: sha256_bytes(b"audio"),
            byte_len: 4,
            mime_type: "audio/wav".into(),
            source_start_ms: 0,
            duration_ms: 1000,
        },
    };
    let prepared = PreparedJob::fixture(
        source.title,
        source.project_id,
        source.credential_id,
        source.binding,
        vec![request],
    );
    let quote = store.prepare(prepared).unwrap();
    assert!(matches!(
        store.approve(&quote.id, &quote.digest),
        Err(AiError::ApprovalRequired)
    ));
    assert!(store.reserve_next(&quote.id).is_err());
}
#[test]
fn zero_is_unlimited_and_preparation_is_deduplicated() {
    let (_d, s) = store();
    let q = s.prepare_at(plan(), AT).unwrap();
    assert_eq!(q.id, s.prepare_at(plan(), AT).unwrap().id);
    s.approve_at(&q.id, &q.digest, AT, false).unwrap();
    assert!(s.reserve_next_at(&q.id, AT).unwrap().is_some());
}

#[test]
fn digest_and_expiry_are_enforced() {
    let (_d, s) = store();
    let q = s.prepare_at(plan(), AT).unwrap();
    assert!(s.approve_at(&q.id, "changed", AT, false).is_err());
    assert!(s
        .approve_at(&q.id, &q.digest, AT + 1_800_001, false)
        .is_err());
    assert!(matches!(
        s.approve_at(&q.id, &q.digest, AT + 60 * 24 * 60 * 60 * 1000, false),
        Err(AiError::ApprovalRequired)
    ));
}
#[test]
fn concurrent_claim_has_exactly_one_winner() {
    let (_d, s) = store();
    let q = s.prepare_at(plan(), AT).unwrap();
    s.approve_at(&q.id, &q.digest, AT, false).unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let s = s.clone();
            let id = q.id.clone();
            let b = barrier.clone();
            std::thread::spawn(move || {
                b.wait();
                s.reserve_next_at(&id, AT).is_ok()
            })
        })
        .collect();
    assert_eq!(
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .filter(|won| *won)
            .count(),
        1
    );
}
#[test]
fn restart_unknown_requires_two_explicit_steps_and_preserves_dispatch_history() {
    let (d, s) = store();
    let q = s.prepare_at(plan(), AT).unwrap();
    s.approve_at(&q.id, &q.digest, AT, false).unwrap();
    let r = s.reserve_next_at(&q.id, AT).unwrap().unwrap();
    s.validate_dispatch(&r).unwrap();
    let reopened = AiStore::open(d.path().join("ai.db")).unwrap();
    assert_eq!(reopened.recover_interrupted().unwrap(), 1);
    assert!(reopened.approve_at(&q.id, &q.digest, AT, true).is_err());
    reopened.acknowledge_unknown(&r.attempt_id).unwrap();
    assert!(reopened.reserve_next_at(&q.id, AT).is_err());
    reopened.approve_at(&q.id, &q.digest, AT, true).unwrap();
    let r2 = reopened
        .reserve_next_at(&q.id, AT + 15_000)
        .unwrap()
        .unwrap();
    assert_ne!(r.attempt_id, r2.attempt_id);
}
#[test]
fn successful_request_is_not_replayed_and_usage_settles_once() {
    let (_d, s) = store();
    let q = s.prepare_at(plan(), AT).unwrap();
    s.approve_at(&q.id, &q.digest, AT, false).unwrap();
    let r = s.reserve_next_at(&q.id, AT).unwrap().unwrap();
    let response = ParsedOutput::Vocabulary { items: vec![] };
    s.settle(&r.attempt_id, &serde_json::json!({}), Some(&response), None)
        .unwrap();
    assert!(s
        .settle(&r.attempt_id, &serde_json::json!({}), Some(&response), None)
        .is_err());
    assert_eq!(s.quote(&q.id).unwrap().state, "completed");
    assert!(s.approve_at(&q.id, &q.digest, AT, true).is_err());
}
#[test]
fn preview_requires_explicit_unqualified_scope_acknowledgement() {
    let (_d, s) = store();
    let mut p = plan();
    p.requests = vec![RequestTask::TranscribePreview {
        language: "en-US".into(),
        audio: AudioAttachment {
            path: "fixture.flac".into(),
            sha256: sha256_bytes(b"fixture"),
            byte_len: 7,
            mime_type: "audio/flac".into(),
            source_start_ms: 0,
            duration_ms: 1000,
        },
    }];
    let q = s.prepare_at(p.refreeze(), AT).unwrap();
    assert!(matches!(
        s.approve_scope(&q.id, &q.digest, false),
        Err(AiError::ApprovalRequired)
    ));
}

#[test]
fn summary_separates_actual_and_unresolved_after_acknowledging_unknown() {
    let (_d, s) = store();
    let q = s.prepare_at(plan(), AT).unwrap();
    s.approve_at(&q.id, &q.digest, AT, false).unwrap();
    let r = s.reserve_next_at(&q.id, AT).unwrap().unwrap();
    s.validate_dispatch(&r).unwrap();
    s.mark_unknown(&r.attempt_id).unwrap();
    s.acknowledge_unknown(&r.attempt_id).unwrap();
    assert!(s
        .release_unsent(&r.attempt_id, "cannot_release_reviewed_unknown")
        .is_err());
}

#[test]
fn delete_job_removes_saved_results_while_preserving_dispatch_history_and_blocking_active_or_unknown(
) {
    let (_d, s) = store();
    let q = s.prepare_at(plan(), AT).unwrap();
    s.approve_at(&q.id, &q.digest, AT, false).unwrap();
    // Running job cannot be deleted.
    assert!(s.delete_job(&q.id).is_err());
    let r = s.reserve_next_at(&q.id, AT).unwrap().unwrap();
    // In-flight attempt cannot be deleted.
    assert!(s.delete_job(&q.id).is_err());
    s.validate_dispatch(&r).unwrap();
    s.mark_unknown(&r.attempt_id).unwrap();
    // Unacknowledged unknown outcome cannot be deleted.
    assert!(s.delete_job(&q.id).is_err());
    s.acknowledge_unknown(&r.attempt_id).unwrap();
    assert_eq!(s.summary().unwrap().totals.started_sends, 1);
    // Once paused/needs_review and unknown acknowledged, deletion succeeds while preserving accounting.
    s.delete_job(&q.id).unwrap();
    assert!(!s.job_exists(&q.id).unwrap());
    assert!(s.prepared_job(&q.id).is_err());
    assert!(s.current_approval_id(&q.id).unwrap().is_none());
    assert!(!s
        .recoverable_transcript_applications()
        .unwrap()
        .contains(&q.id));
    assert!(s.list_jobs().unwrap().is_empty());
    assert_eq!(s.summary().unwrap().totals.started_sends, 1);
    // Deleting again is idempotent.
    s.delete_job(&q.id).unwrap();
}

#[test]
fn deleting_completed_payload_keeps_service_usage_across_restart() {
    let (directory, store) = store();
    let job = store.prepare_at(plan(), AT).unwrap();
    store.approve_at(&job.id, &job.digest, AT, false).unwrap();
    let request = store.reserve_next_at(&job.id, AT).unwrap().unwrap();
    store.validate_dispatch(&request).unwrap();
    let usage = serde_json::json!({"promptTokenCount": 61, "candidatesTokenCount": 12, "thoughtsTokenCount": 3});
    store
        .settle(
            &request.attempt_id,
            &usage,
            Some(&ParsedOutput::Vocabulary { items: vec![] }),
            None,
        )
        .unwrap();
    store.delete_job(&job.id).unwrap();
    let reopened = AiStore::open(directory.path().join("ai.db")).unwrap();
    assert!(reopened.list_jobs().unwrap().is_empty());
    let totals = reopened
        .summary_for(crate::AiProvider::Vertex)
        .unwrap()
        .totals;
    assert_eq!(
        (
            totals.started_sends,
            totals.token_reports,
            totals.input_tokens,
            totals.output_tokens
        ),
        (1, 1, 61, 15)
    );
    assert_eq!(
        reopened
            .summary_for(crate::AiProvider::Openai)
            .unwrap()
            .totals
            .started_sends,
        0
    );
}
