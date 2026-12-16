use super::*;
use crate::{ExampleQuery, OutputFailureReason, StudyScene};

fn cue(id: &str, start_ms: u64, text: &str) -> SourceCue {
    SourceCue {
        id: id.into(),
        start_ms,
        end_ms: start_ms + 500,
        text: text.into(),
    }
}

fn scenes() -> Vec<StudyScene> {
    vec![
        StudyScene {
            before: vec![
                cue("private-before-one", 0, "Before one."),
                cue("private-before-two", 500, "Before two."),
            ],
            cues: vec![
                cue("private-source-one", 1000, "We ended up"),
                cue("private-source-two", 1500, "having to walk home."),
            ],
            after: vec![
                cue("private-after-one", 2000, "After one."),
                cue("private-after-two", 2500, "After two."),
            ],
        },
        StudyScene {
            before: vec![],
            cues: vec![cue("private-source-three", 4000, "We ran out of milk.")],
            after: vec![],
        },
    ]
}

pub(super) fn study_task(focus: Option<&str>) -> RequestTask {
    let mut scenes = scenes();
    if focus.is_some() {
        scenes.truncate(1);
    }
    RequestTask::SceneStudy {
        learning_language: "en".into(),
        explanation_language: "ja".into(),
        proficiency: "B1".into(),
        scenes,
        focus: focus.map(str::to_owned),
    }
}

pub(super) fn decision_task(card: bool) -> RequestTask {
    RequestTask::Decision {
        learning_language: "en".into(),
        scenes: scenes(),
        card: card.then(|| ExampleQuery {
            card_id: "private-card-id".into(),
            term: "run out of".into(),
            meaning: "use up the available supply".into(),
            example: "We ran out of time.".into(),
        }),
    }
}

fn decision_reply() -> Value {
    json!({
        "answers":{
            "S2":{"type":"choice","choice":"a2","probabilities":{"a2":0.7,"b1":0.1,"c1":0.1,"other":0.1}},
            "S1":{"type":"choice","choice":"b1","probabilities":{"a2":0.05,"b1":0.85,"c1":0.05,"other":0.05}}
        },
        "usage":{"total_input_tokens":3625,"total_output_tokens":0,"total_tokens":3625,
                 "input_tokens_by_modality":[{"modality":"text","tokens":3625}]}
    })
}

fn decision_harness(reply: FakeResponse) -> Harness {
    Harness::with_response_mode(
        vec![decision_task(false)],
        vec![Ok(reply)],
        true,
        ResponseMode::Decisions,
    )
}

fn note(id: &str, quote: &str, term: &str, translation: &str) -> Value {
    json!({"id":id,"quote":quote,"term":term,"translation":translation,"meaning":"meaning","tip":"tip"})
}

fn study_reply(notes: Value) -> Value {
    let content = json!({"notes":notes}).to_string();
    json!({
        "candidates":[{"finishReason":"STOP","content":{"parts":[{"text":content}]}}],
        "usageMetadata":{"promptTokenCount":120,"candidatesTokenCount":45,"thoughtsTokenCount":7}
    })
}

#[test]
fn study_scene_joins_target_cues_for_the_language() {
    let scene = &scenes()[0];
    assert_eq!(scene.text("en"), "We ended up having to walk home.");
    for tag in ["ja", "ja-JP", "zh", "zh_Hant"] {
        assert_eq!(scene.text(tag), "We ended uphaving to walk home.");
    }
}

#[tokio::test]
async fn one_regular_study_send_keeps_full_context_and_returns_notes_in_scene_order() {
    let generated = study_reply(json!([
        note("S2", "ran out of", "run out of", "Translate second"),
        note("S1", "ended up having", "end up", "Translate first")
    ]));
    let h = Harness::with_tasks(
        vec![study_task(None)],
        vec![Ok(FakeResponse::json(generated))],
    );
    let result = h.execute().await.unwrap().unwrap();
    let ParsedOutput::SceneStudy { notes } = result.output else {
        panic!("Expected scene notes");
    };
    assert_eq!(notes[0].translation, "Translate first");
    assert_eq!(notes[0].quote, "ended up having");
    assert_eq!(notes[1].translation, "Translate second");
    let requests = h.transport.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].url.ends_with(":generateContent"));
    let body = &requests[0].body;
    let input =
        serde_json::from_str::<Value>(body["contents"][0]["parts"][0]["text"].as_str().unwrap())
            .unwrap();
    assert_eq!(
        input,
        json!({
            "learningLanguage":"en","explanationLanguage":"ja","proficiency":"B1",
            "scenes":[
                {"id":"S1","before":["Before one.","Before two."],"target":"We ended up having to walk home.","after":["After one.","After two."]},
                {"id":"S2","before":[],"target":"We ran out of milk.","after":[]}
            ]
        })
    );
    assert!(body.get("tools").is_none());
    assert_eq!(body["generationConfig"]["candidateCount"], 1);
    let usage = h.store.summary().unwrap().totals;
    assert_eq!(
        (usage.started_sends, usage.input_tokens, usage.output_tokens),
        (1, 120, 52)
    );
}

