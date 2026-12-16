use super::*;
use crate::{sha256_bytes, AiStore, AudioAttachment, PreparationBinding, PreparedJob, SourceCue};

mod feature_composition;

fn task() -> RequestTask {
    RequestTask::Translation {
        target_language: "ja".into(),
        cues: vec![SourceCue {
            id: "cue-1".into(),
            start_ms: 0,
            end_ms: 1000,
            text: "Hello.".into(),
        }],
        context_cues: vec![],
    }
}
fn binding() -> PreparationBinding {
    PreparationBinding {
        media_id: "media".into(),
        transcript_revision: "one".into(),
        source_sha256: sha256_bytes(b"source"),
        settings_sha256: sha256_bytes(b"settings"),
    }
}
fn config() -> ExecutionConfig {
    ExecutionConfig {
        model_id: "gemini-unlisted-future-preview".into(),
        location: "asia-northeast1".into(),
        max_output_tokens: 2048,
        thinking: ThinkingConfig::Omit,
        response_mode: ResponseMode::GenerateContent,
        vertex_audio_policy: None,
    }
}

#[test]
fn vertex_whole_audio_policy_is_frozen_and_admits_long_attachments() {
    let task = vertex_audio_task(
        VertexAudioPolicy::AudioUnderstandingFileV1,
        13_000_000,
        360_001,
    );
    assert!(task.validate().is_err());
    let mut value = serde_json::to_value(config()).unwrap();
    value["vertex_audio_policy"] = json!("audio_understanding_file_v1");
    let execution: ExecutionConfig = serde_json::from_value(value).unwrap();
    let plan = PreparedJob::new(
        "Whole".into(),
        "fixture-project".into(),
        "credential".into(),
        binding(),
        vec![task],
        execution,
    )
    .unwrap();
    assert_eq!(plan.request_scopes().unwrap()[0].audio_duration_ms, 360_001);
    let encoded = serde_json::to_vec(&plan).unwrap();
    let restored: PreparedJob = serde_json::from_slice(&encoded).unwrap();
    restored.validate().unwrap();
    assert_eq!(serde_json::to_vec(&restored).unwrap(), encoded);
    assert_eq!(restored.digest().unwrap(), plan.digest().unwrap());
    let draft = PreparedJob::local_audio_draft_with_policy(
        "Whole".into(),
        binding(),
        plan.requests.clone(),
        plan.execution.vertex_audio_policy,
    )
    .unwrap();
    assert_eq!(
        draft.execution.vertex_audio_policy,
        plan.execution.vertex_audio_policy
    );
    assert!(draft.validate().is_err());
    assert!(restored.with_execution(config()).is_err());
}

fn vertex_audio_task(policy: VertexAudioPolicy, byte_len: u64, duration_ms: u64) -> RequestTask {
    let audio = AudioAttachment {
        path: "frozen-audio.flac".into(),
        sha256: sha256_bytes(b"audio"),
        byte_len,
        mime_type: "audio/flac".into(),
        source_start_ms: 0,
        duration_ms,
    };
    match policy {
        VertexAudioPolicy::TranscribeFileV1 => RequestTask::TranscribePreview {
            language: "en".into(),
            audio,
        },
        VertexAudioPolicy::AudioUnderstandingFileV1 => RequestTask::AudioTranscription {
            language: "en".into(),
            audio,
        },
    }
}

#[test]
fn vertex_file_policy_enforces_duration_bytes_and_task_before_quote() {
    for policy in [
        VertexAudioPolicy::TranscribeFileV1,
        VertexAudioPolicy::AudioUnderstandingFileV1,
    ] {
        let limits = policy.limits();
        let mut execution = config();
        execution.vertex_audio_policy = Some(policy);
        let audio = vertex_audio_task(policy, limits.maximum_bytes, limits.maximum_duration_ms);
        audio.validate_with_execution(&execution).unwrap();
        assert!(audio.validate().is_err());
        for invalid in [
            vertex_audio_task(policy, limits.maximum_bytes + 1, limits.maximum_duration_ms),
            vertex_audio_task(policy, limits.maximum_bytes, limits.maximum_duration_ms + 1),
            task(),
            vertex_audio_task(
                match policy {
                    VertexAudioPolicy::TranscribeFileV1 => {
                        VertexAudioPolicy::AudioUnderstandingFileV1
                    }
                    VertexAudioPolicy::AudioUnderstandingFileV1 => {
                        VertexAudioPolicy::TranscribeFileV1
                    }
                },
                5,
                1000,
            ),
        ] {
            assert!(PreparedJob::new(
                "Rejected".into(),
                "fixture-project".into(),
                "credential".into(),
                binding(),
                vec![invalid],
                execution.clone()
            )
            .is_err());
        }
    }
}

