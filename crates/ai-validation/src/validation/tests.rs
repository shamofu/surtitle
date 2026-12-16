use super::arguments::{parse_audio_seconds, parse_execution};
use super::context::{Context, Manifest, Marker, initialize, manifest_path, read_manifest};
use super::execution::validate_approval;
use super::files::{absolute, write_json_new};
use super::inspection::report;
use super::preparation::{bind_measured_audio, make_plan, read_wav, settings_digest};
use super::*;
use std::{fs, path::Path};
use surtitle_ai::{AiStore, ExecutionConfig, RequestTask, ThinkingConfig, sha256_bytes};

fn task() -> RequestTask {
    RequestTask::Translation {
        target_language: "ja".into(),
        cues: vec![surtitle_ai::SourceCue {
            id: "cue-one".into(),
            start_ms: 0,
            end_ms: 1000,
            text: "Hello.".into(),
        }],
        context_cues: vec![],
    }
}

#[test]
fn execution_requires_explicit_model_location_and_limit() {
    for options in [
        vec![],
        vec!["--model-id", "gemini-future"],
        vec!["--model-id", "gemini-future", "--location", "global"],
    ] {
        let mut args = Arguments::parse(options.into_iter().map(OsString::from).collect()).unwrap();
        assert!(parse_execution(&mut args).is_err());
    }
    let mut args = Arguments::parse(
        [
            "--model-id",
            "gemini-future",
            "--location",
            "europe-west4",
            "--max-output-tokens",
            "2048",
        ]
        .into_iter()
        .map(OsString::from)
        .collect(),
    )
    .unwrap();
    let execution = parse_execution(&mut args).unwrap();
    args.finish().unwrap();
    assert_eq!(execution.model_id, "gemini-future");
    assert_eq!(execution.thinking, ThinkingConfig::Omit);
    let mut args = Arguments::parse(
        [
            "--model-id",
            "gemini-future",
            "--location",
            "global",
            "--max-output-tokens",
            "2048",
            "--thinking-level",
            "LOW",
            "--thinking-budget",
            "100",
        ]
        .into_iter()
        .map(OsString::from)
        .collect(),
    )
    .unwrap();
    assert!(parse_execution(&mut args).is_err());
}

#[test]
fn response_mode_is_explicit_and_validated() {
    for mode in ["buffered", "stream", "unexpected"] {
        let mut args = Arguments::parse(
            [
                "--model-id",
                "gemini-future",
                "--location",
                "global",
                "--max-output-tokens",
                "2048",
                "--response-mode",
                mode,
            ]
            .into_iter()
            .map(OsString::from)
            .collect(),
        )
        .unwrap();
        let result = parse_execution(&mut args);
        if mode == "unexpected" {
            assert!(result.is_err());
        } else {
            let execution = result.unwrap();
            assert_eq!(
                execution.response_mode == surtitle_ai::ResponseMode::StreamGenerateContent,
                mode == "stream"
            );
            args.finish().unwrap();
        }
    }
}

#[test]
fn old_root_marker_is_rejected_before_opening_or_creating_a_lock() {
    let directory = tempfile::tempdir().unwrap();
    write_json_new(
        &directory.path().join("validation-root.json"),
        &Marker {
            format: "surtitle-isolated-ai-validation".into(),
            schema_version: 2,
        },
    )
    .unwrap();
    assert!(Context::open(directory.path()).is_err());
    assert!(!directory.path().join("instance.lock").exists());
    assert!(!directory.path().join("vertex-usage.sqlite").exists());
}
fn manifest() -> Manifest {
    let prepared = make_plan(
        "text-one".into(),
        "fixture-project".into(),
        "fixture-credential".into(),
        task(),
        ExecutionConfig {
            model_id: "gemini-unlisted-fixture".into(),
            location: "global".into(),
            max_output_tokens: 1024,
            thinking: ThinkingConfig::Omit,
            response_mode: surtitle_ai::ResponseMode::GenerateContent,
            vertex_audio_policy: None,
        },
        None,
    )
    .unwrap();
    Manifest {
        schema_version: 1,
        job_id: "00000000-0000-0000-0000-000000000001".into(),
        case_id: "text-one".into(),
        plan_digest: prepared.digest().unwrap(),
        prepared,
        max_audio_seconds: None,
    }
}
pub(super) fn wav(samples: usize) -> Vec<u8> {
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&(36 + samples as u32 * 2).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&[1, 0, 1, 0, 128, 62, 0, 0, 0, 125, 0, 0, 2, 0, 16, 0]);
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(samples as u32 * 2).to_le_bytes());
    bytes.resize(44 + samples * 2, 0);
    bytes
}

