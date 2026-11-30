use super::*;

#[cfg(all(test, feature = "e2e-test"))]
pub(crate) use mock::configure_mock;
#[cfg(feature = "e2e-test")]
pub(crate) use mock::{configure_mock_from_environment, mock_models};

#[cfg(feature = "e2e-test")]
mod mock {
    use super::*;
    use surtitle_core::AiProvider;

    fn model_id(provider: AiProvider, transcription: bool) -> &'static str {
        match (provider, transcription) {
            (AiProvider::Vertex, _) => "gemini-offline-fixture",
            (AiProvider::Openai, true) => "gpt-offline-fixture-transcribe",
            (AiProvider::Openai, false) => "gpt-offline-fixture",
        }
    }

    pub(crate) fn mock_models(provider: AiProvider) -> Vec<DiscoveredModel> {
        let mut ids = vec![model_id(provider, false)];
        if provider == AiProvider::Openai {
            ids.push(model_id(provider, true));
        }
        ids.into_iter()
            .map(|id| DiscoveredModel {
                id: id.into(),
                display_name: format!("{id} (offline mock)"),
                launch_stage: None,
                version: None,
            })
            .collect()
    }

    pub(crate) fn configure_mock(state: &AppState, scenario: MockScenario) -> Result<()> {
        state.preferences.update_if(|prefs| {
            if prefs.mock_profile {
                return Ok(false);
            }
            ensure!(
                prefs.credential_id.is_none() && prefs.openai_credential_id.is_none(),
                "Start mock AI with a new isolated fixture profile"
            );
            prefs.mock_profile = true;
            prefs.settings.locale = "en".into();
            prefs.credential_id = Some("mock-vertex".into());
            prefs.openai_credential_id = Some("mock-openai".into());
            prefs.settings.credential_configured = true;
            prefs.settings.openai.credential_configured = true;
            prefs.settings.vertex_project = "mock-project".into();
            for (provider, models) in [
                (AiProvider::Vertex, &mut prefs.settings.ai_models),
                (AiProvider::Openai, &mut prefs.settings.openai.ai_models),
            ] {
                for purpose in ["transcription", "translation", "vocabulary", "explanation"] {
                    let transcription = purpose == "transcription";
                    let mut model = crate::application::models::preference_for(
                        &crate::application::models::fixture_execution(),
                        transcription,
                    );
                    model.model_id = model_id(provider, transcription).into();
                    models.insert(purpose.into(), model);
                }
            }
            Ok(true)
        })?;
        if let Err(new) = state.ai_session.mock_scenario.set(scenario) {
            ensure!(
                state.mock_scenario() == Some(new),
                "Mock AI scenario already configured"
            );
        }
        Ok(())
    }

    pub(crate) fn configure_mock_from_environment(state: &AppState) -> Result<()> {
        let Some(value) = std::env::var_os("SURTITLE_E2E_AI_SCENARIO") else {
            ensure!(
                !state.preferences.read()?.mock_profile,
                "Reopen this mock profile with SURTITLE_E2E_AI_SCENARIO"
            );
            return Ok(());
        };
        let scenario = value
            .to_str()
            .context("Invalid SURTITLE_E2E_AI_SCENARIO")?
            .parse()?;
        configure_mock(state, scenario)?;
        let ffmpeg = match std::env::var_os("SURTITLE_TEST_FFMPEG") {
            Some(path) => Some(PathBuf::from(path)),
            None => {
                if !matches!(
                    state.preferences.read()?.tools.ffmpeg,
                    surtitle_tools::ToolSelection::Managed
                ) || state
                    .tools
                    .manager
                    .installed(surtitle_tools::ToolKind::FfmpegPair)?
                    .is_some()
                {
                    return Ok(());
                }
                lock(&state.tools.candidates)?
                    .iter()
                    .find(|candidate| candidate.selectable && candidate.tool_id == "ffmpeg")
                    .map(|candidate| PathBuf::from(&candidate.path))
            }
        };
        if let Some(path) = ffmpeg {
            state
                .runtime
                .block_on(crate::application::tool_runtime::set_tool_provider(
                    state.clone(),
                    crate::application::tool_runtime::ProviderRequest {
                        tool_id: "ffmpeg".into(),
                        provider: "external".into(),
                        path: Some(path.to_string_lossy().into_owned()),
                    },
                ))
                .map_err(anyhow::Error::msg)?;
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn configure_offline_translation(state: &AppState) -> Result<()> {
    state.preferences.update(|prefs| {
        prefs.credential_id = Some("offline-fixture".into());
        prefs.settings.credential_configured = true;
        prefs.settings.vertex_project = "offline-project".into();
        prefs.settings.ai_models.insert(
            "translation".into(),
            crate::application::models::preference_for(
                &crate::application::models::fixture_execution(),
                false,
            ),
        );
        Ok(())
    })
}

#[cfg(feature = "e2e-test")]
/// A single predetermined persisted-response fixture, absent from normal builds.
/// It provides no alternate transport, credentials, clock, or arbitrary SQL IPC.
pub(crate) fn seed_ai_recovery_fixture(state: &AppState) -> Result<()> {
    let Some(preset) = std::env::var_os("SURTITLE_E2E_AI_RECOVERY") else {
        return Ok(());
    };
    ensure!(preset == "translation", "unknown AI recovery fixture");
    let isolated = std::env::var_os("SURTITLE_E2E_DATA_DIR")
        .context("AI recovery fixture needs an isolated data directory")?;
    let isolated = std::path::PathBuf::from(isolated);
    ensure!(
        isolated.is_absolute() && isolated.canonicalize()? == state.root.canonicalize()?,
        "AI recovery fixture data directory differs"
    );
    seed_saved_translation(state)
}

#[cfg(feature = "e2e-test")]
pub(crate) fn seed_saved_translation(state: &AppState) -> Result<()> {
    let title = "E2E saved translation recovery";
    if state.ai.list_jobs()?.iter().any(|job| job.title == title) {
        return Ok(());
    }
    let media_directory = state.root.join("media");
    std::fs::create_dir_all(&media_directory)?;
    let path = media_directory.join("e2e-ai-recovery.wav");
    // Two seconds of generated silence. No downloaded or copyrighted fixture.
    let pcm_len = 16000u32 * 2 * 2;
    let mut wav = Vec::with_capacity(pcm_len as usize + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(pcm_len + 36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&32000u32.to_le_bytes());
    wav.extend_from_slice(b"\x02\0\x10\0data");
    wav.extend_from_slice(&pcm_len.to_le_bytes());
    wav.resize(pcm_len as usize + 44, 0);
    std::fs::write(&path, wav)?;
    let media_id = "e2e-ai-recovery";
    let segments = vec![
        surtitle_core::SubtitleSegment {
            reading: None,
            timing_precision: "cue".into(),
            id: "e2e-ai-recovery-1".into(),
            media_id: media_id.into(),
            start_ms: 0,
            end_ms: 1000,
            text: "Hello.".into(),
            translation: None,
            status: "confirmed".into(),
            review_issues: vec![],
        },
        surtitle_core::SubtitleSegment {
            reading: None,
            timing_precision: "cue".into(),
            id: "e2e-ai-recovery-2".into(),
            media_id: media_id.into(),
            start_ms: 1000,
            end_ms: 2000,
            text: "See you tomorrow.".into(),
            translation: None,
            status: "confirmed".into(),
            review_issues: vec![],
        },
    ];
    {
        let mut db = lock(&state.db)?;
        db.put_media(&surtitle_core::Media {
            id: media_id.into(),
            title: title.into(),
            path: path.to_string_lossy().into_owned(),
            kind: "audio".into(),
            duration_ms: 2000,
            learning_language: "en".into(),
            explanation_language: "ja".into(),
            created_at: surtitle_core::now(),
            last_position_ms: 0,
            segment_count: segments.len(),
            card_count: 0,
            status: "ready".into(),
            error: None,
            audio_stream_index: Some(0),
            subtitle_stream_index: None,
        })?;
        db.set_segments(media_id, &segments)?;
    }
    let cues = segments
        .iter()
        .map(|s| SourceCue {
            id: s.id.clone(),
            start_ms: s.start_ms,
            end_ms: s.end_ms,
            text: s.text.clone(),
        })
        .collect::<Vec<_>>();
    let quote = state
        .ai
        .seed_translation_recovery_fixture(PreparedJob::new(
            title.into(),
            "e2e-project".into(),
            "unused-e2e-fixture".into(),
            PreparationBinding {
                media_id: media_id.into(),
                transcript_revision: transcript_fingerprint(&segments)?,
                source_sha256: sha256_bytes(&serde_json::to_vec(&cues)?),
                settings_sha256: settings_fingerprint(&state.preferences.read()?.settings)?,
            },
            vec![RequestTask::Translation {
                target_language: "ja".into(),
                cues,
                context_cues: vec![],
            }],
            crate::application::models::fixture_execution(),
        )?)?;
    state.preferences.update(|preferences| {
        preferences.quotes.insert(
            quote.id,
            QuoteContext {
                media_id: media_id.into(),
                kind: "translate".into(),
                start_ms: 0,
                end_ms: 2000,
            },
        );
        Ok(())
    })
}
