// SPDX-License-Identifier: GPL-3.0-or-later
use crate::application::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use surtitle_ai::{
    CredentialMetadata, CredentialVault, ExecutionConfig, ThinkingConfig, VertexDiscovery,
};
use surtitle_core::{AiModelPreference, AiProvider, AppSettings};

pub(crate) fn execution_for(
    settings: &AppSettings,
    purpose: &str,
    selected: Option<AiModelPreference>,
) -> Result<ExecutionConfig> {
    let model = selected
        .or_else(|| {
            settings
                .models_for(settings.active_provider)
                .get(purpose)
                .cloned()
        })
        .context("Select a model in the AI settings or this job")?;
    validate_model_for(
        &model,
        &settings.vertex_location,
        false,
        settings.active_provider,
        purpose,
    )?;
    Ok(to_execution_for(
        &model,
        &settings.vertex_location,
        settings.active_provider,
        purpose,
    ))
}

pub(crate) fn to_execution(model: &AiModelPreference, location: &str) -> ExecutionConfig {
    ExecutionConfig {
        provider: AiProvider::Vertex,
        vertex_audio_policy: None,
        openai_audio_chunking_strategy: None,
        openai_audio_language_hint_format: None,
        openai_audio_prompt: None,
        model_id: model.model_id.trim().to_owned(),
        response_mode: surtitle_ai::ResponseMode::StreamGenerateContent,
        location: location.to_owned(),
        max_output_tokens: model.max_output_tokens,
        thinking: match (&model.thinking_level, model.thinking_budget) {
            (Some(level), _) => ThinkingConfig::Level {
                level: level.clone(),
            },
            (_, Some(tokens)) => ThinkingConfig::Budget { tokens },
            _ => ThinkingConfig::Omit,
        },
    }
}

fn to_execution_for(
    model: &AiModelPreference,
    location: &str,
    provider: AiProvider,
    purpose: &str,
) -> ExecutionConfig {
    let mut execution = to_execution(model, location);
    execution.provider = provider;
    execution.response_mode = response_mode(provider, purpose, &model.transcription_mode);
    if model.recommended_output_tokens {
        execution.max_output_tokens = surtitle_ai::recommended_output_tokens(
            provider,
            &model.model_id,
            execution.response_mode,
        );
    }
    if provider == AiProvider::Openai {
        execution.location = "global".into();
        execution.thinking = ThinkingConfig::Omit;
    }
    execution
}

fn response_mode(provider: AiProvider, purpose: &str, mode: &str) -> surtitle_ai::ResponseMode {
    use surtitle_ai::ResponseMode::*;
    match (provider, purpose, mode) {
        (AiProvider::Openai, "transcription", _) => AudioTranscriptions,
        (AiProvider::Openai, _, _) => StreamResponses,
        (AiProvider::Vertex, "transcription", "transcribe") => GenerateContent,
        (AiProvider::Vertex, _, _) => StreamGenerateContent,
    }
}

pub(crate) fn recommended_tokens(
    provider: AiProvider,
    purpose: &str,
    model_id: &str,
    mode: &str,
) -> u32 {
    surtitle_ai::recommended_output_tokens(
        provider,
        model_id,
        response_mode(provider, purpose, mode),
    )
}

pub(crate) fn preference_for(execution: &ExecutionConfig, transcribe: bool) -> AiModelPreference {
    AiModelPreference {
        model_id: execution.model_id.clone(),
        transcription_mode: if transcribe {
            "transcribe"
        } else {
            "subtitles"
        }
        .into(),
        recommended_output_tokens: false,
        max_output_tokens: execution.max_output_tokens,
        thinking_level: match &execution.thinking {
            ThinkingConfig::Level { level } => Some(level.clone()),
            _ => None,
        },
        thinking_budget: match execution.thinking {
            ThinkingConfig::Budget { tokens } => Some(tokens),
            _ => None,
        },
    }
}

fn validate_model(model: &AiModelPreference, location: &str, allow_empty: bool) -> Result<()> {
    validate_model_for(
        model,
        location,
        allow_empty,
        AiProvider::Vertex,
        "vocabulary",
    )
}

