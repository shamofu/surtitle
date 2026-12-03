use crate::AudioClipRange;
use serde::{Deserialize, Serialize};

pub fn now() -> String {
    crate::datetime::format_utc(time::OffsetDateTime::now_utc())
}
pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    pub id: String,
    pub title: String,
    pub path: String,
    pub kind: String,
    pub duration_ms: u64,
    pub learning_language: String,
    pub explanation_language: String,
    pub created_at: String,
    pub last_position_ms: u64,
    pub segment_count: usize,
    pub card_count: usize,
    pub status: String,
    pub error: Option<String>,
    #[serde(default)]
    pub audio_stream_index: Option<u32>,
    #[serde(default)]
    pub subtitle_stream_index: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleSegment {
    pub id: String,
    pub media_id: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub translation: Option<String>,
    #[serde(default = "cue_timing", skip_serializing_if = "is_cue_timing")]
    pub timing_precision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<TranscriptReading>,
    #[serde(default = "confirmed")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub review_issues: Vec<SubtitleReviewIssue>,
}

impl SubtitleSegment {
    /// Bounds for listening or initializing a user-reviewed excerpt editor.
    pub fn listen_range(&self) -> [u64; 2] {
        self.reading
            .filter(|_| self.timing_precision == "source_block")
            .and_then(|reading| reading.listen_range_ms)
            .unwrap_or([self.start_ms, self.end_ms])
    }
}