#[test]
fn vertex_file_policy_accounts_for_the_actual_frozen_json_envelope() {
    let policy = VertexAudioPolicy::AudioUnderstandingFileV1;
    let mut execution = config();
    execution.vertex_audio_policy = Some(policy);
    let plan = PreparedJob::new(
        "Envelope".into(),
        "fixture-project".into(),
        "credential".into(),
        binding(),
        vec![vertex_audio_task(
            policy,
            policy.limits().maximum_bytes,
            360_000,
        )],
        execution,
    )
    .unwrap();
    let mut value = serde_json::to_value(plan).unwrap();
    let body = &mut value["frozen_requests"][0];
    body["systemInstruction"]["parts"][0]["text"] = json!("");
    let envelope_bytes = serde_json::to_vec(body).unwrap().len() as u64;
    let pad = VertexAudioPolicy::REQUEST_ENVELOPE_RESERVE_BYTES - envelope_bytes;
    body["systemInstruction"]["parts"][0]["text"] = json!("x".repeat(pad as usize));
    let at_limit: PreparedJob = serde_json::from_value(value.clone()).unwrap();
    at_limit.validate().unwrap();
    value["frozen_requests"][0]["systemInstruction"]["parts"][0]["text"] =
        json!("x".repeat(pad as usize + 1));
    let oversized: PreparedJob = serde_json::from_value(value).unwrap();
    assert!(matches!(oversized.validate(), Err(AiError::Invalid(_))));
    let directory = tempfile::tempdir().unwrap();
    let store = AiStore::open(directory.path().join("envelope.sqlite")).unwrap();
    assert!(store.prepare(oversized).is_err());
}

#[test]
fn response_mode_preserves_legacy_digests_and_freezes_new_endpoint() {
    let legacy = job();
    let old_json = serde_json::to_string(&legacy).unwrap();
    assert!(!old_json.contains("response_mode"));
    assert!(!old_json.contains("vertex_audio_policy"));
    let restored: PreparedJob = serde_json::from_str(&old_json).unwrap();
    assert_eq!(restored.execution.vertex_audio_policy, None);
    assert_eq!(serde_json::to_string(&restored).unwrap(), old_json);
    assert_eq!(restored.digest().unwrap(), legacy.digest().unwrap());
    assert!(restored
        .execution
        .endpoint("fixture-project")
        .unwrap()
        .ends_with(":generateContent"));
    let mut streamed_config = config();
    streamed_config.response_mode = ResponseMode::StreamGenerateContent;
    let streamed = legacy.clone().with_execution(streamed_config).unwrap();
    assert_eq!(
        legacy.request_body_snapshot(0).unwrap(),
        streamed.request_body_snapshot(0).unwrap()
    );
    assert_ne!(legacy.digest().unwrap(), streamed.digest().unwrap());
    assert!(streamed
        .execution
        .endpoint("fixture-project")
        .unwrap()
        .ends_with(":streamGenerateContent?alt=sse"));
}
fn job() -> PreparedJob {
    PreparedJob::new(
        "Test".into(),
        "fixture-project".into(),
        "unused-key".into(),
        binding(),
        vec![task()],
        config(),
    )
    .unwrap()
}

#[test]
fn no_model_is_selected_implicitly_and_arbitrary_safe_ids_need_no_catalog() {
    let empty = ExecutionConfig::for_task(&task());
    assert!(empty.model_id.is_empty());
    assert!(empty.validate().is_err());
    let job = job();
    let body = job.request_body_snapshot(0).unwrap();
    assert_eq!(body["generationConfig"]["candidateCount"], 1);
    assert_eq!(body["generationConfig"]["maxOutputTokens"], 2048);
    for key in ["thinkingConfig", "temperature", "topP", "topK"] {
        assert!(body["generationConfig"].get(key).is_none());
    }
    let scope = &job.request_scopes().unwrap()[0];
    assert_eq!(scope.max_output_tokens, 2048);
    assert_eq!(
        job.execution.endpoint("fixture-project").unwrap(),
        "https://asia-northeast1-aiplatform.googleapis.com/v1/projects/fixture-project/locations/asia-northeast1/publishers/google/models/gemini-unlisted-future-preview:generateContent"
    );
}

#[test]
fn endpoint_segments_and_mutually_exclusive_thinking_are_validated_without_model_lists() {
    for id in [
        "../evil",
        "gemini?key=secret",
        "https://evil.invalid",
        "gemini%2Fescape",
        "gemini:other-method",
        "",
        "..",
    ] {
        let mut execution = config();
        execution.model_id = id.into();
        assert!(execution.validate().is_err());
    }
    for location in [
        "global/../x",
        "global.evil.invalid",
        "-global",
        "global?x=1",
    ] {
        let mut execution = config();
        execution.location = location.into();
        assert!(execution.validate().is_err());
    }
    assert!(serde_json::from_value::<ThinkingConfig>(
        json!({"kind":"level","level":"LOW","tokens":10})
    )
    .is_err());
    for thinking in [
        ThinkingConfig::Level {
            level: "LOW".into(),
        },
        ThinkingConfig::Budget { tokens: 512 },
    ] {
        let mut execution = config();
        execution.thinking = thinking.clone();
        let prepared = job().with_execution(execution).unwrap();
        let settings =
            &prepared.request_body_snapshot(0).unwrap()["generationConfig"]["thinkingConfig"];
        match thinking {
            ThinkingConfig::Level { .. } => {
                assert_eq!(settings["thinkingLevel"], "LOW");
                assert!(settings.get("thinkingBudget").is_none());
            }
            _ => {
                assert_eq!(settings["thinkingBudget"], 512);
                assert!(settings.get("thinkingLevel").is_none());
            }
        }
    }
}

