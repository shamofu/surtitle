//! Durable preferences publish to memory only after a successful atomic save.
use super::lock;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ops::Deref,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};
use surtitle_core::AppSettings;
use surtitle_tools::ToolSelections;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Preferences {
    #[cfg(feature = "e2e-test")]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mock_profile: bool,
    pub settings: AppSettings,
    #[serde(default)]
    pub playback: PlaybackPreferences,
    pub tools: ToolSelections,
    pub credential_id: Option<String>,
    #[serde(default)]
    pub openai_credential_id: Option<String>,
    #[serde(default, rename = "request_generations_v1")]
    pub quote_generations: HashMap<String, u64>,
    #[serde(default, rename = "prepared_requests_v1")]
    pub quotes: HashMap<String, QuoteContext>,
    #[serde(default)]
    pub probes: HashMap<String, surtitle_tools::ProbeReport>,
    #[serde(default)]
    pub update_checks: HashMap<String, UpdateCheck>,
    #[serde(default, rename = "ai_continuations_v1")]
    pub ai_continuations: HashMap<String, super::continuations::AiContinuation>,
}

impl Preferences {
    pub fn credential_for(&self, provider: surtitle_core::AiProvider) -> Option<&str> {
        match provider {
            surtitle_core::AiProvider::Vertex => self.credential_id.as_deref(),
            surtitle_core::AiProvider::Openai => self.openai_credential_id.as_deref(),
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaybackPreferences {
    #[serde(
        default = "default_playback_volume",
        deserialize_with = "deserialize_playback_volume"
    )]
    pub volume: f64,
}
impl Default for PlaybackPreferences {
    fn default() -> Self {
        Self {
            volume: default_playback_volume(),
        }
    }
}
fn default_playback_volume() -> f64 {
    80.
}
pub(super) fn validate_playback_volume(volume: f64) -> Result<()> {
    anyhow::ensure!(
        volume.is_finite() && (0.0..=100.).contains(&volume),
        "Volume must be a finite number between 0 and 100"
    );
    Ok(())
}
fn deserialize_playback_volume<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<f64, D::Error> {
    let volume = f64::deserialize(deserializer)?;
    validate_playback_volume(volume).map_err(serde::de::Error::custom)?;
    Ok(volume)
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheck {
    pub checked_at_ms: i64,
    pub version: String,
    #[serde(default)]
    pub install_id: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuoteContext {
    pub media_id: String,
    pub kind: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

pub struct PreferencesStore {
    path: PathBuf,
    value: Mutex<Preferences>,
    settings_update: Mutex<()>,
}
pub struct PreferencesRead<'a>(MutexGuard<'a, Preferences>);
impl Deref for PreferencesRead<'_> {
    type Target = Preferences;
    fn deref(&self) -> &Preferences {
        &self.0
    }
}
impl PreferencesStore {
    pub fn open(path: PathBuf) -> Result<Self> {
        let value = if path.is_file() {
            serde_json::from_reader(std::fs::File::open(&path)?)?
        } else {
            Preferences::default()
        };
        Ok(Self {
            path,
            value: Mutex::new(value),
            settings_update: Mutex::new(()),
        })
    }
    /// Serialize the complete preferences -> ledger -> playback settings transition.
    pub(super) fn settings_transition(&self) -> Result<MutexGuard<'_, ()>> {
        lock(&self.settings_update)
    }
    pub fn read(&self) -> Result<PreferencesRead<'_>> {
        Ok(PreferencesRead(lock(&self.value)?))
    }
    pub fn update<T>(&self, change: impl FnOnce(&mut Preferences) -> Result<T>) -> Result<T> {
        let mut current = lock(&self.value)?;
        let mut next = current.clone();
        let result = change(&mut next)?;
        self.save(&next)?;
        *current = next;
        Ok(result)
    }
    pub fn update_if(&self, change: impl FnOnce(&mut Preferences) -> Result<bool>) -> Result<()> {
        let mut current = lock(&self.value)?;
        let mut next = current.clone();
        if change(&mut next)? {
            self.save(&next)?;
            *current = next;
        }
        Ok(())
    }
    fn save(&self, value: &Preferences) -> Result<()> {
        validate_playback_volume(value.playback.volume)?;
        surtitle_core::store::write_json_atomic(&self.path, value)
    }
    #[cfg(test)]
    pub(super) fn test_value(&self) -> Result<MutexGuard<'_, Preferences>> {
        lock(&self.value)
    }
    #[cfg(test)]
    pub(super) fn save_test_value(&self, value: &Preferences) -> Result<()> {
        self.save(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_databases_keep_credentials_and_preferences_but_do_not_resume_old_work() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preferences.json");
        let mut json = serde_json::to_value(Preferences::default()).unwrap();
        json["settings"]["locale"] = "en".into();
        json["credential_id"] = "previous-key-id".into();
        json["openai_credential_id"] = "another-key-id".into();
        json["quote_generations"] = serde_json::json!({"old-job":12});
        json["quotes"] = serde_json::json!({"old-job":{"media_id":"old","kind":"translate","start_ms":0,"end_ms":1000}});
        json["ai_continuations"] = serde_json::json!({"old":"old-format input"});
        std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
        let prefs = PreferencesStore::open(path).unwrap();
        let restored = prefs.read().unwrap();
        assert_eq!(restored.settings.locale, "en");
        assert_eq!(restored.credential_id.as_deref(), Some("previous-key-id"));
        assert_eq!(
            restored.openai_credential_id.as_deref(),
            Some("another-key-id")
        );
        assert!(
            restored.quotes.is_empty()
                && restored.quote_generations.is_empty()
                && restored.ai_continuations.is_empty()
        );
    }

    #[test]
    fn playback_volume_defaults_for_existing_preferences_and_reopens_saved_values() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preferences.json");
        let mut previous = serde_json::to_value(Preferences::default()).unwrap();
        previous.as_object_mut().unwrap().remove("playback");
        std::fs::write(&path, serde_json::to_vec(&previous).unwrap()).unwrap();
        assert_eq!(
            PreferencesStore::open(path.clone())
                .unwrap()
                .read()
                .unwrap()
                .playback
                .volume,
            80.
        );
        previous["playback"] = serde_json::json!({});
        std::fs::write(&path, serde_json::to_vec(&previous).unwrap()).unwrap();
        let store = PreferencesStore::open(path.clone()).unwrap();
        assert_eq!(store.read().unwrap().playback.volume, 80.);
        for volume in [37.5, 0., 100.] {
            store
                .update(|preferences| {
                    preferences.playback.volume = volume;
                    Ok(())
                })
                .unwrap();
            assert_eq!(
                PreferencesStore::open(path.clone())
                    .unwrap()
                    .read()
                    .unwrap()
                    .playback
                    .volume,
                volume
            );
        }
    }
    #[test]
    fn playback_volume_rejects_invalid_disk_values_and_does_not_publish_invalid_updates() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preferences.json");
        let store = PreferencesStore::open(path.clone()).unwrap();
        store.update(|_| Ok(())).unwrap();
        let saved = std::fs::read(&path).unwrap();
        for volume in [-1., 101., f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(
                store
                    .update(|preferences| {
                        preferences.playback.volume = volume;
                        Ok(())
                    })
                    .is_err()
            );
            assert_eq!(store.read().unwrap().playback.volume, 80.);
            assert_eq!(std::fs::read(&path).unwrap(), saved);
        }
        for invalid in [
            serde_json::json!(-1),
            serde_json::json!(101),
            serde_json::json!(null),
            serde_json::json!("37"),
        ] {
            let mut value: serde_json::Value = serde_json::from_slice(&saved).unwrap();
            value["playback"]["volume"] = invalid;
            std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
            assert!(PreferencesStore::open(path.clone()).is_err());
        }
    }
    #[test]
    fn failed_save_and_failed_change_publish_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preferences.json");
        let store = PreferencesStore::open(path.clone()).unwrap();
        store
            .update(|p| {
                p.settings.locale = "en".into();
                Ok(())
            })
            .unwrap();
        let saved = std::fs::read(&path).unwrap();
        assert!(
            store
                .update::<()>(|p| {
                    p.settings.locale = "ja".into();
                    anyhow::bail!("rejected")
                })
                .is_err()
        );
        assert_eq!(store.read().unwrap().settings.locale, "en");
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(
            store
                .update(|p| {
                    p.settings.locale = "ja".into();
                    Ok(())
                })
                .is_err()
        );
        assert_eq!(store.read().unwrap().settings.locale, "en");
    }
    #[test]
    fn patches_keep_other_fields_and_survive_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preferences.json");
        let store = PreferencesStore::open(path.clone()).unwrap();
        store
            .update(|p| {
                p.settings.locale = "en".into();
                Ok(())
            })
            .unwrap();
        store
            .update(|p| {
                p.settings.theme = "light".into();
                Ok(())
            })
            .unwrap();
        let reopened = PreferencesStore::open(path).unwrap();
        let value = reopened.read().unwrap();
        assert_eq!(value.settings.locale, "en");
        assert_eq!(value.settings.theme, "light");
    }
}
