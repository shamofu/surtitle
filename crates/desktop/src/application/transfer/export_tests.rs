use super::*;

fn seed(state: &AppState, id: &str, text: &str, translation: Option<&str>) {
    let media: surtitle_core::Media = serde_json::from_value(serde_json::json!({
        "id": id, "title": id, "path": state.root.join("video.mkv"), "kind": "video", "durationMs": 10000,
        "learningLanguage": "en", "explanationLanguage": "ja", "createdAt": surtitle_core::now(),
        "lastPositionMs": 0, "segmentCount": 1, "cardCount": 0, "status": "ready"
    }))
    .unwrap();
    let segment: surtitle_core::SubtitleSegment = serde_json::from_value(serde_json::json!({
        "id": format!("{id}-cue"), "mediaId": id, "startMs": 0, "endMs": 1000,
        "text": text, "translation": translation, "status": "confirmed"
    }))
    .unwrap();
    let mut db = lock(&state.db).unwrap();
    db.put_media(&media).unwrap();
    db.set_segments(id, &[segment]).unwrap();
}

async fn seed_device_state(state: &AppState) -> Result<Vec<(&'static str, String)>> {
    use crate::application::{ai, models};
    use surtitle_core::workspace::SaveUiDraft;

    const WORKSPACE: &str = "device-import-input-bd834a";
    const PROJECT: &str = "local-project-fce89a";
    const TOOL: &str = "selected-ffmpeg-4ba51e";
    const VAULT: &str = "synthetic-vault-payload-c3141a";
    const INPUT_TOKENS: u64 = 83_214_793;

    let generation = lock(&state.db)?.learning_generation()?;
    lock(&state.workspace)?.save(
        &SaveUiDraft {
            kind: "import".into(),
            entity_id: "default".into(),
            expected_revision: 0,
            fields: [("paths".into(), serde_json::to_string(&[WORKSPACE])?)].into(),
        },
        &generation,
    )?;

    let credential_id = surtitle_ai::sha256_bytes(b"synthetic-backup-credential");
    std::fs::write(
        state
            .root
            .join("credentials")
            .join(format!("{credential_id}.dpapi")),
        VAULT,
    )?;
    state.preferences.update(|p| {
        p.credential_id = Some(credential_id.clone());
        p.tools.ffmpeg = surtitle_tools::ToolSelection::External {
            path: state.root.join(TOOL),
        };
        p.settings.vertex_project = PROJECT.into();
        p.settings.ai_models.insert(
            "translation".into(),
            models::preference_for(&models::fixture_execution(), false),
        );
        Ok(())
    })?;
    let job = ai::quotes::create_quote(
        state.clone(),
        ai::QuoteRequest {
            example_card_id: None,
            media_id: "video".into(),
            kind: "translate".into(),
            start_ms: 0,
            end_ms: 1000,
            source_cue_ids: vec![],
            ai_configuration_generation: None,
            focus_term: None,
            model: None,
        },
    )
    .await
    .map_err(anyhow::Error::msg)?;
    let approval = state
        .ai
        .approve_scope_with_retry(&job.id, &job.digest, true, None)?;
    let attempt = state
        .ai
        .reserve_next_scoped(&job.id, &approval)?
        .context("missing fixture attempt")?;
    // Exercise the durable ledger using a synthetic usage report, without a transport.
    state.ai.validate_dispatch(&attempt)?;
    state.ai.settle(
        &attempt.attempt_id,
        &serde_json::json!({
            "promptTokenCount": INPUT_TOKENS, "candidatesTokenCount": 1
        }),
        None,
        Some("offline fixture"),
    )?;
    assert_eq!(state.ai.quote(&job.id)?.usage.input_tokens, INPUT_TOKENS);

    Ok(vec![
        ("workspace input", WORKSPACE.into()),
        ("local project", PROJECT.into()),
        ("selected tool", TOOL.into()),
        ("credential ID", credential_id),
        ("vault payload", VAULT.into()),
        ("paid job", job.id),
        ("approval", approval),
        ("attempt", attempt.attempt_id),
        ("usage", INPUT_TOKENS.to_string()),
    ])
}

