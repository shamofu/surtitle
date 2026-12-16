//! These contracts also run with GPUI's unified serde_json/preserve_order feature.
use super::*;

const AUDIO_DIGEST: &str = "9ccf65da9651d1d405a787f0966ad22421c1dc0601f1250ca142dae3a9371057";
const LEGACY_AUDIO_BODY: &str = r#"{"contents":[{"parts":[{"inlineData":{"data":"","mimeType":"audio/flac"}}],"role":"user"}],"generationConfig":{"audioTranscriptionConfig":{"diarization":false,"languageCodes":["en"],"mode":"VERBATIM","wordTimestamp":true},"candidateCount":1,"maxOutputTokens":2048}}"#;

fn vertex_audio_job() -> PreparedJob {
    PreparedJob::new(
        "Frozen audio".into(),
        "fixture-project".into(),
        "credential".into(),
        binding(),
        vec![vertex_audio_task(
            VertexAudioPolicy::TranscribeFileV1,
            5,
            1000,
        )],
        config(),
    )
    .unwrap()
}

#[test]
fn frozen_audio_bytes_and_quote_identity_survive_json_feature_composition() {
    let plan = vertex_audio_job();
    assert_eq!(
        serde_json::to_string(plan.request_body_snapshot(0).unwrap()).unwrap(),
        LEGACY_AUDIO_BODY
    );
    assert_eq!(plan.digest().unwrap(), AUDIO_DIGEST);

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("vertex-usage.sqlite");
    let store = AiStore::open(&path).unwrap();
    let quote = store.prepare(plan).unwrap();
    assert_eq!(quote.digest, AUDIO_DIGEST);
    drop(store);

    let store = AiStore::open(path).unwrap();
    let reopened = store.prepared_job(&quote.id).unwrap();
    assert_eq!(reopened.digest().unwrap(), AUDIO_DIGEST);
    assert_eq!(store.prepare(vertex_audio_job()).unwrap().id, quote.id);
}

#[test]
fn restored_frozen_requests_ignore_object_order_but_preserve_content() {
    let mut wire = serde_json::to_value(vertex_audio_job()).unwrap();
    wire["frozen_requests"][0] = serde_json::from_str(
        r#"{"generationConfig":{"maxOutputTokens":2048,"candidateCount":1,"audioTranscriptionConfig":{"wordTimestamp":true,"mode":"VERBATIM","languageCodes":["en"],"diarization":false}},"contents":[{"role":"user","parts":[{"inlineData":{"mimeType":"audio/flac","data":""}}]}]}"#,
    )
    .unwrap();
    let restored: PreparedJob = serde_json::from_value(wire.clone()).unwrap();
    restored.validate().unwrap();
    assert_eq!(
        serde_json::to_string(restored.request_body_snapshot(0).unwrap()).unwrap(),
        LEGACY_AUDIO_BODY
    );
    assert_eq!(restored.digest().unwrap(), AUDIO_DIGEST);

    let pointer = "/generationConfig/audioTranscriptionConfig/languageCodes/0";
    *wire["frozen_requests"][0].pointer_mut(pointer).unwrap() = json!("ja");
    let changed: PreparedJob = serde_json::from_value(wire).unwrap();
    assert_ne!(changed.digest().unwrap(), AUDIO_DIGEST);
    assert_eq!(
        changed
            .request_body_snapshot(0)
            .unwrap()
            .pointer(pointer)
            .unwrap(),
        "ja"
    );
}

#[test]
fn text_request_json_keeps_legacy_bytes_inside_prompt_strings_and_arrays() {
    let tasks = [
        (
            task(),
            r#"{"subtitles":[{"endMs":1000,"id":"S1","startMs":0,"text":"Hello."}],"targetLanguage":"ja"}"#,
        ),
        (
            RequestTask::Vocabulary {
                learning_language: "en".into(),
                explanation_language: "ja".into(),
                proficiency: None,
                cues: vec![SourceCue {
                    id: "cue-1".into(),
                    start_ms: 0,
                    end_ms: 1000,
                    text: "Hello.".into(),
                }],
                context_cues: vec![],
                max_items: 2,
            },
            r#"{"explanationLanguage":"ja","learningLanguage":"en","maximumItems":2,"subtitles":[{"endMs":1000,"id":"S1","startMs":0,"text":"Hello."}]}"#,
        ),
        (
            RequestTask::Explanation {
                term: "Hello".into(),
                learning_language: "en".into(),
                explanation_language: "ja".into(),
                proficiency: "intermediate".into(),
                cues: vec![SourceCue {
                    id: "cue-1".into(),
                    start_ms: 0,
                    end_ms: 1000,
                    text: "Hello.".into(),
                }],
                context_cues: vec![],
            },
            r#"{"explanationLanguage":"ja","learningLanguage":"en","proficiency":"intermediate","subtitles":[{"endMs":1000,"id":"S1","startMs":0,"text":"Hello."}],"term":"Hello"}"#,
        ),
    ];
    for (task, expected_input) in tasks {
        let plan = PreparedJob::new(
            "Text".into(),
            "fixture-project".into(),
            "credential".into(),
            binding(),
            vec![task],
            config(),
        )
        .unwrap();
        let body = plan.request_body_snapshot(0).unwrap();
        assert_eq!(
            body.pointer("/contents/0/parts/0/text").unwrap(),
            expected_input
        );
        assert_object_keys_sorted(body);
    }
}

fn assert_object_keys_sorted(value: &serde_json::Value) {
    match value {
        serde_json::Value::Object(object) => {
            let keys: Vec<_> = object.keys().collect();
            assert!(keys.windows(2).all(|pair| pair[0] < pair[1]), "{keys:?}");
            object.values().for_each(assert_object_keys_sorted);
        }
        serde_json::Value::Array(values) => values.iter().for_each(assert_object_keys_sorted),
        _ => {}
    }
}
