//! AI request plans and the task/output contracts they freeze.
mod audio;
mod output;
mod plan;
mod scene;
mod task;

pub use audio::{hash_file, AudioAttachment};
pub(crate) use output::valid_timing_metadata;
pub use output::{
    cue_precision, is_cue_precision, CueTranslation, GeneratedCue, OutputFailureReason,
    ParsedOutput, VocabularyItem, WordAnchor,
};
pub(crate) use output::{parse_output, parse_text_output};
pub use plan::{
    PreparationBinding, PreparedJob, RequestScope, TextFailurePolicy, TranscriptApplyPolicy,
};
pub(crate) use scene::parse_decision_choices;
pub use scene::{ExampleQuery, SceneChoice, SceneNote, StudyScene};
pub(crate) use task::contains_term as contains_term_flexible;
pub use task::{RequestTask, SourceCue};
#[cfg(any(test, feature = "development-validation", feature = "e2e-fixtures"))]
pub use task::{AUDIO_MODEL, TRANSCRIBE_MODEL, VOCABULARY_MODEL};

#[cfg(test)]
use crate::AiError;
use serde::{Deserialize, Serialize};
#[cfg(test)]
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderCapability {
    pub model: String,
    pub available: bool,
    pub qualification: String,
}

/// Discovery and quality evidence do not constitute a model allowlist.
pub fn provider_capabilities() -> Vec<ProviderCapability> {
    Vec::new()
}

pub(crate) fn valid_project_id(s: &str) -> bool {
    (6..=63).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && s.as_bytes()[0].is_ascii_lowercase()
        && !s.ends_with('-')
}

fn valid_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod fixture_tests;

#[cfg(test)]
mod explanation_tests;
