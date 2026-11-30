use super::*;
use crate::{AiProvider, MockProvider, MockScenario};

fn fixture(tasks: Vec<RequestTask>, mode: ResponseMode) -> Harness {
    let mut h = Harness::with_approval(tasks, vec![], false);
    let mut plan = h.store.prepared_job(&h.quote.id).unwrap();
    let mut execution = plan.execution.clone();
    execution.response_mode = mode;
    if matches!(
        mode,
        ResponseMode::Responses | ResponseMode::StreamResponses | ResponseMode::AudioTranscriptions
    ) {
        execution.provider = AiProvider::Openai;
        plan.project_id = "openai".into();
        execution.model_id = "gpt-offline-fixture".into();
    }
    h.quote = h
        .store
        .prepare(plan.with_execution(execution).unwrap())
        .unwrap();
    h
}

async fn run(
    h: &Harness,
    scenario: MockScenario,
    approval: &str,
) -> Result<Option<ExecutionResult>> {
    MockProvider::new(h.store.clone(), scenario, Arc::new(|_| {}))
        .execute_next_scoped_with_guard(&h.quote.id, approval, || Ok(()))
        .await
}

fn approve(h: &Harness) -> String {
    h.store
        .approve_scope_with_retry(&h.quote.id, &h.quote.digest, true, None)
        .unwrap()
}

#[tokio::test]
async fn mock_all_purposes_follow_selected_wire_mode_and_record_provider_usage() {
    let media = tempfile::tempdir().unwrap();
    let audio = transcript_task(media.path());
    let RequestTask::AudioTranscription {
        language,
        audio: clip,
    } = audio.clone()
    else {
        unreachable!()
    };
    let mut cases = vec![
        (ResponseMode::AudioTranscriptions, audio.clone()),
        (ResponseMode::StreamGenerateContent, audio),
        (
            ResponseMode::GenerateContent,
            RequestTask::TranscribePreview {
                language,
                audio: clip,
            },
        ),
    ];
    for mode in [
        ResponseMode::StreamGenerateContent,
        ResponseMode::Responses,
        ResponseMode::StreamResponses,
    ] {
        cases.push((mode, task()));
        cases.extend(
            openai_text_purpose_cases()
                .into_iter()
                .map(|(task, _)| (mode, task)),
        );
    }
    for (mode, request) in cases {
        let h = fixture(vec![request], mode);
        let approval = approve(&h);
        let output = run(&h, MockScenario::Success, &approval)
            .await
            .unwrap()
            .unwrap()
            .output;
        match output {
            ParsedOutput::Transcript { cues } => assert_eq!(cues[0].text, "Mock subtitle 1."),
            ParsedOutput::Translation { translations } => assert_eq!(translations[0].id, "cue-one"),
            ParsedOutput::Vocabulary { items } => assert_eq!(items[0].source_cue_ids, ["cue-one"]),
            #[cfg(feature = "development-validation")]
            ParsedOutput::UntimedTranscript { .. } => unreachable!(),
        }
        let usage = h
            .store
            .summary_for(h.quote.execution.provider)
            .unwrap()
            .totals;
        assert_eq!(usage.started_sends, 1);
        if mode == ResponseMode::AudioTranscriptions {
            assert_eq!(usage.audio_duration_ms, 1000);
        } else {
            assert_eq!(usage.token_reports, 1);
        }
    }
}

#[tokio::test]
async fn mock_only_dispatches_approved_work_and_distinguishes_missing_usage_from_unknown() {
    for scenario in [MockScenario::MissingUsage, MockScenario::UnknownOutcome] {
        let h = fixture(vec![task()], ResponseMode::StreamResponses);
        assert!(run(&h, scenario, "unapproved").await.is_err());
        assert_eq!(h.store.quote(&h.quote.id).unwrap().usage.started_sends, 0);
        let approval = approve(&h);
        let outcome = run(&h, scenario, &approval).await;
        let summary = h.store.summary_for(AiProvider::Openai).unwrap();
        assert_eq!(summary.totals.started_sends, 1);
        if scenario == MockScenario::MissingUsage {
            assert!(outcome.unwrap().is_some());
            assert_eq!(summary.totals.unreported_sends, 1);
            assert!(summary.unknown_attempts.is_empty());
        } else {
            assert!(matches!(outcome, Err(AiError::UnknownOutcome)));
            assert_eq!(summary.unknown_attempts.len(), 1);
            assert!(!matches!(run(&h, scenario, &approval).await, Ok(Some(_))));
            assert_eq!(h.store.quote(&h.quote.id).unwrap().usage.started_sends, 1);
        }
    }
}

