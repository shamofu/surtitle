use crate::application::*;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use surtitle_ai::*;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub(crate) media: Vec<surtitle_core::Media>,
    pub(crate) candidates: Vec<surtitle_core::EditorDraftView>,
    pub(crate) recently_watched: Vec<String>,
    pub(crate) cards: Vec<surtitle_core::StudyCard>,
    pub(crate) learning_generation: String,
    pub(crate) available_card_audio: std::collections::BTreeSet<String>,
    pub(crate) tools: Vec<crate::application::tool_runtime::ToolStatus>,
    pub(crate) settings: surtitle_core::AppSettings,
    pub(crate) jobs: Vec<JobSummary>,
    pub(crate) prepared_requests: Vec<PreparedRequest>,
    pub(crate) usage: ProviderUsageSummary,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PreparedRequest {
    pub media_id: String,
    pub id: String,
    pub title: String,
    pub model: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum JobResultState {
    None,
    Ready,
    Received,
    Applied,
    AppliedWithWarnings,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSummary {
    pub(crate) id: String,
    pub(crate) media_id: Option<String>,
    pub(crate) kind: String,
    pub(crate) status: String,
    pub(crate) progress: f64,
    pub(crate) usage: UsageTotals,
    pub(crate) request_counts: RequestCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) execution_outcome: Option<String>,
    pub(crate) message: Option<String>,
    pub(crate) created_at: String,
    pub(crate) pending_results: usize,
    pub(crate) transcript_review: bool,
    pub(crate) has_transcript_result: bool,
    pub(crate) needs_attention: bool,
    pub(crate) result_state: JobResultState,
    pub(crate) issue: Option<surtitle_ai::JobIssue>,
    pub(crate) automatic_transcript: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) transcription_ranges: Vec<TranscriptionRangeSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) retry: Option<RetryStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pacing: Option<PacingStatus>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TranscriptionRangeSummary {
    pub(crate) start_ms: u64,
    pub(crate) end_ms: u64,
    pub(crate) state: String,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsageSummary {
    pub(crate) totals: UsageTotals,
    pub(crate) unknown_attempts: Vec<UnknownAttemptSummary>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnknownAttemptSummary {
    pub(crate) id: String,
    pub(crate) job_id: String,
    pub(crate) ordinal: u32,
    pub(crate) created_at: String,
    #[serde(default)]
    pub(crate) job_title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) media_id: Option<String>,
    #[serde(default)]
    pub(crate) kind: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteRequest {
    #[serde(default)]
    pub(crate) example_card_id: Option<String>,
    #[serde(default)]
    pub(crate) ai_configuration_generation: Option<u64>,
    #[serde(default)]
    pub(crate) source_cue_ids: Vec<String>,
    pub(crate) media_id: String,
    pub(crate) kind: String,
    pub(crate) start_ms: u64,
    pub(crate) end_ms: u64,
    #[serde(default)]
    pub(crate) focus_term: Option<String>,
    #[serde(default)]
    pub(crate) model: Option<surtitle_core::AiModelPreference>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiQuote {
    pub(crate) example_card_id: Option<String>,
    pub(crate) approved_scope: Option<ApprovedQuoteScope>,
    pub(crate) translation_target: Option<String>,
    pub(crate) ai_configuration_generation: u64,
    pub(crate) id: String,
    pub(crate) media_id: String,
    pub(crate) kind: String,
    pub(crate) start_ms: u64,
    pub(crate) end_ms: u64,
    pub(crate) model: String,
    pub(crate) max_output_tokens: u32,
    pub(crate) expires_at: String,
    pub(crate) warnings: Vec<String>,
    pub(crate) can_approve: bool,
    pub(crate) blocked_reason: Option<String>,
    pub(crate) is_retry: bool,
    pub(crate) focus_term: Option<String>,
    pub(crate) digest: String,
    pub(crate) request_count: usize,
    pub(crate) send_duration_ms: u64,
    pub(crate) total_output_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) retry_policy: Option<RetryPolicy>,
    pub(crate) maximum_request_count: usize,
    pub(crate) maximum_send_duration_ms: u64,
    pub(crate) maximum_total_output_tokens: u64,
    pub(crate) location: String,
    pub(crate) apply_policy: TranscriptApplyPolicy,
    pub(crate) subtitles: QuoteSubtitles,
    #[serde(default)]
    pub(crate) skipped_unusable_cues: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApprovedQuoteScope {
    pub(crate) approval_recorded: bool,
    pub(crate) plan_subtitles: QuoteSubtitles,
    pub(crate) plan_request_count: usize,
    pub(crate) subtitles: QuoteSubtitles,
    pub(crate) request_count: usize,
    pub(crate) send_duration_ms: u64,
    pub(crate) total_output_tokens: u64,
    pub(crate) max_retries: u32,
}

#[derive(Default, Serialize)]
pub(crate) struct QuoteSubtitles {
    pub(crate) targets: Option<SubtitleSpan>,
    pub(crate) surrounding: Option<SubtitleSpan>,
    #[serde(skip)]
    pub(crate) blocks: Arc<[Arc<SubtitleBlock>]>,
}

impl std::fmt::Debug for QuoteSubtitles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuoteSubtitles")
            .field("targets", &self.targets)
            .field("surrounding", &self.surrounding)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SubtitleSpan {
    pub(crate) count: usize,
    pub(crate) start_ms: u64,
    pub(crate) end_ms: u64,
}

pub(crate) struct SubtitleBlock {
    pub(crate) ordinal: u32,
    pub(crate) targets: Vec<SourceCue>,
    pub(crate) surrounding: Vec<SourceCue>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedAiResult {
    pub(crate) job_id: String,
    pub(crate) ordinal: u32,
    pub(crate) applied: bool,
    pub(crate) can_apply: bool,
    pub(crate) blocked_reason: Option<String>,
    pub(crate) translations: Vec<SavedTranslation>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedTranslation {
    pub(crate) source: String,
    pub(crate) translation: String,
    pub(crate) start_ms: u64,
    pub(crate) end_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VocabularyCandidate {
    #[serde(skip)]
    pub(crate) scene: Option<Arc<scenes::NoteSource>>,
    pub(crate) id: String,
    pub(crate) media_id: String,
    pub(crate) segment_id: String,
    pub(crate) term: String,
    pub(crate) meaning: String,
    pub(crate) example: String,
    pub(crate) explanation: String,
    pub(crate) translation: Option<String>,
    pub(crate) source_cue_ids: Vec<String>,
    pub(crate) start_ms: u64,
    pub(crate) end_ms: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparationSummary {
    pub(crate) ai_configuration_generation: u64,
    pub(crate) compatible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) chunk_profile: Option<surtitle_ai::AudioChunkProfile>,
    pub(crate) id: String,
    pub(crate) media_id: String,
    pub(crate) start_ms: u64,
    pub(crate) end_ms: u64,
    pub(crate) core_duration_ms: u64,
    pub(crate) send_duration_ms: u64,
    pub(crate) chunk_count: usize,
    pub(crate) whole_media: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) audio_stream_index: Option<u32>,
}

pub(crate) mod bindings;
pub(crate) mod runtime;
pub(crate) mod scenes;
pub(crate) mod scheduler;
pub(crate) mod snapshot;
use bindings::*;
pub(crate) mod quotes;
use quotes::*;
pub(crate) mod jobs;
pub(crate) mod results;
use results::*;
#[cfg(any(test, feature = "e2e-test"))]
pub(crate) mod fixtures;
pub(crate) mod preparation;

#[cfg(test)]
mod tests;
