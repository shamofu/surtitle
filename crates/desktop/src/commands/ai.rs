//! Typed desktop facades; application services own all business logic.
use crate::application::AppState;
use crate::application::ai::AiQuote;
use crate::application::ai::AppSnapshot;
use crate::application::ai::PreparationSummary;
use crate::application::ai::QuoteRequest;
use crate::application::ai::SavedAiResult;
use crate::application::ai::VocabularyCandidate;

pub fn get_ai_runtime(
    state: &AppState,
    job_id: String,
) -> std::result::Result<Option<crate::application::ai::runtime::RuntimeSnapshot>, String> {
    crate::application::ai::runtime::get_ai_runtime(state.clone(), job_id)
}

pub fn get_app_snapshot(state: &AppState) -> std::result::Result<AppSnapshot, String> {
    crate::application::ai::snapshot::get_app_snapshot(state.clone())
}

pub async fn import_credential(state: &AppState) -> std::result::Result<bool, String> {
    let committed_changes = state.changes.clone();
    let changed_settings = None;
    let changed_jobs = None;
    let result = crate::application::models::import_credential(state.clone()).await;
    if matches!(&result, Ok(true)) {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Settings,
            changed_settings,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Jobs,
            changed_jobs,
        );
    }
    result
}

pub async fn create_quote(
    state: &AppState,
    request: QuoteRequest,
) -> std::result::Result<AiQuote, String> {
    crate::application::ai::quotes::create_quote(state.clone(), request).await
}

pub async fn approve_quote(
    state: &AppState,
    quote_id: String,
    digest: String,
    acknowledge_unqualified: bool,
    retry_policy_version: Option<u32>,
    ai_configuration_generation: Option<u64>,
) -> std::result::Result<(), String> {
    let committed_changes = state.changes.clone();
    let changed_jobs = None;
    let changed_usage = None;
    let result = crate::application::ai::jobs::approve_quote(
        state.clone(),
        quote_id,
        digest,
        acknowledge_unqualified,
        retry_policy_version,
        ai_configuration_generation,
    )
    .await;
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Jobs,
            changed_jobs,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Usage,
            changed_usage,
        );
    }
    result
}

pub fn list_saved_ai_results(
    state: &AppState,
    job_id: String,
) -> std::result::Result<Vec<SavedAiResult>, String> {
    crate::application::ai::results::list_saved_ai_results(state.clone(), job_id)
}

pub fn apply_saved_ai_result(
    state: &AppState,
    job_id: String,
    ordinal: u32,
) -> std::result::Result<(), String> {
    let committed_changes = state.changes.clone();
    let changed_jobs = Some(job_id.clone());
    let changed_usage = None;
    let changed_subtitles = None;
    let changed_media = None;
    let changed_review = Some(job_id.clone());
    let changed_drafts = None;
    let result =
        crate::application::ai::results::apply_saved_ai_result(state.clone(), job_id, ordinal);
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Jobs,
            changed_jobs,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Usage,
            changed_usage,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Subtitles,
            changed_subtitles,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Media,
            changed_media,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Review,
            changed_review,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Drafts,
            changed_drafts,
        );
    }
    result
}

pub fn create_retry_quote(
    state: &AppState,
    job_id: String,
) -> std::result::Result<AiQuote, String> {
    crate::application::ai::quotes::create_retry_quote(state.clone(), job_id)
}

pub async fn reapprove_quote(
    state: &AppState,
    quote_id: String,
    digest: String,
    acknowledge_unqualified: bool,
    retry_policy_version: Option<u32>,
    ai_configuration_generation: Option<u64>,
) -> std::result::Result<(), String> {
    let committed_changes = state.changes.clone();
    let changed_jobs = None;
    let changed_usage = None;
    let result = crate::application::ai::jobs::reapprove_quote(
        state.clone(),
        quote_id,
        digest,
        acknowledge_unqualified,
        retry_policy_version,
        ai_configuration_generation,
    )
    .await;
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Jobs,
            changed_jobs,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Usage,
            changed_usage,
        );
    }
    result
}

pub fn review_ai_job(state: &AppState, job_id: String) -> std::result::Result<AiQuote, String> {
    crate::application::ai::quotes::review_ai_job(state.clone(), job_id)
}

pub fn retry_ai_application(state: &AppState, job_id: String) -> std::result::Result<(), String> {
    let committed_changes = state.changes.clone();
    let changed_jobs = Some(job_id.clone());
    let changed_usage = None;
    let changed_subtitles = None;
    let changed_media = None;
    let changed_review = Some(job_id.clone());
    let changed_drafts = None;
    let result = crate::application::ai::jobs::retry_ai_application(state.clone(), job_id);
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Jobs,
            changed_jobs,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Usage,
            changed_usage,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Subtitles,
            changed_subtitles,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Media,
            changed_media,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Review,
            changed_review,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Drafts,
            changed_drafts,
        );
    }
    result
}