#[test]
fn study_notes_require_each_id_and_an_exact_target_quote() {
    let task = study_task(None);
    let first = note("S1", "ended up", "end up", "first");
    let second = note("S2", "ran out", "run out", "second");
    for invalid in [
        json!([first]),
        json!([first, first]),
        json!([first, second, note("S3", "made up", "make up", "third")]),
        json!([note("s1", "ended up", "end up", "first"), second]),
        json!([note("S1", "Before one.", "before", "first"), second]),
        json!([note("S1", "After two.", "after", "first"), second]),
        json!([note("S1", "ran out", "run out", "first"), second]),
        json!([note("S1", "Ended up", "end up", "first"), second]),
    ] {
        assert_eq!(
            parse_text_response(&task, &study_reply(invalid)).unwrap_err(),
            OutputFailureReason::InvalidSource
        );
    }
    let translation_only =
        json!({"id":"S1","translation":"only","quote":"","term":"","meaning":"","tip":""});
    assert!(parse_text_response(&task, &study_reply(json!([translation_only, second]))).is_ok());
    let mut partial = translation_only.clone();
    partial["tip"] = "unpaired tip".into();
    assert_eq!(
        parse_text_response(&task, &study_reply(json!([partial, second]))).unwrap_err(),
        OutputFailureReason::InvalidFields
    );
    let focused = study_task(Some("ended up"));
    assert!(parse_text_response(
        &focused,
        &study_reply(json!([note("S1", "ended up", "ended up", "first")]))
    )
    .is_ok());
    for invalid in [
        note("S1", "ended up", "end up", "first"),
        note("S1", "walk home", "ended up", "first"),
        translation_only,
    ] {
        assert!(parse_text_response(&focused, &study_reply(json!([invalid]))).is_err());
    }
}

#[test]
fn decisions_are_frozen_as_zero_output_target_only_requests() {
    for with_card in [false, true] {
        let task = decision_task(with_card);
        let plan = PreparedJob::fixture(
            "Decision".into(),
            "fixture-project".into(),
            "credential".into(),
            PreparationBinding {
                media_id: "media".into(),
                transcript_revision: "revision".into(),
                source_sha256: sha256_bytes(b"source"),
                settings_sha256: sha256_bytes(b"settings"),
            },
            vec![task],
        );
        assert_eq!(plan.total_output_tokens(), 0);
        assert_eq!(
            plan.request_scopes().unwrap()[0].model,
            crate::DECISION_MODEL
        );
        let body = plan.request_body_snapshot(0).unwrap();
        assert_eq!(body["model"], crate::DECISION_MODEL);
        let input: Value = serde_json::from_str(body["input"].as_str().unwrap()).unwrap();
        assert_eq!(
            input["sentences"],
            json!([
                {"id":"S1","text":"We ended up having to walk home."},
                {"id":"S2","text":"We ran out of milk."}
            ])
        );
        let serialized = body.to_string();
        for excluded in [
            "Before one.",
            "After two.",
            "private-card-id",
            "private-source-one",
            "generationConfig",
            "tools",
        ] {
            assert!(!serialized.contains(excluded));
        }
        assert_eq!(body["questions"]["S1"]["type"], "choice");
        assert!(body["questions"]["S2"]["instructions"]
            .as_str()
            .unwrap()
            .contains("S2"));
        let category = if with_card { "match" } else { "b1" };
        assert!(body["questions"]["S1"]["criteria"][category]
            .as_str()
            .is_some());
        assert!(input["criteria"][category].as_str().is_some());
        assert_eq!(input.get("term").is_some(), with_card);
        let mut tampered = serde_json::to_value(&plan).unwrap();
        let questions = tampered["frozen_requests"][0]["questions"]
            .as_object_mut()
            .unwrap();
        let first = questions.remove("S1").unwrap();
        questions.insert("S3".into(), first);
        assert!(serde_json::from_value::<PreparedJob>(tampered)
            .unwrap()
            .validate()
            .is_err());
        assert!(plan
            .clone()
            .with_execution(crate::ExecutionConfig::decisions("us-central1".into()))
            .is_err());
        let mut generated = crate::ExecutionConfig::for_task(&study_task(None));
        generated.model_id = "unlisted-model".into();
        assert!(plan.with_execution(generated).is_err());
    }
    for (location, host) in [
        ("global", "aiplatform.googleapis.com"),
        ("us", "aiplatform.us.rep.googleapis.com"),
        ("eu", "aiplatform.eu.rep.googleapis.com"),
    ] {
        assert_eq!(
            crate::ExecutionConfig::decisions(location.into())
                .endpoint("fixture-project")
                .unwrap(),
            format!(
                "https://{host}/v1beta1/projects/fixture-project/locations/{location}/decisions"
            )
        );
    }
    let mut config = crate::ExecutionConfig::for_task(&study_task(None));
    config.model_id = "unlisted-model".into();
    assert!(config.validate().is_ok());
    config.max_output_tokens = 0;
    assert!(config.validate().is_err());
}