#[test]
fn explicit_minimal_thinking_is_frozen_and_serialized_without_fallback() {
    let mut execution = config();
    execution.model_id = "gemini-3.1-flash-lite".into();
    execution.thinking = ThinkingConfig::Level {
        level: "MINIMAL".into(),
    };
    let minimal = job().with_execution(execution.clone()).unwrap();
    let body = minimal.request_body_snapshot(0).unwrap();
    assert_eq!(
        body["generationConfig"]["thinkingConfig"],
        json!({"thinkingLevel":"MINIMAL"})
    );
    let restored: PreparedJob =
        serde_json::from_value(serde_json::to_value(&minimal).unwrap()).unwrap();
    assert_eq!(restored.digest().unwrap(), minimal.digest().unwrap());
    assert_eq!(restored.request_body_snapshot(0).unwrap(), body);
    execution.thinking = ThinkingConfig::Omit;
    let default = minimal.clone().with_execution(execution).unwrap();
    assert_ne!(default.digest().unwrap(), minimal.digest().unwrap());
}

#[test]
fn frozen_input_prompt_schema_and_config_are_all_bound_to_digest() {
    let original = job();
    let digest = original.digest().unwrap();
    for field in ["model", "location", "cap", "thinking"] {
        let mut execution = original.execution.clone();
        match field {
            "model" => execution.model_id = "gemini-another-unlisted".into(),
            "location" => execution.location = "global".into(),
            "cap" => execution.max_output_tokens += 1,
            "thinking" => {
                execution.thinking = ThinkingConfig::Level {
                    level: "HIGH".into(),
                }
            }
            _ => unreachable!(),
        }
        let changed = original.clone().with_execution(execution).unwrap();
        assert_ne!(changed.digest().unwrap(), digest, "{field}");
    }
    let mut changed = original.clone();
    if let RequestTask::Translation { cues, .. } = &mut changed.requests[0] {
        cues[0].text = "Changed".into();
    }
    assert!(changed.validate().is_err());
    for pointer in [
        "/frozen_requests/0/systemInstruction/parts/0/text",
        "/frozen_requests/0/generationConfig/responseSchema/type",
    ] {
        let mut value = serde_json::to_value(&original).unwrap();
        *value.pointer_mut(pointer).unwrap() = json!("changed");
        let changed: PreparedJob = serde_json::from_value(value).unwrap();
        assert_ne!(changed.digest().unwrap(), digest);
    }
    let mut value = serde_json::to_value(&original).unwrap();
    value["frozen_requests"][0]["generationConfig"]["maxOutputTokens"] = json!(999999);
    assert!(serde_json::from_value::<PreparedJob>(value)
        .unwrap()
        .validate()
        .is_err());
}

#[test]
fn free_audio_container_never_becomes_an_approved_request() {
    let audio = RequestTask::AudioTranscription {
        language: "en".into(),
        audio: AudioAttachment {
            path: "not-opened.flac".into(),
            sha256: sha256_bytes(b"audio"),
            byte_len: 5,
            mime_type: "audio/flac".into(),
            source_start_ms: 0,
            duration_ms: 1000,
        },
    };
    let draft = PreparedJob::local_audio_draft("Free".into(), binding(), vec![audio]).unwrap();
    assert!(draft.validate().is_err());
    let dir = tempfile::tempdir().unwrap();
    let store = AiStore::open(dir.path().join("new.sqlite")).unwrap();
    assert!(store.prepare(draft).is_err());
    assert!(store.list_jobs().unwrap().is_empty());
}

#[test]
fn old_database_is_rejected_before_any_database_or_wal_modification() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.sqlite");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE old_evidence(cost INTEGER);INSERT INTO old_evidence VALUES(961717);",
    )
    .unwrap();
    drop(conn);
    let before = std::fs::read(&path).unwrap();
    assert!(AiStore::open(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(!path.with_extension("sqlite-wal").exists());
}

#[test]
fn gemini_4_supports_xhigh_level_and_rejects_minimal_or_budget_before_quote() {
    for model_id in [
        "gemini-4-hydrogen",
        "gemini-4-neon",
        "gemini-4-carbon",
        "gemini-4-argon",
    ] {
        for level in ["LOW", "MEDIUM", "HIGH", "XHIGH"] {
            let mut execution = config();
            execution.model_id = model_id.into();
            execution.thinking = ThinkingConfig::Level {
                level: level.into(),
            };
            execution.validate().unwrap();
        }
        let mut omit = config();
        omit.model_id = model_id.into();
        omit.thinking = ThinkingConfig::Omit;
        omit.validate().unwrap();

        for rejected in [
            ThinkingConfig::Level {
                level: "MINIMAL".into(),
            },
            ThinkingConfig::Budget { tokens: 512 },
        ] {
            let mut execution = config();
            execution.model_id = model_id.into();
            execution.thinking = rejected;
            assert!(execution.validate().is_err(), "{model_id}");
        }
    }
}
