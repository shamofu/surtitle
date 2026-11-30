use super::{tests::*, *};
use std::time::Duration;

fn counts(s: &AiStore) -> (u32, u32) {
    s.connect()
        .unwrap()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM ai_jobs),(SELECT COUNT(*) FROM ai_attempts)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap()
}

fn approve_one(s: &AiStore) -> JobQuote {
    let quote = s.prepare(plan()).unwrap();
    s.approve(&quote.id, &quote.digest).unwrap();
    quote
}

fn settle_success(s: &AiStore, r: &ReservedRequest) {
    s.settle(
        &r.attempt_id,
        &serde_json::json!({"test":true}),
        Some(&ParsedOutput::Vocabulary { items: vec![] }),
        None,
    )
    .unwrap();
}

#[test]
fn two_distinct_jobs_cannot_claim_simultaneously() {
    let (_dir, s) = store();
    let a = approve_one(&s);
    let mut p = plan();
    p.title = "Independent second job".into();
    let b = s.prepare(p).unwrap();
    s.approve(&b.id, &b.digest).unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let threads: Vec<_> = [a.id, b.id]
        .into_iter()
        .map(|id| {
            let s = s.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                s.reserve_next(&id)
            })
        })
        .collect();
    let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(
        results.iter().filter(|r| matches!(r, Ok(Some(_)))).count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, Err(AiError::InFlight)))
            .count(),
        1
    );
    assert_eq!(counts(&s), (2, 1));
}

#[test]
fn invalid_preparation_digest_and_expired_quote_never_create_reservations() {
    let (_dir, s) = store();
    let mut invalid = plan();
    invalid.requests.clear();
    assert!(s.prepare(invalid).is_err());
    assert_eq!(counts(&s), (0, 0));
    let q = s.prepare(plan()).unwrap();
    assert!(matches!(
        s.approve(&q.id, "different"),
        Err(AiError::ApprovalRequired)
    ));
    s.set_test_time(q.quote_expires_at_ms + 1);
    assert!(matches!(
        s.approve(&q.id, &q.digest),
        Err(AiError::ApprovalRequired)
    ));
    assert_eq!(counts(&s).1, 0);
    s.set_test_time(TEST_NOW_MS);
    let mut changed = plan();
    changed.title = "Changed without a new quote".into();
    s.connect()
        .unwrap()
        .execute(
            "UPDATE ai_jobs SET plan_json=? WHERE id=?",
            params![serde_json::to_string(&changed).unwrap(), q.id],
        )
        .unwrap();
    assert!(s.approve(&q.id, &q.digest).is_err());
    assert_eq!(counts(&s).1, 0);
}

#[test]
fn dispatch_rechecks_state_and_reservation_identity() {
    for scenario in ["pause", "cancel", "released", "task", "identity"] {
        let (_dir, s) = store();
        let q = approve_one(&s);
        let mut r = s.reserve_next(&q.id).unwrap().unwrap();
        s.validate_dispatch(&r).unwrap();
        match scenario {
            "pause" => s.pause(&q.id).unwrap(),
            "cancel" => s.cancel(&q.id).unwrap(),
            "released" => s.release_unsent(&r.attempt_id, "preflight").unwrap(),
            "task" => {
                if let RequestTask::Vocabulary { max_items, .. } = &mut r.task {
                    *max_items += 1;
                }
            }
            _ => r.attempt_id = "not-the-reserved-attempt".into(),
        }
        assert!(s.validate_dispatch(&r).is_err(), "scenario {scenario}");
        assert_eq!(counts(&s).1, 1);
    }
}

#[test]
fn approved_long_job_survives_quote_review_window_without_new_approval() {
    let (_dir, s) = store();
    let q = approve_one(&s);
    s.set_test_time(TEST_NOW_MS + 6 * 60 * 60 * 1000);
    let r = s.reserve_next(&q.id).unwrap().unwrap();
    s.validate_dispatch(&r).unwrap();
    s.set_test_time(TEST_NOW_MS + 60 * 24 * 60 * 60 * 1000);
    s.validate_dispatch(&r).unwrap();
}