#[test]
fn duplicate_unknown_and_incompatible_arguments_fail_closed() {
    assert!(
        Arguments::parse(vec![
            "--digest".into(),
            "a".into(),
            "--digest".into(),
            "b".into()
        ])
        .is_err()
    );
    assert!(
        Arguments::parse(vec!["--token".into(), "secret-sentinel".into()])
            .unwrap()
            .finish()
            .is_err()
    );
    assert!(
        Arguments::parse(vec!["--endpoint".into(), "http://evil.invalid".into()])
            .unwrap()
            .finish()
            .is_err()
    );
    assert!(absolute(Path::new("relative/key.json")).is_err());
}
#[test]
fn changed_manifest_content_digest_model_or_unknown_fields_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("manifest.json");
    let expected = manifest();
    write_json_new(&path, &expected).unwrap();
    assert_eq!(read_manifest(&path).unwrap(), expected);
    for mutation in 0..4 {
        let mut value = serde_json::to_value(&expected).unwrap();
        match mutation {
            0 => value["prepared"]["requests"][0]["cues"][0]["text"] = json!("Changed."),
            1 => value["planDigest"] = json!(sha256_bytes(b"different")),
            2 => {
                value["prepared"]["requests"][0]["unexpectedEndpoint"] =
                    json!("http://evil.invalid")
            }
            _ => value["caseId"] = json!("another-case"),
        }
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(read_manifest(&path).is_err());
    }
}
#[test]
fn init_cannot_reset_a_validation_root_and_report_contains_no_credentials() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("validation");
    initialize(&root).unwrap();
    assert!(initialize(&root).is_err());
    let context = Context::open(&root).unwrap();
    assert!(Context::open(&root).is_err());
    let report = report(&context).unwrap();
    let encoded = serde_json::to_string(&report).unwrap();
    for forbidden in [
        "private_key",
        "access_token",
        "client_email",
        "credential_id",
        "key-file",
    ] {
        assert!(!encoded.contains(forbidden));
    }
}

#[test]
fn report_binds_selected_term_proficiency_and_frozen_request_body_without_key_access() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("validation");
    initialize(&root).unwrap();
    let context = Context::open(&root).unwrap();
    let task = RequestTask::Explanation {
        term: "Hello".into(),
        learning_language: "en".into(),
        explanation_language: "ja".into(),
        proficiency: "A2".into(),
        cues: vec![surtitle_ai::SourceCue {
            id: "cue-one".into(),
            start_ms: 0,
            end_ms: 1000,
            text: "Hello.".into(),
        }],
        context_cues: vec![],
    };
    let prepared = make_plan(
        "text-quality".into(),
        "fixture-project".into(),
        "fixture-key-never-opened".into(),
        task,
        manifest().prepared.execution,
        None,
    )
    .unwrap();
    let expected_hash =
        sha256_bytes(&serde_json::to_vec(prepared.request_body_snapshot(0).unwrap()).unwrap());
    let quote = context.store.prepare(prepared.clone()).unwrap();
    let manifest = Manifest {
        schema_version: 1,
        job_id: quote.id.clone(),
        case_id: "text-quality".into(),
        plan_digest: quote.digest,
        prepared,
        max_audio_seconds: None,
    };
    write_json_new(&manifest_path(&root, &quote.id).unwrap(), &manifest).unwrap();
    let report = report(&context).unwrap();
    assert_eq!(report["requests"][0]["term"], "Hello");
    assert_eq!(report["requests"][0]["proficiency"], "A2");
    assert_eq!(report["requests"][0]["requestBodySha256"], expected_hash);
    assert_eq!(report["validation"]["attemptedRequests"], 0);
    assert!(!report.to_string().contains("fixture-key-never-opened"));
    assert!(context.vault.list().unwrap().is_empty());
}
#[tokio::test]
async fn validation_cli_reviews_request_and_campaign_scope_without_sending() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("validation");
    initialize(&root).unwrap();
    let mut manifest = manifest();
    let expires_at_ms = {
        let context = Context::open(&root).unwrap();
        let scope = context.store.prepare(manifest.prepared.clone()).unwrap();
        manifest.job_id = scope.id;
        write_json_new(&manifest_path(&root, &manifest.job_id).unwrap(), &manifest).unwrap();
        context.store.now_ms() + 60_000
    };
    for command in ["show", "refresh-scope"] {
        let output = run(vec![
            command.into(),
            "--data-root".into(),
            root.as_os_str().into(),
            "--job-id".into(),
            manifest.job_id.clone().into(),
        ])
        .await
        .unwrap();
        assert_eq!(output["requestScope"]["id"], manifest.job_id);
        assert_eq!(output["requestScope"]["digest"], manifest.plan_digest);
        assert!(output["requestScope"]["expiresAtMs"].as_i64().unwrap() > 0);
        assert_eq!(output["requestScope"]["state"], "prepared");
    }
    let jobs = directory.path().join("jobs.json");
    write_json_new(
        &jobs,
        &json!({
            "label":"One offline validation request",
            "jobIds":[manifest.job_id],
            "expiresAtMs":expires_at_ms,
        }),
    )
    .unwrap();
    let campaign = run(vec![
        "campaign-prepare".into(),
        "--data-root".into(),
        root.as_os_str().into(),
        "--jobs-file".into(),
        jobs.into_os_string(),
    ])
    .await
    .unwrap();
    assert_eq!(campaign["approved"], false);
    assert_eq!(campaign["approvalTemplate"]["maxRequests"], 1);
    assert_eq!(campaign["networkRequests"], 0);
}