fn validate_model_for(
    model: &AiModelPreference,
    location: &str,
    allow_empty: bool,
    provider: AiProvider,
    purpose: &str,
) -> Result<()> {
    ensure!(
        ["transcribe", "subtitles"].contains(&model.transcription_mode.as_str()),
        "Choose a transcription API mode"
    );
    ensure!(
        model.thinking_level.is_none() || model.thinking_budget.is_none(),
        "Choose either thinking level or thinking budget"
    );
    if allow_empty && model.model_id.trim().is_empty() {
        return Ok(());
    }
    if provider == AiProvider::Openai {
        ensure!(
            model.thinking_level.is_none() && model.thinking_budget.is_none(),
            "Vertex thinking settings cannot be used with OpenAI"
        );
    }
    to_execution_for(model, location, provider, purpose).validate()?;
    Ok(())
}

pub(crate) fn validate_settings(settings: &AppSettings) -> Result<()> {
    ensure!(
        ["system", "reduce"].contains(&settings.motion_preference.as_str()),
        "Invalid animation preference"
    );
    ensure!(
        ["review", "preview"].contains(&settings.caption_gap_mode.as_str()),
        "Invalid caption gap mode"
    );
    ensure!(
        !settings.vertex_location.is_empty()
            && settings.vertex_location.len() <= 63
            && settings
                .vertex_location
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "Invalid Vertex location"
    );
    ensure!(settings.ai_models.len() <= 4, "Invalid AI preferences");
    for (purpose, model) in &settings.ai_models {
        ensure!(
            ["transcription", "vocabulary", "explanation", "translation"]
                .contains(&purpose.as_str()),
            "Invalid AI purpose"
        );
        validate_model(model, &settings.vertex_location, true)?;
    }
    ensure!(
        settings.openai.ai_models.len() <= 4,
        "Invalid OpenAI preferences"
    );
    for (purpose, model) in &settings.openai.ai_models {
        ensure!(
            ["transcription", "vocabulary", "explanation", "translation"]
                .contains(&purpose.as_str()),
            "Invalid AI purpose"
        );
        validate_model_for(model, "global", true, AiProvider::Openai, purpose)?;
    }
    Ok(())
}

#[cfg(any(test, feature = "e2e-test"))]
pub(crate) fn fixture_execution() -> ExecutionConfig {
    ExecutionConfig {
        vertex_audio_policy: None,
        openai_audio_chunking_strategy: None,
        openai_audio_language_hint_format: None,
        openai_audio_prompt: None,
        provider: AiProvider::Vertex,
        model_id: "gemini-offline-fixture".into(),
        response_mode: surtitle_ai::ResponseMode::GenerateContent,
        location: "global".into(),
        max_output_tokens: 12288,
        thinking: ThinkingConfig::Omit,
    }
}

pub async fn list_vertex_models(
    state: AppState,
    location: Option<String>,
) -> std::result::Result<Vec<surtitle_ai::DiscoveredModel>, String> {
    #[cfg(feature = "e2e-test")]
    if state.mock_scenario().is_some() {
        return Ok(super::ai::fixtures::mock_models(AiProvider::Vertex));
    }
    async {
        let (credential, location) = {
            let prefs = state.preferences.read()?;
            (
                prefs
                    .credential_id
                    .clone()
                    .context("Import a service-account key in Settings")?,
                location.unwrap_or_else(|| prefs.settings.vertex_location.clone()),
            )
        };
        let discovery =
            VertexDiscovery::new(CredentialVault::new(state.root.join("credentials"))?)?;
        Ok(discovery.list_models(&credential, &location).await?)
    }
    .await
    .map_err(err)
}

use super::playback::configure_sentence_pause;
type IpcResult<T> = std::result::Result<T, String>;

pub(super) fn reconcile_credential_project(
    preferences: &PreferencesStore,
    root: &std::path::Path,
) -> Result<()> {
    #[cfg(feature = "e2e-test")]
    if preferences.read()?.mock_profile {
        return Ok(());
    }
    let credential_id = preferences.read()?.credential_id.clone();
    let Some(credential_id) = credential_id else {
        return Ok(());
    };
    let vault = CredentialVault::new(root.join("credentials"))?;
    // An unavailable key must not prevent offline learning or a replacement import.
    // Only validated metadata can repair an old manually entered project ID.
    if let Ok(metadata) = vault.metadata(&credential_id) {
        apply_credential_metadata(preferences, &metadata)?;
    }
    Ok(())
}

