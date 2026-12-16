//! New preparations use this policy; approved jobs retain their frozen requests.
use surtitle_ai::{AudioChunkProfile, AudioPreparationReceipt, VertexAudioPolicy};
use surtitle_core::{AiModelPreference, AppSettings};

pub(crate) fn vertex_policy(mode: &str, boundary_repair: bool) -> Option<VertexAudioPolicy> {
    profile(boundary_repair, mode).vertex_audio_policy()
}

pub(crate) fn profile(boundary_repair: bool, mode: &str) -> AudioChunkProfile {
    if boundary_repair {
        AudioChunkProfile::Legacy
    } else if mode == "transcribe" {
        AudioChunkProfile::VertexTranscribeFileSilence
    } else {
        AudioChunkProfile::VertexAudioFileSilence
    }
}

pub(crate) fn selected_model(
    settings: &AppSettings,
    selected: Option<AiModelPreference>,
) -> anyhow::Result<AiModelPreference> {
    use anyhow::Context;
    let model = selected
        .or_else(|| settings.ai_models.get("transcription").cloned())
        .context("Choose a transcription model in Settings")?;
    crate::application::models::execution_for(settings, "transcription", Some(model.clone()))?;
    Ok(model)
}

pub(crate) fn compatible(receipt: &AudioPreparationReceipt, boundary_repair: bool) -> bool {
    if boundary_repair {
        receipt.chunk_profile.unwrap_or(AudioChunkProfile::Legacy) == AudioChunkProfile::Legacy
    } else {
        matches!(
            receipt.chunk_profile,
            Some(
                AudioChunkProfile::VertexTranscribeFileSilence
                    | AudioChunkProfile::VertexAudioFileSilence
            )
        )
    }
}

pub(crate) fn compatible_selected(
    receipt: &AudioPreparationReceipt,
    boundary_repair: bool,
    selected: &AiModelPreference,
) -> bool {
    compatible(receipt, boundary_repair)
        && receipt.chunk_profile.unwrap_or(AudioChunkProfile::Legacy)
            == profile(boundary_repair, &selected.transcription_mode)
        && receipt.prepared_job.execution.vertex_audio_policy
            == vertex_policy(&selected.transcription_mode, boundary_repair)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparation_uses_dialog_mode_or_settings_default_independent_of_model_name() {
        let mut settings = AppSettings::default();
        let mut model = crate::application::models::preference_for(
            &crate::application::models::fixture_execution(),
            false,
        );
        model.model_id = "chosen-audio-model".into();
        settings
            .ai_models
            .insert("transcription".into(), model.clone());
        let fallback = selected_model(&settings, None).unwrap();
        assert_eq!(
            profile(false, &fallback.transcription_mode),
            AudioChunkProfile::VertexAudioFileSilence
        );
        model.transcription_mode = "transcribe".into();
        let override_model = selected_model(&settings, Some(model)).unwrap();
        assert_eq!(
            profile(false, &override_model.transcription_mode),
            AudioChunkProfile::VertexTranscribeFileSilence
        );
        assert_eq!(
            settings.ai_models["transcription"].transcription_mode,
            "subtitles"
        );
    }

    #[test]
    fn reviewed_repair_remains_one_complete_request_up_to_thirty_seconds() {
        let options = surtitle_ai::ChunkOptions::for_profile(profile(true, "transcribe"));
        let chunks = surtitle_ai::plan_chunks(0, 30_000 * 16, &[], options).unwrap();
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].request_duration_ms(), 30_000);
    }
}
