use super::*;
use crate::AiProvider;

fn provider_plan(provider: AiProvider) -> PreparedJob {
    let mut plan = super::tests::plan();
    plan.execution.provider = provider;
    if provider == AiProvider::Openai {
        plan.project_id = "openai".into();
        plan.execution.response_mode = crate::ResponseMode::Responses;
    }
    plan.refreeze()
}

#[test]
fn provider_pacing_lanes_do_not_share_cooldowns_for_the_same_profile_and_model() {
    let (_directory, store) = super::tests::store();
    let mut vertex = provider_plan(AiProvider::Vertex);
    vertex.project_id = "openai".into();
    let openai = provider_plan(AiProvider::Openai);
    // lane() is the actual lookup used by both reservation and final dispatch.
    let conn = store.connect().unwrap();
    conn.execute(
        "INSERT INTO ai_transcription_pacing(project_id,model_id,location,interval_ms,cooldown_until_ms,provider) VALUES (?,?,?,20000,?,'vertex')",
        params![vertex.project_id, vertex.execution.model_id, vertex.execution.location, TEST_NOW_MS + 90_000],
    ).unwrap();
    // Verify lookup behavior via the production pacing guard with real audio tasks.
    let task = RequestTask::TranscribePreview {
        language: "en".into(),
        audio: AudioAttachment {
            path: "unused.flac".into(),
            sha256: crate::sha256_bytes(b"fixture"),
            byte_len: 7,
            mime_type: "audio/flac".into(),
            source_start_ms: 0,
            duration_ms: 1000,
        },
    };
    vertex.requests = vec![task.clone()];
    let vertex = vertex.refreeze();
    let mut openai = openai;
    openai.requests = vec![task];
    openai.execution.response_mode = crate::ResponseMode::AudioTranscriptions;
    let openai = openai.refreeze();
    assert!(matches!(
        store.check_pacing(&conn, &vertex, 0, TEST_NOW_MS),
        Err(AiError::PacingWaiting(_))
    ));
    store.check_pacing(&conn, &openai, 0, TEST_NOW_MS).unwrap();
}

#[test]
fn reported_usage_and_unknown_outcomes_are_isolated_but_outbound_lane_is_global() {
    let (_directory, store) = super::tests::store();
    let vertex = store.prepare(provider_plan(AiProvider::Vertex)).unwrap();
    let openai = store.prepare(provider_plan(AiProvider::Openai)).unwrap();
    store.approve(&vertex.id, &vertex.digest).unwrap();
    store.approve(&openai.id, &openai.digest).unwrap();
    let first = store.reserve_next(&vertex.id).unwrap().unwrap();
    assert!(matches!(
        store.reserve_next(&openai.id),
        Err(AiError::InFlight)
    ));
    store.validate_dispatch(&first).unwrap();
    store.mark_unknown(&first.attempt_id).unwrap();
    let mut after_unknown = provider_plan(AiProvider::Openai);
    after_unknown.title = "Approval after Vertex unknown".into();
    let after_unknown = store.prepare(after_unknown).unwrap();
    store
        .approve(&after_unknown.id, &after_unknown.digest)
        .unwrap();
    let second = store.reserve_next(&openai.id).unwrap().unwrap();
    assert_eq!(
        store.summary().unwrap().unknown_attempts[0].job_id,
        vertex.id
    );
    let openai_usage = store.summary_for(AiProvider::Openai).unwrap();
    assert!(openai_usage.unknown_attempts.is_empty());
    assert_eq!(openai_usage.totals.started_sends, 0);
    assert_eq!(
        store
            .summary_for(AiProvider::Vertex)
            .unwrap()
            .totals
            .started_sends,
        1
    );
    store.release_unsent(&second.attempt_id, "fixture").unwrap();
    assert!(matches!(
        store.reapprove(&vertex.id, &vertex.digest),
        Err(AiError::UnknownOutcome)
    ));
    store.acknowledge_unknown(&first.attempt_id).unwrap();
    store.set_test_time(TEST_NOW_MS + 40 * 24 * 60 * 60 * 1000);
    assert!(store
        .summary_for(AiProvider::Vertex)
        .unwrap()
        .unknown_attempts
        .is_empty());
}

#[test]
fn completed_or_cancelled_job_does_not_block_creating_a_fresh_quote_for_same_plan() {
    let (_directory, store) = super::tests::store();
    let plan = super::tests::plan();
    let first = store.prepare(plan.clone()).unwrap();
    // Another prepare while still prepared reuses the unapproved quote.
    let reused = store.prepare(plan.clone()).unwrap();
    assert_eq!(first.id, reused.id);
    // Once cancelled or completed, preparing the same plan creates a fresh quote.
    store.cancel(&first.id).unwrap();
    let second = store.prepare(plan.clone()).unwrap();
    assert_ne!(first.id, second.id);
    assert_eq!(second.state, "prepared");
}

#[test]
fn version_two_evaluation_database_is_rejected_without_migration() {
    let (directory, store) = super::tests::store();
    let conn = store.connect().unwrap();
    conn.execute_batch("CREATE TABLE ai_validation_settings(id INTEGER); PRAGMA user_version=2;")
        .unwrap();
    drop(conn);
    assert!(AiStore::open(directory.path().join("ai.db")).is_err());
    assert_eq!(
        store
            .connect()
            .unwrap()
            .query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        2
    );
}