/// Position within the submitted audio's transcript; a preview is only a listening aid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptReading {
    pub submission_start_ms: u64,
    pub submission_end_ms: u64,
    pub ordinal: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_range_ms: Option<[u64; 2]>,
}
impl TranscriptReading {
    pub fn key(reading: Option<Self>, fallback_start_ms: u64) -> (u64, u32) {
        reading.map_or((fallback_start_ms, 0), |r| {
            (r.submission_start_ms, r.ordinal)
        })
    }
    pub fn valid_for(self, start: u64, end: u64, precision: &str) -> bool {
        self.submission_start_ms <= start
            && start < end
            && end <= self.submission_end_ms
            && (precision != "source_block"
                || (start, end) == (self.submission_start_ms, self.submission_end_ms))
            && self
                .listen_range_ms
                .is_none_or(|[a, b]| precision == "source_block" && start <= a && a < b && b <= end)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleReviewIssue {
    pub id: String,
    pub kind: String,
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default)]
    pub alternatives: Vec<SubtitleReviewAlternative>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleReviewAlternative {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}
pub fn is_usable_subtitle_status(status: &str) -> bool {
    matches!(status, "confirmed" | "generated" | "generated_review")
}
fn confirmed() -> String {
    "confirmed".into()
}
fn cue_timing() -> String {
    "cue".into()
}
fn is_cue_timing(value: &str) -> bool {
    value == "cue"
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SentenceBoundary {
    Punctuation,
    Gap,
    EndOfSubtitles,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceRange {
    pub start_ms: u64,
    pub end_ms: u64,
    pub segment_ids: Vec<String>,
    pub boundary: SentenceBoundary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudyCard {
    pub id: String,
    pub examples: Vec<CardExample>,
    pub last_reviewed_example_id: Option<String>,
    pub term: String,
    pub meaning: String,
    pub example: String,
    pub language: String,
    pub due_at: String,
    pub created_at: String,
    pub review_count: u32,
    pub suspended: bool,
    #[serde(default)]
    pub translation: Option<String>,
    #[serde(default)]
    pub explanation: Option<String>,
    #[serde(default)]
    pub memory: Option<MemoryState>,
    #[serde(default)]
    pub last_review: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardExample {
    pub id: String,
    pub capture_key: String,
    pub saved_at: String,
    pub media_id: String,
    pub segment_id: String,
    pub source_cues: Vec<SubtitleSegment>,
    pub audio_path: Option<String>,
    pub audio_clip_range: Option<AudioClipRange>,
    pub audio_stream_index: Option<u32>,
    #[serde(default)]
    pub source_title: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

impl CardExample {
    pub fn original_text(&self) -> Option<String> {
        let text = self
            .source_cues
            .iter()
            .map(|cue| cue.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        (!text.trim().is_empty()).then_some(text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardDestination {
    New,
    Existing(String),
}

#[derive(Debug, Clone)]
pub struct CardPromotion {
    pub card: StudyCard,
    pub example_id: String,
    pub added: bool,
}

#[derive(Debug, Clone)]
pub enum CaptureResult {
    Candidate {
        view: crate::EditorDraftView,
        created: bool,
    },
    AlreadySaved {
        card_id: String,
        example_id: String,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MemoryState {
    pub stability: f32,
    pub difficulty: f32,
}
impl From<MemoryState> for fsrs::MemoryState {
    fn from(m: MemoryState) -> Self {
        Self {
            stability: m.stability,
            difficulty: m.difficulty,
        }
    }
}
impl From<fsrs::MemoryState> for MemoryState {
    fn from(m: fsrs::MemoryState) -> Self {
        Self {
            stability: m.stability,
            difficulty: m.difficulty,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewIntervals {
    pub again_minutes: u32,
    pub hard_days: u32,
    pub good_days: u32,
    pub easy_days: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewReceipt {
    pub card: StudyCard,
    pub review_id: String,
    pub learning_generation: String,
    pub previous_memory: Option<MemoryState>,
    pub previous_review_count: u32,
    pub previous_last_review: Option<String>,
    pub previous_due_at: String,
    pub previous_last_reviewed_example_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub id: String,
    pub card_id: String,
    pub rating: String,
    pub reviewed_at: String,
    pub scheduled_days: u32,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AiProvider {
    #[default]
    Vertex,
    Openai,
}
impl AiProvider {
    pub fn is_vertex(&self) -> bool {
        *self == Self::Vertex
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vertex => "vertex",
            Self::Openai => "openai",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OpenAiSettings {
    pub credential_configured: bool,
    pub ai_models: std::collections::BTreeMap<String, AiModelPreference>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub active_provider: AiProvider,
    #[serde(default)]
    pub ai_configuration_generation: u64,
    #[serde(default)]
    pub openai: OpenAiSettings,
    pub theme: String,
    #[serde(default = "default_motion_preference")]
    pub motion_preference: String,
    #[serde(default = "default_caption_gap_mode")]
    pub caption_gap_mode: String,
    pub locale: String,
    pub learning_language: String,
    pub explanation_language: String,
    pub vertex_project: String,
    pub vertex_location: String,
    pub credential_configured: bool,
    pub retention: f32,
    #[serde(default)]
    pub sentence_pause: bool,
    #[serde(default)]
    pub review_autoplay_audio: bool,
    #[serde(default = "default_replay_context")]
    pub replay_context_ms: u16,
    #[serde(default = "default_proficiency")]
    pub proficiency: String,
    #[serde(default)]
    pub ai_models: std::collections::BTreeMap<String, AiModelPreference>,
    #[serde(default = "default_ai_pacing_interval_ms")]
    pub ai_pacing_interval_ms: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiModelPreference {
    pub model_id: String,
    #[serde(default = "default_transcription_mode")]
    pub transcription_mode: String,
    /// Legacy saved numbers remain explicit until the user selects the model recommendation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recommended_output_tokens: bool,
    pub max_output_tokens: u32,
    pub thinking_level: Option<String>,
    pub thinking_budget: Option<i32>,
}
fn default_transcription_mode() -> String {
    "transcribe".into()
}
fn default_proficiency() -> String {
    "B1".into()
}
impl AppSettings {
    pub fn models_for(
        &self,
        provider: AiProvider,
    ) -> &std::collections::BTreeMap<String, AiModelPreference> {
        match provider {
            AiProvider::Vertex => &self.ai_models,
            AiProvider::Openai => &self.openai.ai_models,
        }
    }
    pub fn project_for(&self, provider: AiProvider) -> &str {
        match provider {
            AiProvider::Vertex => &self.vertex_project,
            AiProvider::Openai => "openai",
        }
    }
}
fn default_replay_context() -> u16 {
    150
}
fn default_motion_preference() -> String {
    "system".into()
}
fn default_caption_gap_mode() -> String {
    "review".into()
}
pub const DEFAULT_AI_PACING_INTERVAL_MS: u32 = 15_000;
fn default_ai_pacing_interval_ms() -> u32 {
    DEFAULT_AI_PACING_INTERVAL_MS
}
impl Default for AppSettings {
    fn default() -> Self {
        Self {
            active_provider: AiProvider::Vertex,
            ai_configuration_generation: 0,
            openai: OpenAiSettings::default(),
            theme: "dark".into(),
            motion_preference: default_motion_preference(),
            caption_gap_mode: default_caption_gap_mode(),
            locale: "ja".into(),
            learning_language: "en".into(),
            explanation_language: "ja".into(),
            vertex_project: String::new(),
            vertex_location: "global".into(),
            credential_configured: false,
            retention: 0.9,
            sentence_pause: false,
            review_autoplay_audio: false,
            replay_context_ms: default_replay_context(),
            proficiency: default_proficiency(),
            ai_models: Default::default(),
            ai_pacing_interval_ms: default_ai_pacing_interval_ms(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCard {
    pub media_id: String,
    pub segment_id: String,
    #[serde(default)]
    pub source_cue_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_range: Option<AudioClipRange>,
    pub term: String,
    pub meaning: String,
    pub example: String,
    #[serde(default)]
    pub translation: Option<String>,
    #[serde(default)]
    pub explanation: Option<String>,
}

/// Only editable study content. Scheduling and source audio are immutable here.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EditCard {
    pub id: String,
    pub term: String,
    pub meaning: String,
    pub example: String,
    pub translation: Option<String>,
    pub explanation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleVersion {
    pub id: String,
    pub media_id: String,
    pub created_at: String,
    pub label: String,
    pub stream_index: Option<u32>,
    pub segments: Vec<SubtitleSegment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LearningArchive {
    pub format: String,
    pub schema_version: u32,
    pub exported_at: String,
    pub media: Vec<Media>,
    pub segments: Vec<SubtitleSegment>,
    pub cards: Vec<StudyCard>,
    pub reviews: Vec<Review>,
    #[serde(default)]
    pub subtitle_versions: Vec<SubtitleVersion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub draft_study_selections: Vec<DraftStudySelection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub editor_drafts: Vec<crate::EditorDraft>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transcript_issues: Vec<crate::TranscriptIssueRecord>,
}

/// A local learning excerpt, independent of canonical subtitles and saved cards.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftStudySelection {
    pub id: String,
    pub media_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    pub version: u64,
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub source_start_ms: u64,
    pub source_end_ms: u64,
    pub cue_ids: Vec<String>,
    pub ordinal: Option<u32>,
    pub origin: String,
    pub timing: String,
    pub confirmed: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub source_snapshot: serde_json::Value,
}

impl DraftStudySelection {
    /// Exports preserve the bookmark without transferring operational authority.
    pub fn detached(&self) -> Self {
        let mut value = self.clone();
        value.job_id = None;
        value.source_snapshot = serde_json::Value::Null;
        value.confirmed = false;
        value
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftStudySelectionEdit {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub confirmed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DraftStudyCardFields {
    pub term: String,
    pub meaning: String,
    /// The persisted card always uses the confirmed selection text as its example.
    pub example: String,
    pub translation: Option<String>,
    pub explanation: Option<String>,
}

#[cfg(test)]
mod settings_tests {
    use super::AppSettings;

    #[test]
    fn missing_caption_gap_mode_defaults_to_review_and_preview_roundtrips() {
        let defaults = AppSettings::default();
        assert_eq!(defaults.caption_gap_mode, "review");
        let mut wire = serde_json::to_value(defaults).unwrap();
        wire.as_object_mut().unwrap().remove("captionGapMode");
        let legacy: AppSettings = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(legacy.caption_gap_mode, "review");
        wire["captionGapMode"] = serde_json::json!("preview");
        let preview: AppSettings = serde_json::from_value(wire).unwrap();
        assert_eq!(preview.caption_gap_mode, "preview");
        assert_eq!(
            serde_json::to_value(preview).unwrap()["captionGapMode"],
            "preview"
        );
    }

    #[test]
    fn missing_motion_preference_defaults_to_system_and_explicit_reduce_roundtrips() {
        let defaults = AppSettings::default();
        assert_eq!(defaults.motion_preference, "system");
        let mut wire = serde_json::to_value(defaults).unwrap();
        wire.as_object_mut().unwrap().remove("motionPreference");
        let legacy: AppSettings = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(legacy.motion_preference, "system");
        wire["motionPreference"] = serde_json::json!("reduce");
        let reduced: AppSettings = serde_json::from_value(wire).unwrap();
        assert_eq!(reduced.motion_preference, "reduce");
        assert_eq!(
            serde_json::to_value(reduced).unwrap()["motionPreference"],
            "reduce"
        );
    }

    #[test]
    fn missing_review_autoplay_audio_defaults_false_and_true_roundtrips() {
        let defaults = AppSettings::default();
        assert!(!defaults.review_autoplay_audio);
        let mut wire = serde_json::to_value(defaults).unwrap();
        wire.as_object_mut().unwrap().remove("reviewAutoplayAudio");
        let legacy: AppSettings = serde_json::from_value(wire.clone()).unwrap();
        assert!(!legacy.review_autoplay_audio);
        wire["reviewAutoplayAudio"] = serde_json::json!(true);
        let enabled: AppSettings = serde_json::from_value(wire).unwrap();
        assert!(enabled.review_autoplay_audio);
        assert_eq!(
            serde_json::to_value(enabled).unwrap()["reviewAutoplayAudio"],
            true
        );
    }
}