#[tokio::test]
async fn portable_backups_exclude_device_state_from_json_and_every_zip_member() -> Result<()> {
    use std::io::Read;

    const LEARNING: &str = "portable-subtitle-327b3f";
    let temporary = tempfile::tempdir()?;
    let state = Services::open(temporary.path().join("profile"))?;
    seed(&state, "video", LEARNING, None);
    let markers = seed_device_state(&state).await?;
    let assert_private_markers_absent = |name: &str, bytes: &[u8]| {
        for (kind, marker) in &markers {
            assert!(
                !bytes
                    .windows(marker.len())
                    .any(|window| window == marker.as_bytes()),
                "{name} contains device-local {kind}"
            );
        }
    };
    let assert_learning = |bytes: &[u8]| -> Result<()> {
        let archive: surtitle_core::LearningArchive = serde_json::from_slice(bytes)?;
        ensure!(
            archive.segments.iter().any(|cue| cue.text == LEARNING),
            "exported subtitle missing"
        );
        Ok(())
    };
    let json = temporary.path().join("portable.json");
    export_to_path(&state, "json", None, &json)?;
    let bytes = std::fs::read(json)?;
    assert_private_markers_absent("JSON", &bytes);
    assert_learning(&bytes)?;

    let zip = temporary.path().join("portable.zip");
    export_to_path(&state, "zip", None, &zip)?;
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip)?)?;
    let mut names = Vec::new();
    for index in 0..archive.len() {
        let mut member = archive.by_index(index)?;
        let name = member.name()?.into_owned();
        let mut bytes = Vec::new();
        member.read_to_end(&mut bytes)?;
        assert_private_markers_absent("ZIP member name", name.as_bytes());
        assert_private_markers_absent(&name, &bytes);
        if name == "learning.json" {
            assert_learning(&bytes)?;
        }
        names.push(name);
    }
    // This fixture has no saved card audio.
    assert_eq!(names, ["learning.json"]);
    Ok(())
}

#[test]
fn subtitle_export_returns_all_written_paths_for_only_the_selected_media() {
    let temporary = tempfile::tempdir().unwrap();
    let state = Services::open(temporary.path().join("data")).unwrap();
    seed(
        &state,
        "first",
        "Selected original.",
        Some("選択した翻訳。"),
    );
    seed(&state, "second", "Unrelated original.", None);
    for format in ["srt", "vtt"] {
        let path = temporary.path().join(format!("result.{format}"));
        let translated = temporary
            .path()
            .join(format!("result.translation.{format}"));
        let paths = export_to_path(&state, format, Some("first"), &path).unwrap();
        assert_eq!(
            paths,
            vec![
                path.to_string_lossy().into_owned(),
                translated.to_string_lossy().into_owned()
            ]
        );
        let original = std::fs::read_to_string(&path).unwrap();
        assert!(original.contains("Selected original."));
        assert!(!original.contains("Unrelated original."));
        assert!(
            std::fs::read_to_string(translated)
                .unwrap()
                .contains("選択した翻訳。")
        );
    }
}

#[test]
fn subtitle_translation_collision_does_not_replace_existing_original() {
    let temporary = tempfile::tempdir().unwrap();
    let state = Services::open(temporary.path().join("data")).unwrap();
    seed(&state, "first", "Selected original.", Some("翻訳"));
    let path = temporary.path().join("result.srt");
    std::fs::write(&path, "Keep original").unwrap();
    std::fs::write(
        temporary.path().join("result.translation.srt"),
        "Keep translation",
    )
    .unwrap();
    assert!(export_to_path(&state, "srt", Some("first"), &path).is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "Keep original");
}

#[test]
fn source_blocks_are_retained_in_learning_exports_but_not_timed_subtitles() {
    let temporary = tempfile::tempdir().unwrap();
    let state = Services::open(temporary.path().join("data")).unwrap();
    seed(&state, "first", "Timed sentence.", None);
    let mut db = lock(&state.db).unwrap();
    let timed = db.list_segments("first").unwrap().remove(0);
    let mut block = timed.clone();
    block.id = "source-block".into();
    block.text = "Received text with uncertain timing.".into();
    block.timing_precision = "source_block".into();
    db.set_segments("first", &[timed, block.clone()]).unwrap();
    drop(db);
    let subtitle = temporary.path().join("result.srt");
    export_to_path(&state, "srt", Some("first"), &subtitle).unwrap();
    let text = std::fs::read_to_string(&subtitle).unwrap();
    assert!(text.contains("Timed sentence."));
    assert!(!text.contains(&block.text));
    lock(&state.db)
        .unwrap()
        .set_segments("first", &[block])
        .unwrap();
    assert!(export_to_path(&state, "srt", Some("first"), &subtitle).is_err());
    assert_eq!(std::fs::read_to_string(&subtitle).unwrap(), text);
    let learning = temporary.path().join("learning.json");
    export_to_path(&state, "json", Some("first"), &learning).unwrap();
    assert!(
        std::fs::read_to_string(learning)
            .unwrap()
            .contains("Received text with uncertain timing.")
    );
}