fn apply_credential_metadata(
    preferences: &PreferencesStore,
    metadata: &CredentialMetadata,
) -> Result<()> {
    preferences.update_if(|p| {
        // A newer import wins if identity changed while the old key was being read.
        if p.credential_id.as_deref() != Some(metadata.id.as_str()) {
            return Ok(false);
        }
        if p.settings.vertex_project == metadata.project_id && p.settings.credential_configured {
            return Ok(false);
        }
        p.settings.vertex_project.clone_from(&metadata.project_id);
        p.settings.credential_configured = true;
        Ok(true)
    })
}

fn validate_application_settings(settings: &AppSettings) -> Result<()> {
    ensure!(
        ["dark", "light", "system"].contains(&settings.theme.as_str())
            && ["ja", "en"].contains(&settings.locale.as_str()),
        "invalid settings"
    );
    ensure!(
        (0.7..=0.97).contains(&settings.retention),
        "invalid retention"
    );
    ensure!(
        settings.replay_context_ms <= 1000,
        "Playback context must be between 0 and 1000 ms"
    );
    ensure!(
        !settings.learning_language.trim().is_empty()
            && !settings.explanation_language.trim().is_empty(),
        "language is required"
    );
    ensure!(
        u64::from(settings.ai_pacing_interval_ms) <= surtitle_ai::MAX_PACING_INTERVAL_MS,
        "Block pacing interval must be between 0 and 60000 ms"
    );
    crate::application::models::validate_settings(settings)?;
    Ok(())
}

fn save_application_settings(state: &AppState, mut settings: AppSettings) -> Result<()> {
    let interval_ms = settings.ai_pacing_interval_ms;
    state.preferences.update(|preferences| {
        // Credential identity is owned by JSON import, never by a stale form.
        settings.vertex_project = preferences.settings.vertex_project.clone();
        settings.credential_configured = preferences.credential_id.is_some();
        settings.openai.credential_configured = preferences.openai_credential_id.is_some();
        let old = &preferences.settings;
        let changed = settings.active_provider != old.active_provider
            || settings.vertex_location != old.vertex_location
            || serde_json::to_value(&settings.ai_models)? != serde_json::to_value(&old.ai_models)?
            || serde_json::to_value(&settings.openai.ai_models)?
                != serde_json::to_value(&old.openai.ai_models)?;
        settings.ai_configuration_generation = old
            .ai_configuration_generation
            .checked_add(u64::from(changed))
            .context("AI configuration generation exhausted")?;
        preferences.settings = settings;
        Ok(())
    })?;
    state.ai.set_pacing_interval_ms(u64::from(interval_ms))?;
    Ok(())
}

fn refresh_playback_settings(state: &AppState) -> Result<()> {
    let mut playback = state.playback.operation()?;
    let media_id = playback.current_media();
    if let Some(media_id) = media_id {
        let segments = lock(&state.db)?.list_segments(&media_id)?;
        configure_sentence_pause(&mut playback, &segments, state.settings()?.sentence_pause)?;
    }
    Ok(())
}