#[test]
fn both_audio_adapters_require_explicit_scope_and_cannot_forge_approval_state() {
    for preview in [true, false] {
        let (_dir, s) = store();
        let mut p = plan();
        let audio = AudioAttachment {
            path: "never-read.flac".into(),
            sha256: crate::sha256_bytes(b"fixture"),
            byte_len: 7,
            mime_type: "audio/flac".into(),
            source_start_ms: 0,
            duration_ms: 1000,
        };
        p.requests = vec![if preview {
            RequestTask::TranscribePreview {
                language: "en-US".into(),
                audio,
            }
        } else {
            RequestTask::AudioTranscription {
                language: "en-US".into(),
                audio,
            }
        }];
        let q = s.prepare(p.refreeze()).unwrap();
        assert!(matches!(
            s.approve_scope(&q.id, &q.digest, false),
            Err(AiError::ApprovalRequired)
        ));
        assert_eq!(counts(&s).1, 0);
        // Persisted state from an earlier application cannot bypass qualification.
        s.connect()
            .unwrap()
            .execute("UPDATE ai_jobs SET state='approved' WHERE id=?", [&q.id])
            .unwrap();
        assert!(matches!(
            s.reserve_next(&q.id),
            Err(AiError::ApprovalRequired)
        ));
        assert_eq!(counts(&s).1, 0);
    }
}

#[test]
fn restart_requires_approval_even_without_an_interrupted_request() {
    let (dir, s) = store();
    let q = approve_one(&s);
    let reopened = AiStore::open(dir.path().join("ai.db")).unwrap();
    assert_eq!(reopened.recover_interrupted().unwrap(), 0);
    assert_eq!(reopened.quote(&q.id).unwrap().state, "needs_review");
    assert!(matches!(
        reopened.reserve_next(&q.id),
        Err(AiError::ApprovalRequired)
    ));
    assert!(matches!(
        reopened.approve(&q.id, &q.digest),
        Err(AiError::ApprovalRequired)
    ));
    reopened.refresh_quote(&q.id).unwrap();
    reopened.reapprove(&q.id, &q.digest).unwrap();
    assert!(reopened.reserve_next(&q.id).unwrap().is_some());
}

#[test]
fn cancelled_jobs_stay_cancelled_and_reviewed_success_cannot_be_resent() {
    let (_dir, s) = store();
    let q = approve_one(&s);
    s.cancel(&q.id).unwrap();
    s.pause(&q.id).unwrap();
    s.require_review(&q.id, "late source event").unwrap();
    assert_eq!(s.quote(&q.id).unwrap().state, "cancelled");
    assert!(s.reapprove(&q.id, &q.digest).is_err());
    let mut p = plan();
    p.title = "Completed".into();
    let completed = s.prepare(p).unwrap();
    s.approve(&completed.id, &completed.digest).unwrap();
    let r = s.reserve_next(&completed.id).unwrap().unwrap();
    settle_success(&s, &r);
    s.require_review(&completed.id, "late source event")
        .unwrap();
    assert_eq!(s.quote(&completed.id).unwrap().state, "needs_review");
    assert!(s.reapprove(&completed.id, &completed.digest).is_err());
    assert_eq!(s.quote(&completed.id).unwrap().completed_requests, 1);
    assert!(s.response(&completed.id, 0).unwrap().is_some());
}

#[test]
fn unknown_cannot_be_released_as_unsent() {
    let (_dir, s) = store();
    let q = approve_one(&s);
    let r = s.reserve_next(&q.id).unwrap().unwrap();
    s.mark_unknown(&r.attempt_id).unwrap();
    assert!(matches!(
        s.release_unsent(&r.attempt_id, "late preflight"),
        Err(AiError::UnknownOutcome)
    ));
}