#[test]
fn decision_rejects_extra_and_missing_answers_and_invalid_probability_values() {
    let task = decision_task(false);
    let mut responses = Vec::new();
    let mut wrong_id = decision_reply();
    let answers = wrong_id["answers"].as_object_mut().unwrap();
    let first = answers.remove("S1").unwrap();
    answers.insert("S3".into(), first);
    responses.push(wrong_id);
    let mut missing = decision_reply();
    missing["answers"].as_object_mut().unwrap().remove("S2");
    responses.push(missing);
    for (field, value) in [
        ("type", json!("score")),
        ("choice", json!("A2")),
        ("choice", json!("other")),
        ("probabilities", json!({"a2":0.05,"b1":0.95})),
        (
            "probabilities",
            json!({"a2":0.05,"b1":0.95,"c1":0,"other":0,"unknown":0}),
        ),
        (
            "probabilities",
            json!({"a2":0.05,"b1":0.85,"c1":0.0,"other":0.0}),
        ),
        (
            "probabilities",
            json!({"a2":-0.05,"b1":1.05,"c1":0.0,"other":0.0}),
        ),
        (
            "probabilities",
            json!({"a2":0.05,"b1":"NaN","c1":0.05,"other":0.05}),
        ),
    ] {
        let mut response = decision_reply();
        response["answers"]["S1"][field] = value;
        responses.push(response);
    }
    for response in responses {
        assert!(parse_response(&task, &response).is_err(), "{response}");
    }
}

#[tokio::test]
async fn decision_review_and_accounting_distinguish_provider_and_transport_failures() {
    let mut blocked = decision_reply();
    blocked["answers"] = json!({});
    blocked["prompt_feedback"] =
        json!({"block_reason":"safety","block_reason_message":FAKE_PROVIDER_SECRET});
    let mut invalid = decision_reply();
    invalid["answers"]["S1"]["choice"] = json!(FAKE_PROVIDER_SECRET);
    for (response, reason) in [
        (blocked.clone(), OutputFailureReason::Blocked),
        (invalid, OutputFailureReason::InvalidFields),
    ] {
        let h = decision_harness(FakeResponse::json(response));
        let error = h.execute().await.unwrap_err();
        assert!(matches!(error,AiError::OutputRejected(actual) if actual == reason));
        assert!(!error.to_string().contains(FAKE_PROVIDER_SECRET));
        let quote = h.store.quote(&h.quote.id).unwrap();
        assert_eq!(quote.state, "needs_review");
        assert_eq!(quote.usage.input_tokens, 3625);
        assert_eq!(quote.usage.output_tokens, 0);
        assert!(h.store.response(&h.quote.id, 0).unwrap().is_none());
        assert!(h.execute().await.is_err());
        assert_eq!(h.sends(), 1);
    }
    let h = decision_harness(FakeResponse::bytes(400, b"bad request".to_vec()));
    assert!(matches!(h.execute().await, Err(AiError::Provider(400))));
    assert_eq!(h.store.quote(&h.quote.id).unwrap().usage.input_tokens, 0);
    assert!(h.store.summary().unwrap().unknown_attempts.is_empty());

    let mut missing_usage = decision_reply();
    missing_usage.as_object_mut().unwrap().remove("usage");
    decision_harness(FakeResponse::json(missing_usage))
        .assert_received_without_usage()
        .await;
    blocked.as_object_mut().unwrap().remove("usage");
    let blocked_unknown = decision_harness(FakeResponse::json(blocked));
    assert!(matches!(
        blocked_unknown.execute().await,
        Err(AiError::UnknownOutcome)
    ));
    blocked_unknown.assert_unknown();

    for usage in [
        json!({"total_input_tokens":1}),
        json!({"total_input_tokens":1,"total_output_tokens":1}),
        json!({"total_input_tokens":10,"total_output_tokens":0,"total_tokens":11}),
        json!({"total_input_tokens":"1","total_output_tokens":0}),
    ] {
        let mut invalid_usage = decision_reply();
        invalid_usage["usage"] = usage;
        let h = decision_harness(FakeResponse::json(invalid_usage));
        assert!(matches!(h.execute().await, Err(AiError::UnknownOutcome)));
        h.assert_unknown();
    }
    let mut interrupted = FakeResponse::json(decision_reply());
    interrupted.chunks.push_back(Err(()));
    let h = decision_harness(interrupted);
    assert!(matches!(h.execute().await, Err(AiError::UnknownOutcome)));
    h.assert_unknown();
}