/// Full-settings setup retained for service regression fixtures. Native autosave
/// updates individual settings under a revision check.
#[cfg(test)]
pub fn update_settings(state: AppState, settings: AppSettings) -> IpcResult<()> {
    (|| {
        let _transition = state.preferences.settings_transition()?;
        validate_application_settings(&settings)?;
        save_application_settings(&state, settings)?;
        refresh_playback_settings(&state)
    })()
    .map_err(err)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsState {
    pub(crate) settings: AppSettings,
    pub(crate) revision: String,
}

fn settings_state(state: &AppState) -> Result<SettingsState> {
    let settings = state.settings()?;
    let revision = surtitle_ai::sha256_bytes(&serde_json::to_vec(&settings)?);
    Ok(SettingsState { settings, revision })
}

pub fn get_settings_state(state: AppState) -> IpcResult<SettingsState> {
    (|| {
        let _transition = state.preferences.settings_transition()?;
        settings_state(&state)
    })()
    .map_err(err)
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsPatch {
    pub(crate) active_provider: Option<AiProvider>,
    pub(crate) openai_models: Option<std::collections::BTreeMap<String, AiModelPreference>>,
    pub(crate) theme: Option<String>,
    pub(crate) motion_preference: Option<String>,
    pub(crate) caption_gap_mode: Option<String>,
    pub(crate) locale: Option<String>,
    pub(crate) learning_language: Option<String>,
    pub(crate) explanation_language: Option<String>,
    pub(crate) vertex_location: Option<String>,
    pub(crate) retention: Option<f32>,
    pub(crate) sentence_pause: Option<bool>,
    pub(crate) review_autoplay_audio: Option<bool>,
    pub(crate) replay_context_ms: Option<u16>,
    pub(crate) proficiency: Option<String>,
    pub(crate) ai_models: Option<std::collections::BTreeMap<String, AiModelPreference>>,
    pub(crate) ai_pacing_interval_ms: Option<u32>,
}

impl SettingsPatch {
    fn has_preferences(&self) -> bool {
        self.active_provider.is_some()
            || self.openai_models.is_some()
            || self.theme.is_some()
            || self.motion_preference.is_some()
            || self.caption_gap_mode.is_some()
            || self.locale.is_some()
            || self.learning_language.is_some()
            || self.explanation_language.is_some()
            || self.vertex_location.is_some()
            || self.retention.is_some()
            || self.sentence_pause.is_some()
            || self.review_autoplay_audio.is_some()
            || self.replay_context_ms.is_some()
            || self.proficiency.is_some()
            || self.ai_models.is_some()
            || self.ai_pacing_interval_ms.is_some()
    }
    fn apply(self, settings: &mut AppSettings) {
        macro_rules! assign {
            ($($name:ident),+ $(,)?) => { $(if let Some(value) = self.$name { settings.$name = value; })+ };
        }
        assign!(
            active_provider,
            theme,
            motion_preference,
            caption_gap_mode,
            locale,
            learning_language,
            explanation_language,
            vertex_location,
            retention,
            sentence_pause,
            review_autoplay_audio,
            replay_context_ms,
            proficiency,
            ai_pacing_interval_ms
        );
        if let Some(models) = self.ai_models {
            settings.ai_models.extend(models);
        }
        if let Some(models) = self.openai_models {
            settings.openai.ai_models.extend(models);
        }
    }
}

pub fn update_settings_patch(
    state: AppState,
    expected_revision: String,
    patch: SettingsPatch,
) -> IpcResult<SettingsState> {
    (|| {
        let _transition = state.preferences.settings_transition()?;
        let current = settings_state(&state)?;
        ensure!(
            current.revision == expected_revision,
            "Settings changed; reload before saving"
        );
        if patch.has_preferences() {
            let playback_changed = patch
                .sentence_pause
                .is_some_and(|value| value != current.settings.sentence_pause);
            let mut settings = current.settings;
            patch.apply(&mut settings);
            validate_application_settings(&settings)?;
            save_application_settings(&state, settings)?;
            if playback_changed {
                refresh_playback_settings(&state)?;
            }
        }
        settings_state(&state)
    })()
    .map_err(err)
}

pub async fn import_credential(state: AppState) -> std::result::Result<bool, String> {
    let file = rfd::AsyncFileDialog::new()
        .add_filter("Service account JSON", &["json"])
        .pick_file()
        .await;
    import_credential_file(&state, file.as_ref().map(|file| file.path())).map_err(err)
}

fn import_credential_file(state: &AppState, file: Option<&std::path::Path>) -> Result<bool> {
    let Some(file) = file else {
        return Ok(false);
    };
    #[cfg(feature = "e2e-test")]
    ensure!(
        state.mock_scenario().is_none(),
        "Mock AI uses a local fixture credential."
    );
    let _transition = state.preferences.settings_transition()?;
    let vault = CredentialVault::new(state.root.join("credentials"))?;
    let credential = vault.import_service_account(file)?;
    state.preferences.update(|p| {
        p.settings.vertex_project = credential.project_id;
        p.credential_id = Some(credential.id);
        p.settings.credential_configured = true;
        p.settings.ai_configuration_generation = p
            .settings
            .ai_configuration_generation
            .checked_add(1)
            .context("AI configuration generation exhausted")?;
        Ok(())
    })?;
    Ok(true)
}

pub(crate) fn verify_ai_selection(
    settings: &AppSettings,
    provider: Option<AiProvider>,
    generation: Option<u64>,
) -> Result<()> {
    ensure!(
        provider.is_none_or(|provider| provider == settings.active_provider)
            && generation
                .is_none_or(|generation| generation == settings.ai_configuration_generation),
        "AI settings changed. Review a new estimate."
    );
    Ok(())
}

pub fn save_openai_api_key(state: AppState, api_key: String) -> IpcResult<()> {
    let key = zeroize::Zeroizing::new(api_key);
    #[cfg(feature = "e2e-test")]
    if state.mock_scenario().is_some() {
        return Err("Mock AI uses a local fixture credential.".into());
    }
    (|| -> Result<()> {
        let _transition = state.preferences.settings_transition()?;
        let vault = CredentialVault::new(state.root.join("credentials"))?;
        let metadata = vault.save_openai_key(&key)?;
        state.preferences.update(|preferences| {
            preferences.openai_credential_id = Some(metadata.id);
            preferences.settings.openai.credential_configured = true;
            preferences.settings.ai_configuration_generation = preferences
                .settings
                .ai_configuration_generation
                .checked_add(1)
                .context("AI configuration generation exhausted")?;
            Ok(())
        })
    })()
    .map_err(err)
}

pub fn remove_openai_api_key(state: AppState) -> IpcResult<()> {
    #[cfg(feature = "e2e-test")]
    if state.mock_scenario().is_some() {
        return Err("Mock AI uses a local fixture credential.".into());
    }
    (|| -> Result<()> {
        let _transition = state.preferences.settings_transition()?;
        let id = state.preferences.read()?.openai_credential_id.clone();
        state.preferences.update(|preferences| {
            preferences.openai_credential_id = None;
            preferences.settings.openai.credential_configured = false;
            preferences.settings.ai_configuration_generation = preferences
                .settings
                .ai_configuration_generation
                .checked_add(1)
                .context("AI configuration generation exhausted")?;
            Ok(())
        })?;
        if let Some(id) = id {
            CredentialVault::new(state.root.join("credentials"))?.remove_openai_key(&id)?;
        }
        Ok(())
    })()
    .map_err(err)
}

pub async fn list_openai_models(state: AppState) -> IpcResult<Vec<surtitle_ai::DiscoveredModel>> {
    #[cfg(feature = "e2e-test")]
    if state.mock_scenario().is_some() {
        return Ok(super::ai::fixtures::mock_models(AiProvider::Openai));
    }
    async {
        let id = state
            .preferences
            .read()?
            .openai_credential_id
            .clone()
            .context("Save an OpenAI API key in Settings")?;
        let vault = CredentialVault::new(state.root.join("credentials"))?;
        Ok(surtitle_ai::list_openai_models(&vault, &id).await?)
    }
    .await
    .map_err(err)
}

#[cfg(test)]
mod settings_tests {
    use super::*;

    #[test]
    fn selected_minimal_thinking_survives_native_preference_conversion() {
        let mut preference = preference_for(&fixture_execution(), false);
        preference.model_id = "gemini-3.1-flash-lite".into();
        preference.thinking_level = Some("MINIMAL".into());
        let serialized = serde_json::to_value(&preference).unwrap();
        assert_eq!(serialized["thinkingLevel"], "MINIMAL");
        let selected = serde_json::from_value(serialized).unwrap();
        let execution =
            execution_for(&AppSettings::default(), "transcription", Some(selected)).unwrap();
        assert_eq!(
            execution.thinking,
            ThinkingConfig::Level {
                level: "MINIMAL".into()
            }
        );
        assert_eq!(
            preference_for(&execution, false).thinking_level.as_deref(),
            Some("MINIMAL")
        );
    }

    #[test]
    fn new_ai_jobs_stream_except_synchronous_transcribe_without_switching_models() {
        for purpose in ["vocabulary", "explanation", "translation", "transcription"] {
            for transcribe in [false, true] {
                let mut settings = AppSettings::default();
                let preference = preference_for(&fixture_execution(), transcribe);
                settings
                    .ai_models
                    .insert(purpose.into(), preference.clone());
                let expected = if purpose == "transcription" && transcribe {
                    surtitle_ai::ResponseMode::GenerateContent
                } else {
                    surtitle_ai::ResponseMode::StreamGenerateContent
                };
                let stored = execution_for(&settings, purpose, None).unwrap();
                assert_eq!(stored.response_mode, expected, "{purpose} / {transcribe}");
                assert_eq!(stored.model_id, preference.model_id);

                let mut selected = preference.clone();
                selected.model_id = "gemini-selected-fixture".into();
                let overridden = execution_for(&settings, purpose, Some(selected.clone())).unwrap();
                assert_eq!(
                    overridden.response_mode, expected,
                    "{purpose} / {transcribe}"
                );
                assert_eq!(overridden.model_id, selected.model_id);
            }
        }
    }

    #[test]
    fn motion_preference_is_saved_reopened_and_invalid_values_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        let state = Services::open(root.path().to_path_buf()).unwrap();
        assert_eq!(state.settings().unwrap().motion_preference, "system");
        let mut settings = state.settings().unwrap();
        settings.motion_preference = "reduce".into();
        update_settings(state.clone(), settings).unwrap();
        drop(state);
        let reopened = Services::open(root.path().to_path_buf()).unwrap();
        assert_eq!(reopened.settings().unwrap().motion_preference, "reduce");
        for invalid in ["", "always", "full"] {
            let mut settings = reopened.settings().unwrap();
            settings.motion_preference = invalid.into();
            assert!(update_settings(reopened.clone(), settings).is_err());
            assert_eq!(reopened.settings().unwrap().motion_preference, "reduce");
        }
        let mut settings = reopened.settings().unwrap();
        settings.motion_preference = "system".into();
        update_settings(reopened.clone(), settings).unwrap();
        assert_eq!(reopened.settings().unwrap().motion_preference, "system");
    }

    #[test]
    fn cancelled_or_failed_credential_import_never_reports_a_saved_key() {
        let root = tempfile::tempdir().unwrap();
        let state = Services::open(root.path().to_path_buf()).unwrap();
        assert!(!import_credential_file(&state, None).unwrap());
        let invalid = root.path().join("invalid-key.json");
        std::fs::write(&invalid, b"{}").unwrap();
        assert!(import_credential_file(&state, Some(&invalid)).is_err());
        assert!(!state.settings().unwrap().credential_configured);
        assert!(!root.path().join("preferences.json").exists());
    }

    #[test]
    fn old_form_cannot_replace_a_newly_imported_credential_identity() {
        let root = tempfile::tempdir().unwrap();
        let state = Services::open(root.path().to_path_buf()).unwrap();
        let mut old_form = state.settings().unwrap();
        old_form.vertex_project = "old-or-manually-entered".into();
        old_form.credential_configured = false;
        state
            .preferences
            .update(|p| {
                p.credential_id = Some("new-key".into());
                p.settings.vertex_project = "imported-project".into();
                p.settings.credential_configured = true;
                Ok(())
            })
            .unwrap();
        update_settings(state.clone(), old_form).unwrap();
        let settings = state.settings().unwrap();
        assert_eq!(settings.vertex_project, "imported-project");
        assert!(settings.credential_configured);
        assert_eq!(
            state.preferences.read().unwrap().credential_id.as_deref(),
            Some("new-key")
        );
    }

    #[test]
    fn credential_project_repair_requires_the_current_validated_identity() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preferences.json");
        let preferences = PreferencesStore::open(path.clone()).unwrap();
        preferences
            .update(|p| {
                p.credential_id = Some("current-key".into());
                p.settings.vertex_project = "incorrect-project".into();
                Ok(())
            })
            .unwrap();
        // Missing or unreadable keys leave offline settings available and unchanged.
        reconcile_credential_project(&preferences, root.path()).unwrap();
        assert_eq!(
            preferences.read().unwrap().settings.vertex_project,
            "incorrect-project"
        );
        let mut metadata = CredentialMetadata {
            id: "outdated-key".into(),
            project_id: "json-project".into(),
            client_email: "fixture@json-project.iam.gserviceaccount.com".into(),
            imported_at_ms: 0,
        };
        apply_credential_metadata(&preferences, &metadata).unwrap();
        assert_eq!(
            preferences.read().unwrap().settings.vertex_project,
            "incorrect-project"
        );
        metadata.id = "current-key".into();
        apply_credential_metadata(&preferences, &metadata).unwrap();
        let reopened = PreferencesStore::open(path).unwrap();
        assert_eq!(
            reopened.read().unwrap().settings.vertex_project,
            "json-project"
        );
        assert!(reopened.read().unwrap().settings.credential_configured);
    }
    fn patch(json: serde_json::Value) -> SettingsPatch {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn provider_profiles_survive_switches_and_restart() {
        let root = tempfile::tempdir().unwrap();
        let state = Services::open(root.path().to_path_buf()).unwrap();
        let initial = get_settings_state(state.clone()).unwrap();
        assert_eq!(initial.settings.active_provider, AiProvider::Vertex);
        assert!(initial.settings.openai.ai_models.is_empty());
        let mut openai_model = preference_for(&fixture_execution(), false);
        openai_model.model_id = "openai-text-fixture".into();
        let selected = update_settings_patch(
            state.clone(),
            initial.revision,
            patch(serde_json::json!({
                "activeProvider":"openai", "openaiModels":{"translation":openai_model}
            })),
        )
        .unwrap();
        assert_eq!(selected.settings.ai_configuration_generation, 1);
        let switched = update_settings_patch(
            state.clone(),
            selected.revision,
            patch(serde_json::json!({"activeProvider":"vertex"})),
        )
        .unwrap();
        assert_eq!(switched.settings.ai_configuration_generation, 2);
        assert_eq!(
            switched.settings.openai.ai_models["translation"].model_id,
            "openai-text-fixture"
        );
        let disk: serde_json::Value = serde_json::from_reader(
            std::fs::File::open(root.path().join("preferences.json")).unwrap(),
        )
        .unwrap();
        for field in ["dailyBudgetUsd", "monthlyBudgetUsd", "perJobBudgetUsd"] {
            assert!(disk["settings"].get(field).is_none());
            assert!(disk["settings"]["openai"].get(field).is_none());
        }
        drop(state);
        let reopened = Services::open(root.path().to_path_buf()).unwrap();
        assert_eq!(
            reopened.settings().unwrap().openai.ai_models["translation"].model_id,
            "openai-text-fixture"
        );
    }

    #[cfg(windows)]
    #[test]
    fn openai_key_is_write_only_and_replacement_invalidates_only_its_identity() {
        let root = tempfile::tempdir().unwrap();
        let state = Services::open(root.path().to_path_buf()).unwrap();
        state
            .preferences
            .update(|p| {
                p.credential_id = Some("vertex-fixture".into());
                Ok(())
            })
            .unwrap();
        save_openai_api_key(state.clone(), "sk-test-fixture-first-key".into()).unwrap();
        let first = state
            .preferences
            .read()
            .unwrap()
            .openai_credential_id
            .clone()
            .unwrap();
        assert!(state.settings().unwrap().openai.credential_configured);
        save_openai_api_key(state.clone(), "sk-test-fixture-replacement-key".into()).unwrap();
        let saved = state.preferences.read().unwrap().clone();
        assert_ne!(saved.openai_credential_id.as_deref(), Some(first.as_str()));
        assert_eq!(saved.credential_id.as_deref(), Some("vertex-fixture"));
        let disk = std::fs::read_to_string(root.path().join("preferences.json")).unwrap();
        assert!(!disk.contains("sk-test-fixture"));
        assert!(
            !serde_json::to_string(&state.settings().unwrap())
                .unwrap()
                .contains("sk-test-fixture")
        );
        remove_openai_api_key(state.clone()).unwrap();
        assert!(!state.settings().unwrap().openai.credential_configured);
        assert_eq!(
            state.preferences.read().unwrap().credential_id.as_deref(),
            Some("vertex-fixture")
        );
    }

    #[test]
    fn caption_gap_mode_patch_persists_without_replacing_other_preferences() {
        let root = tempfile::tempdir().unwrap();
        let state = Services::open(root.path().to_path_buf()).unwrap();
        let initial = get_settings_state(state.clone()).unwrap();
        assert_eq!(initial.settings.caption_gap_mode, "review");
        let saved = update_settings_patch(
            state.clone(),
            initial.revision.clone(),
            patch(serde_json::json!({"captionGapMode":"preview"})),
        )
        .unwrap();
        assert_eq!(saved.settings.caption_gap_mode, "preview");
        assert_eq!(saved.settings.theme, initial.settings.theme);
        assert_eq!(
            saved.settings.replay_context_ms,
            initial.settings.replay_context_ms
        );
        assert!(
            update_settings_patch(
                state.clone(),
                initial.revision,
                patch(serde_json::json!({"captionGapMode":"review"}))
            )
            .is_err()
        );
        for invalid in ["", "current", "Preview"] {
            assert!(
                update_settings_patch(
                    state.clone(),
                    saved.revision.clone(),
                    patch(serde_json::json!({"captionGapMode":invalid}))
                )
                .is_err()
            );
            let unchanged = get_settings_state(state.clone()).unwrap();
            assert_eq!(unchanged.revision, saved.revision);
            assert_eq!(unchanged.settings.caption_gap_mode, "preview");
        }
        drop(state);
        let reopened = Services::open(root.path().to_path_buf()).unwrap();
        assert_eq!(reopened.settings().unwrap().caption_gap_mode, "preview");
        let current = get_settings_state(reopened.clone()).unwrap();
        let reviewed = update_settings_patch(
            reopened,
            current.revision,
            patch(serde_json::json!({"captionGapMode":"review"})),
        )
        .unwrap();
        assert_eq!(reviewed.settings.caption_gap_mode, "review");
    }

    #[test]
    fn autosave_patch_has_one_authority_and_cannot_apply_a_stale_revision() {
        let root = tempfile::tempdir().unwrap();
        let state = Services::open(root.path().to_path_buf()).unwrap();
        let initial = get_settings_state(state.clone()).unwrap();
        let saved = update_settings_patch(
            state.clone(),
            initial.revision.clone(),
            patch(serde_json::json!({"theme":"light"})),
        )
        .unwrap();
        assert_eq!(saved.settings.theme, "light");
        assert!(
            update_settings_patch(
                state.clone(),
                initial.revision,
                patch(serde_json::json!({"locale":"en"}))
            )
            .is_err()
        );
        assert!(
            update_settings_patch(
                state.clone(),
                saved.revision.clone(),
                patch(serde_json::json!({"retention":0.1}))
            )
            .is_err()
        );
        let next = update_settings_patch(
            state.clone(),
            saved.revision,
            patch(serde_json::json!({"locale":"en"})),
        )
        .unwrap();
        assert_eq!(next.settings.locale, "en");
        assert_eq!(next.settings.theme, "light");
        for field in [
            "credentialConfigured",
            "credentialId",
            "vertexProject",
            "privateKey",
        ] {
            assert!(
                serde_json::from_value::<SettingsPatch>(serde_json::json!({field:"forbidden"}))
                    .is_err()
            );
        }
    }

    #[test]
    fn pacing_preference_survives_restart_and_only_changes_the_local_dispatch_interval() {
        let root = tempfile::tempdir().unwrap();
        let state = Services::open(root.path().to_path_buf()).unwrap();
        let initial = get_settings_state(state.clone()).unwrap();
        assert_eq!(state.ai.pacing_interval_ms(), 15_000);
        let updated = update_settings_patch(
            state.clone(),
            initial.revision,
            patch(serde_json::json!({"aiPacingIntervalMs": 42_000})),
        )
        .unwrap();
        assert_eq!(state.ai.pacing_interval_ms(), 42_000);
        assert_eq!(
            updated.settings.ai_configuration_generation,
            initial.settings.ai_configuration_generation
        );
        assert!(
            update_settings_patch(
                state.clone(),
                updated.revision,
                patch(serde_json::json!({"aiPacingIntervalMs": 60_001})),
            )
            .is_err()
        );
        drop(state);
        let reopened = Services::open(root.path().to_path_buf()).unwrap();
        assert_eq!(reopened.settings().unwrap().ai_pacing_interval_ms, 42_000);
        assert_eq!(reopened.ai.pacing_interval_ms(), 42_000);
    }

    #[test]
    fn settings_patch_round_trips_review_autoplay_audio_without_resetting_defaults() {
        let root = tempfile::tempdir().unwrap();
        let state = Services::open(root.path().to_path_buf()).unwrap();
        let initial = get_settings_state(state.clone()).unwrap();
        assert!(!initial.settings.review_autoplay_audio);

        let enabled = update_settings_patch(
            state.clone(),
            initial.revision,
            patch(serde_json::json!({ "reviewAutoplayAudio": true })),
        )
        .unwrap();
        assert!(enabled.settings.review_autoplay_audio);

        let disabled = update_settings_patch(
            state.clone(),
            enabled.revision,
            patch(serde_json::json!({ "reviewAutoplayAudio": false })),
        )
        .unwrap();
        assert!(!disabled.settings.review_autoplay_audio);

        assert!(
            serde_json::from_value::<SettingsPatch>(
                serde_json::json!({ "reviewAutoplayAudio": "yes" }),
            )
            .is_err()
        );

        let reenabled = update_settings_patch(
            state.clone(),
            disabled.revision,
            patch(serde_json::json!({ "reviewAutoplayAudio": true })),
        )
        .unwrap();
        assert!(reenabled.settings.review_autoplay_audio);

        drop(state);
        let reopened = Services::open(root.path().to_path_buf()).unwrap();
        assert!(reopened.settings().unwrap().review_autoplay_audio);
    }
}