#[test]
fn exact_scope_approval_and_explicit_retry_are_required() {
    let directory = tempfile::tempdir().unwrap();
    let store = AiStore::open(directory.path().join("vertex-usage.sqlite")).unwrap();
    let mut manifest = manifest();
    let quote = store.prepare(manifest.prepared.clone()).unwrap();
    manifest.job_id = quote.id.clone();
    assert!(validate_approval(&manifest, &quote, &quote.digest, false).is_ok());
    assert!(validate_approval(&manifest, &quote, "wrong-digest", false).is_err());
    let mut retry_quote = quote.clone();
    retry_quote.state = "needs_review".into();
    assert!(validate_approval(&manifest, &retry_quote, &quote.digest, false).is_err());
    assert!(validate_approval(&manifest, &retry_quote, &quote.digest, true).is_ok());
    retry_quote.completed_requests = 1;
    assert!(validate_approval(&manifest, &retry_quote, &quote.digest, true).is_err());
}
#[test]
fn audio_duration_comes_from_pcm_data_and_cannot_be_declared_by_caller() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("日本語 & clip.wav");
    fs::write(&path, wav(16001)).unwrap();
    assert_eq!(read_wav(&path, 30).unwrap().1, 1001);
    fs::write(&path, wav(30 * 16000)).unwrap();
    assert_eq!(read_wav(&path, 30).unwrap().1, 30_000);
    fs::write(&path, wav(30 * 16000 + 1)).unwrap();
    assert!(read_wav(&path, 30).is_err());
    let mut wrong_format = wav(1000);
    wrong_format[22] = 2;
    fs::write(&path, wrong_format).unwrap();
    assert!(read_wav(&path, 30).is_err());
    let mut truncated = wav(1000);
    truncated.pop();
    fs::write(&path, truncated).unwrap();
    assert!(read_wav(&path, 30).is_err());
}

#[test]
fn replaced_staged_audio_cannot_pair_a_new_identity_with_the_measured_duration() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("staged.wav");
    let store = AiStore::open(directory.path().join("vertex-usage.sqlite")).unwrap();
    fs::write(&path, wav(16000)).unwrap();
    let (measured, duration) = read_wav(&path, 30).unwrap();
    assert_eq!(duration, 1000);
    let expected = bind_measured_audio(path.clone(), &measured, duration).unwrap();
    assert_eq!(expected.sha256, sha256_bytes(&measured));
    let mut same_size_replacement = measured.clone();
    *same_size_replacement.last_mut().unwrap() = 1;
    for replacement in [wav(30 * 16000), same_size_replacement] {
        // Simulate a replacement after staging but before attachment creation.
        fs::write(&path, replacement).unwrap();
        let admission = bind_measured_audio(path.clone(), &measured, duration)
            .and_then(|audio| {
                make_plan(
                    "replaced-audio".into(),
                    "fixture-project".into(),
                    "fixture-key".into(),
                    RequestTask::TranscribePreview {
                        language: "en-US".into(),
                        audio,
                    },
                    manifest().prepared.execution,
                    Some(30),
                )
            })
            .and_then(|plan| store.prepare(plan).map_err(ai_error));
        assert!(admission.is_err());
        assert!(store.list_jobs().unwrap().is_empty());
    }
}