#[tokio::test]
async fn decisions_post_frozen_payload_and_settle_through_local_http() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    struct LocalHttp {
        origin: String,
        client: reqwest::Client,
    }

    impl Transport for LocalHttp {
        type Response = reqwest::Response;

        async fn send(
            &self,
            request: &ReservedRequest,
            url: &str,
            token: &str,
            body: &Value,
        ) -> std::result::Result<Self::Response, ()> {
            let path = url
                .strip_prefix("https://aiplatform.googleapis.com")
                .expect("fixture only forwards the global Decisions URL to localhost");
            self.client
                .send(request, &format!("{}{path}", self.origin), token, body)
                .await
        }
    }

    let h = Harness::with_response_mode(
        vec![decision_task(false)],
        vec![],
        false,
        ResponseMode::Decisions,
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let transport = LocalHttp {
        origin: format!("http://{}", listener.local_addr().unwrap()),
        client: reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap(),
    };

    assert!(matches!(
        execute_with_io(&h.store, &h.auth, &transport, &h.quote.id, || Ok(())).await,
        Err(AiError::ApprovalRequired)
    ));
    assert_eq!(h.auth.calls.load(Ordering::SeqCst), 0);
    h.store.approve(&h.quote.id, &h.quote.digest).unwrap();

    let db_path = h.transport.db_path.clone();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut request = BufReader::new(&mut stream);
        let mut method = String::new();
        request.read_line(&mut method).unwrap();
        assert_eq!(
            method.trim_end(),
            "POST /v1beta1/projects/fixture-project/locations/global/decisions HTTP/1.1"
        );
        let mut headers = std::collections::BTreeMap::new();
        loop {
            let mut line = String::new();
            assert_ne!(request.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            let (key, value) = line.split_once(':').unwrap();
            headers.insert(key.to_ascii_lowercase(), value.trim().to_owned());
        }
        assert_eq!(headers["authorization"], format!("Bearer {FAKE_TOKEN}"));
        assert_eq!(headers["x-goog-user-project"], "fixture-project");
        let mut body = vec![0; headers["content-length"].parse().unwrap()];
        request.read_exact(&mut body).unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();

        let connection = Connection::open(db_path).unwrap();
        let dispatched: bool = connection
            .query_row(
                "SELECT dispatched_at_ms IS NOT NULL FROM ai_attempts WHERE state='reserved'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(dispatched);

        let response = decision_reply().to_string();
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
        body
    });
    let result = execute_with_io(&h.store, &h.auth, &transport, &h.quote.id, || Ok(()))
        .await
        .unwrap()
        .unwrap();
    let request_body = server.join().unwrap();
    let plan = h.store.prepared_job(&h.quote.id).unwrap();
    assert_eq!(&request_body, plan.request_body_snapshot(0).unwrap());
    let ParsedOutput::Decision { choices } = result.output else {
        panic!("Expected decision output");
    };
    assert_eq!(
        choices
            .iter()
            .map(|scene| scene.choice.as_str())
            .collect::<Vec<_>>(),
        ["b1", "a2"]
    );
    assert_eq!(choices[0].probabilities["b1"], 0.85);
    let quote = h.store.quote(&h.quote.id).unwrap();
    assert_eq!(quote.state, "completed");
    assert_eq!(
        quote.usage,
        crate::UsageTotals {
            started_sends: 1,
            token_reports: 1,
            input_tokens: 3625,
            output_tokens: 0,
            unreported_sends: 0,
        }
    );
    assert!(h.store.response(&h.quote.id, 0).unwrap().is_some());
    assert!(matches!(
        execute_with_io(&h.store, &h.auth, &transport, &h.quote.id, || Ok(())).await,
        Ok(None) | Err(AiError::ApprovalRequired)
    ));
    assert_eq!(h.auth.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn study_history_is_media_scoped_ordered_and_excludes_pending_and_deleted_results() {
    let generated = study_reply(json!([
        note("S1", "ended up", "end up", "first"),
        note("S2", "ran out", "run out", "second")
    ]));
    let h = Harness::with_tasks(
        vec![study_task(None)],
        vec![Ok(FakeResponse::json(generated))],
    );
    h.execute().await.unwrap().unwrap();
    let study = h.store.prepared_job(&h.quote.id).unwrap();
    let binding = study.binding.clone();
    let prepare = |title: &str, binding, requests| {
        h.store
            .prepare(PreparedJob::fixture(
                title.into(),
                study.project_id.clone(),
                study.credential_id.clone(),
                binding,
                requests,
            ))
            .unwrap()
    };
    h.store.set_test_time(h.quote.created_at_ms + 60_000);
    let pending = prepare("pending", binding.clone(), vec![study_task(None)]);
    assert!(!pending.id.is_empty());
    let mut other = binding.clone();
    other.media_id = "another-media".into();
    let unrelated = prepare("other", other, vec![task()]);
    let older = prepare("legacy", binding.clone(), vec![task()]);
    h.store.set_test_time(h.quote.created_at_ms + 120_000);
    let deleted = prepare("deleted", binding.clone(), vec![decision_task(false)]);
    let complete = |quote: &JobQuote, output: &ParsedOutput| {
        h.store.approve(&quote.id, &quote.digest).unwrap();
        let reservation = h.store.reserve_next(&quote.id).unwrap().unwrap();
        h.store.validate_dispatch(&reservation).unwrap();
        h.store
            .settle_valid_output(&reservation.attempt_id, None, output)
            .unwrap();
    };
    complete(&unrelated, &ParsedOutput::Vocabulary { items: vec![] });
    h.store.set_test_time(h.quote.created_at_ms + 180_000);
    complete(&older, &ParsedOutput::Vocabulary { items: vec![] });
    h.store.set_test_time(h.quote.created_at_ms + 240_000);
    let output = parse_response(&decision_task(false), &decision_reply()).unwrap();
    complete(&deleted, &output);
    h.store
        .retire_jobs(std::slice::from_ref(&deleted.id), None, None, false)
        .unwrap();
    h.store.set_test_time(h.quote.created_at_ms + 300_000);
    let newest = prepare("new decision", binding, vec![decision_task(false)]);
    complete(&newest, &output);

    let history = h.store.study_history("fixture-media").unwrap();
    assert_eq!(
        history.iter().map(|(id, _, _)| id).collect::<Vec<_>>(),
        [&newest.id, &older.id, &h.quote.id]
    );
    let [(_, _, decision), (_, _, legacy), (_, _, study)] = history.as_slice() else {
        unreachable!()
    };
    assert!(matches!(
        decision.as_slice(),
        [(0, ParsedOutput::Decision { .. })]
    ));
    assert!(matches!(
        legacy.as_slice(),
        [(0, ParsedOutput::Vocabulary { .. })]
    ));
    assert!(matches!(
        study.as_slice(),
        [(0, ParsedOutput::SceneStudy { .. })]
    ));

    Connection::open(&h.transport.db_path)
        .unwrap()
        .execute(
            "UPDATE ai_jobs SET digest='changed' WHERE id=?1",
            [&newest.id],
        )
        .unwrap();
    assert!(matches!(
        h.store.study_history("fixture-media"),
        Err(AiError::PreparationChanged)
    ));
}