pub fn list_transcript_issues(
    state: &AppState,
    media_id: String,
) -> std::result::Result<Vec<surtitle_core::TranscriptIssueRecord>, String> {
    crate::application::transcript::automatic::list_transcript_issues(state.clone(), media_id)
}

pub fn pause_ai_job(state: &AppState, job_id: String) -> std::result::Result<(), String> {
    let committed_changes = state.changes.clone();
    let changed_jobs = Some(job_id.clone());
    let changed_usage = None;
    let result = crate::application::ai::jobs::pause_ai_job(state.clone(), job_id);
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Jobs,
            changed_jobs,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Usage,
            changed_usage,
        );
    }
    result
}

pub fn cancel_ai_job(state: &AppState, job_id: String) -> std::result::Result<(), String> {
    let committed_changes = state.changes.clone();
    let changed_jobs = Some(job_id.clone());
    let changed_usage = None;
    let result = crate::application::ai::jobs::cancel_ai_job(state.clone(), job_id);
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Jobs,
            changed_jobs,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Usage,
            changed_usage,
        );
    }
    result
}

pub fn delete_ai_job(state: &AppState, job_id: String) -> std::result::Result<(), String> {
    retire_result(state, job_id, false)
}

pub fn discard_ai_quote(state: &AppState, job_id: String) -> std::result::Result<(), String> {
    retire_result(state, job_id, true)
}

fn retire_result(
    state: &AppState,
    job_id: String,
    unapproved_only: bool,
) -> std::result::Result<(), String> {
    let committed_changes = state.changes.clone();
    let changed_jobs = Some(job_id.clone());
    let changed_review = Some(job_id.clone());
    let result = if unapproved_only {
        crate::application::transcript::deletion::discard_quote(state, &job_id)
            .map_err(crate::application::err)
    } else {
        crate::application::ai::jobs::delete_ai_job(state.clone(), job_id)
    };
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Jobs,
            changed_jobs,
        );
        committed_changes.publish(crate::application::changes::ChangeDomain::Usage, None);
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Review,
            changed_review,
        );
        committed_changes.publish(crate::application::changes::ChangeDomain::Drafts, None);
    }
    result
}

pub fn resolve_unknown_attempt(
    state: &AppState,
    attempt_id: String,
) -> std::result::Result<(), String> {
    let committed_changes = state.changes.clone();
    let changed_jobs = None;
    let changed_usage = None;
    let result = crate::application::ai::jobs::resolve_unknown_attempt(state.clone(), attempt_id);
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Jobs,
            changed_jobs,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Usage,
            changed_usage,
        );
    }
    result
}

pub fn resolve_all_unknown_attempts(
    state: &AppState,
    provider: surtitle_core::AiProvider,
) -> std::result::Result<usize, String> {
    let committed_changes = state.changes.clone();
    let result =
        crate::application::ai::jobs::resolve_all_unknown_attempts(state.clone(), provider);
    if result.is_ok() {
        committed_changes.publish(crate::application::changes::ChangeDomain::Jobs, None);
        committed_changes.publish(crate::application::changes::ChangeDomain::Usage, None);
    }
    result
}

pub fn list_job_vocabulary_candidates(
    state: &AppState,
    media_id: String,
    job_id: &str,
) -> std::result::Result<Vec<VocabularyCandidate>, String> {
    crate::application::ai::results::vocabulary_candidates(state.clone(), media_id, Some(job_id))
}

pub fn list_vocabulary_candidates(
    state: &AppState,
    media_id: String,
) -> std::result::Result<Vec<VocabularyCandidate>, String> {
    crate::application::ai::results::list_vocabulary_candidates(state.clone(), media_id)
}

#[allow(clippy::too_many_arguments)] // Keep the existing flat IPC argument contract.
pub async fn prepare_transcription(
    app: crate::runtime::DesktopHost,
    state: &AppState,
    media_id: String,
    start_ms: u64,
    end_ms: u64,
    whole_media: Option<bool>,
    operation_id: Option<String>,
    model: Option<surtitle_core::AiModelPreference>,
) -> std::result::Result<PreparationSummary, String> {
    if operation_id.is_some() || model.is_some() {
        return crate::application::ai::preparation::prepare_transcription_with_operation(
            app,
            state.clone(),
            media_id,
            start_ms..end_ms,
            whole_media.unwrap_or(false),
            operation_id,
            model,
        )
        .await;
    }
    crate::application::ai::preparation::prepare_transcription(
        app,
        state.clone(),
        media_id,
        start_ms,
        end_ms,
        whole_media.unwrap_or(false),
    )
    .await
}

pub fn cancel_preparation(
    state: &AppState,
    operation_id: Option<String>,
) -> std::result::Result<(), String> {
    if operation_id.is_some() {
        return crate::application::ai::preparation::cancel_preparation_with_operation(
            state.clone(),
            operation_id,
        );
    }
    crate::application::ai::preparation::cancel_preparation(state.clone())
}