#[test]
fn successful_inflight_result_keeps_pause_cancel_and_review_decisions() {
    for state in ["paused", "cancelled", "needs_review"] {
        let (_dir, s) = store();
        let q = approve_one(&s);
        let r = s.reserve_next(&q.id).unwrap().unwrap();
        match state {
            "paused" => s.pause(&q.id).unwrap(),
            "cancelled" => s.cancel(&q.id).unwrap(),
            _ => s.require_review(&q.id, "native source changed").unwrap(),
        }
        settle_success(&s, &r);
        let quote = s.quote(&q.id).unwrap();
        assert_eq!(quote.state, state);
        assert_eq!(quote.completed_requests, 1);
        assert!(s.response(&q.id, 0).unwrap().is_some());
        assert!(s.reapprove(&q.id, &q.digest).is_err());
    }
}

/// Executed only as a subprocess by the checkpoint test below. The parent kills
/// this process after a durable operation, without running SQLite/Rust destructors.
#[test]
#[ignore = "subprocess helper, invoked with an isolated temporary database"]
fn process_checkpoint_child() {
    let Some(root) = std::env::var_os("SURTITLE_LEDGER_CHECKPOINT_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let phase = std::env::var("SURTITLE_LEDGER_CHECKPOINT_PHASE").unwrap();
    let s = AiStore::open(root.join("ai.db")).unwrap();
    let q = approve_one(&s);
    let r = s.reserve_next(&q.id).unwrap().unwrap();
    match phase.as_str() {
        "reserved" => s.validate_dispatch(&r).unwrap(),
        "released" => s.release_unsent(&r.attempt_id, "known unsent").unwrap(),
        "settled" => settle_success(&s, &r),
        _ => panic!("Unexpected checkpoint"),
    }
    let marker = serde_json::json!({ "job": q.id, "digest": q.digest,
        "attempt": r.attempt_id });
    std::fs::write(
        root.join("ready.json.part"),
        serde_json::to_vec(&marker).unwrap(),
    )
    .unwrap();
    std::fs::rename(root.join("ready.json.part"), root.join("ready.json")).unwrap();
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[test]
fn killed_process_reopens_durable_reserved_released_and_settled_checkpoints() {
    use std::process::{Command, Stdio};
    for phase in ["reserved", "released", "settled"] {
        let dir = tempfile::tempdir().unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "ledger::fault_tests::process_checkpoint_child",
                "--ignored",
                "--nocapture",
            ])
            .env("SURTITLE_LEDGER_CHECKPOINT_ROOT", dir.path())
            .env("SURTITLE_LEDGER_CHECKPOINT_PHASE", phase)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let marker = dir.path().join("ready.json");
        while !marker.exists() && std::time::Instant::now() < deadline {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("Checkpoint child exited: {status}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(marker.exists(), "Child never reached checkpoint {phase}");
        let checkpoint: serde_json::Value =
            serde_json::from_slice(&std::fs::read(marker).unwrap()).unwrap();
        let s = AiStore::open(dir.path().join("ai.db")).unwrap();
        let job = checkpoint["job"].as_str().unwrap();
        let digest = checkpoint["digest"].as_str().unwrap();
        let recovered = s.recover_interrupted().unwrap();
        let quote = s.quote(job).unwrap();
        assert_eq!(counts(&s).1, 1);
        assert_eq!(recovered, u64::from(phase == "reserved"));
        match phase {
            "reserved" => {
                assert_eq!(s.summary().unwrap().unknown_attempts.len(), 1);
                assert!(s.reapprove(job, digest).is_err());
                s.acknowledge_unknown(checkpoint["attempt"].as_str().unwrap())
                    .unwrap();
                assert!(s.reserve_next(job).is_err());
                s.set_test_time(TEST_NOW_MS + 15_000);
                s.reapprove(job, digest).unwrap();
                assert!(s.reserve_next(job).unwrap().is_some());
            }
            "released" => {
                assert!(s.reserve_next(job).is_err());
                s.set_test_time(TEST_NOW_MS + 15_000);
                s.reapprove(job, digest).unwrap();
                assert!(s.reserve_next(job).unwrap().is_some());
            }
            "settled" => {
                assert_eq!(quote.state, "completed");
                assert!(s.response(job, 0).unwrap().is_some());
                assert!(s.reapprove(job, digest).is_err());
                assert!(s.reserve_next(job).is_err());
            }
            _ => unreachable!(),
        }
    }
}