#[test]
fn measured_long_audio_and_explicit_ceiling_are_bound_to_manifest_and_quote() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("long.wav");
    for seconds in [90, 120, 180, 240] {
        fs::write(&path, wav(seconds * 16000)).unwrap();
        let (bytes, duration) = read_wav(&path, seconds as u32).unwrap();
        assert_eq!(duration, seconds as u64 * 1000);
        assert!(read_wav(&path, seconds as u32 - 1).is_err());
        assert!(bind_measured_audio(path.clone(), &bytes, duration).is_ok());
    }
    let (bytes, duration) = read_wav(&path, 240).unwrap();
    let task = RequestTask::AudioTranscription {
        language: "en".into(),
        audio: bind_measured_audio(path.clone(), &bytes, duration).unwrap(),
    };
    let prepared = make_plan(
        "long".into(),
        "project".into(),
        "key".into(),
        task.clone(),
        manifest().prepared.execution,
        Some(240),
    )
    .unwrap();
    assert_eq!(
        prepared.request_scopes().unwrap()[0].audio_duration_ms,
        240_000
    );
    assert!(settings_digest(&task, Some(239)).is_err());
    let manifest = Manifest {
        schema_version: 1,
        job_id: "job".into(),
        case_id: "long".into(),
        plan_digest: prepared.digest().unwrap(),
        prepared,
        max_audio_seconds: Some(240),
    };
    let manifest_path = directory.path().join("manifest.json");
    write_json_new(&manifest_path, &manifest).unwrap();
    assert_eq!(read_manifest(&manifest_path).unwrap(), manifest);
    let mut changed = serde_json::to_value(&manifest).unwrap();
    changed.as_object_mut().unwrap().remove("maxAudioSeconds");
    fs::write(&manifest_path, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert!(read_manifest(&manifest_path).is_err());
    fs::write(&path, wav(240 * 16000 + 1)).unwrap();
    assert!(read_wav(&path, 240).is_err());
    for invalid in ["0", "241", "-1", "1.5", "", "999999999999"] {
        assert!(parse_audio_seconds(invalid).is_err());
    }
}

#[tokio::test]
async fn commands_reject_unknown_options_before_opening_any_data() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("input.json");
    let root = directory.path().join("must-stay-absent");
    let input = input.to_str().unwrap();
    let commands: &[(&str, &[&str])] = &[
        ("init", &[]),
        ("import-key", &["--key-file", input]),
        ("check-key", &["--credential-id", "unused"]),
        (
            "list-models",
            &["--credential-id", "unused", "--location", "global"],
        ),
        (
            "prepare",
            &[
                "--credential-id",
                "unused",
                "--case-id",
                "test",
                "--task-file",
                input,
                "--model-id",
                "gemini-explicit",
                "--location",
                "global",
                "--max-output-tokens",
                "2048",
            ],
        ),
        ("show", &["--job-id", "unused"]),
        (
            "run",
            &[
                "--job-id",
                "unused",
                "--digest",
                "unused",
                "--approve-send",
                "--acknowledge-unqualified",
            ],
        ),
        ("acknowledge-unknown", &["--attempt-id", "unused"]),
        ("refresh-scope", &["--job-id", "unused"]),
        ("report", &["--output", input]),
        ("campaign-show", &["--campaign-id", "unused"]),
    ];
    for (command, options) in commands {
        let mut arguments: Vec<OsString> = vec![
            command.into(),
            "--data-root".into(),
            root.as_os_str().into(),
        ];
        arguments.extend(options.iter().map(OsString::from));
        arguments.extend(["--endpoint".into(), "http://invalid.example".into()]);
        let error = run(arguments).await.unwrap_err();
        assert!(error.contains("Unrecognized"), "{command}: {error}");
        assert!(
            !root.exists(),
            "{command} created data before rejecting arguments"
        );
        assert!(!directory.path().join("input.json").exists());
    }
}

#[test]
fn scene_examples_prepare_separate_decision_and_generation_plans_without_network() {
    const DECISION: &str = include_str!("../../../../docs/examples/vertex-decision.json");
    const STUDY: &str = include_str!("../../../../docs/examples/vertex-scene-study.json");
    for (input, mode, model, tokens, count) in [
        (DECISION, "decisions", surtitle_ai::DECISION_MODEL, "0", 2),
        (STUDY, "stream", "gemini-4-neon", "4096", 1),
        (STUDY, "buffered", "gemini-future", "4096", 1),
    ] {
        let mut options = vec![
            "--model-id",
            model,
            "--location",
            "global",
            "--response-mode",
            mode,
            "--max-output-tokens",
            tokens,
        ];
        if mode == "stream" {
            options.extend(["--thinking-level", "MEDIUM"]);
        }
        let mut args = Arguments::parse(options.into_iter().map(OsString::from).collect()).unwrap();
        let execution = parse_execution(&mut args).unwrap();
        args.finish().unwrap();
        let task = serde_json::from_str(input).unwrap();
        let (targets, audio) = super::preparation::source_metadata(&task);
        assert_eq!(targets.len(), count);
        assert_eq!(targets[0].id, "lesson-1");
        assert!(audio.is_none());
        let plan = make_plan(
            "study-case".into(),
            "offline-study".into(),
            "fixture".into(),
            task,
            execution,
            None,
        )
        .unwrap();
        assert_eq!(plan.requests.len(), 1);
        let body = plan.request_body_snapshot(0).unwrap();
        assert_eq!(body.get("questions").is_some(), mode == "decisions");
    }
}