#[tokio::test]
async fn mock_partial_failure_keeps_first_response_and_retry_recovery_uses_new_approval() {
    let h = fixture(vec![task(), task()], ResponseMode::StreamGenerateContent);
    h.store.set_pacing_interval_ms(0).unwrap();
    let approval = approve(&h);
    let scenario = MockScenario::PartialFailure;
    assert_eq!(
        run(&h, scenario, &approval).await.unwrap().unwrap().ordinal,
        0
    );
    let failure = run(&h, scenario, &approval).await;
    assert!(
        matches!(failure, Err(AiError::Provider(400))),
        "{failure:?}"
    );
    assert!(h.store.response(&h.quote.id, 0).unwrap().is_some());
    let next = h
        .store
        .reapprove_scope_with_retry(&h.quote.id, &h.quote.digest, true, None)
        .unwrap();
    assert_eq!(run(&h, scenario, &next).await.unwrap().unwrap().ordinal, 1);
    assert_eq!(h.store.quote(&h.quote.id).unwrap().usage.started_sends, 3);
}

#[tokio::test]
async fn mock_rate_limit_waits_for_the_approved_retry_before_succeeding() {
    let media = tempfile::tempdir().unwrap();
    let h = fixture(
        vec![transcript_task(media.path())],
        ResponseMode::AudioTranscriptions,
    );
    let policy = h
        .store
        .transcription_retry_policy(&h.quote.id)
        .unwrap()
        .unwrap();
    let approval = h
        .store
        .approve_scope_with_retry(&h.quote.id, &h.quote.digest, true, Some(policy.version))
        .unwrap();
    let scenario = MockScenario::RateLimitedOnce;
    assert!(matches!(
        run(&h, scenario, &approval).await,
        Err(AiError::RetryWaiting(_))
    ));
    assert!(matches!(
        run(&h, scenario, &approval).await,
        Err(AiError::RetryWaiting(_) | AiError::PacingWaiting(_))
    ));
    let now = h.store.now_ms();
    h.store.set_test_time(now + 300_000);
    assert!(run(&h, scenario, &approval).await.unwrap().is_some());
    assert_eq!(h.store.quote(&h.quote.id).unwrap().usage.started_sends, 2);
}

#[tokio::test]
async fn mock_in_flight_interruption_recovers_an_unknown_send_without_replaying_it() {
    let h = fixture(vec![task()], ResponseMode::StreamGenerateContent);
    let approval = approve(&h);
    let sending = Arc::new(tokio::sync::Notify::new());
    let observe = sending.clone();
    let mock = MockProvider::new(
        h.store.clone(),
        MockScenario::HoldResponse,
        Arc::new(move |event| {
            if event.stage == ExecutionStage::Sending {
                observe.notify_one();
            }
        }),
    );
    let job_id = h.quote.id.clone();
    let worker = tokio::spawn(async move {
        mock.execute_next_scoped_with_guard(&job_id, &approval, || Ok(()))
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), sending.notified())
        .await
        .unwrap();
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
    let store = AiStore::open(&h.transport.db_path).unwrap();
    store.recover_interrupted().unwrap();
    let summary = store.summary_for(AiProvider::Vertex).unwrap();
    assert_eq!(summary.unknown_attempts.len(), 1);
    assert_eq!(summary.totals.started_sends, 1);
    assert!(store.approve(&h.quote.id, &h.quote.digest).is_err());
    assert!(store.response(&h.quote.id, 0).unwrap().is_none());
}
