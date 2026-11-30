use super::*;

#[derive(Clone)]
pub(super) struct ApprovedExecution {
    plan: PreparedJob,
    approval_id: String,
}

#[derive(Default)]
struct ApprovalReview {
    retry_policy_version: Option<u32>,
    ai_configuration_generation: Option<u64>,
}

pub async fn approve_quote(
    state: AppState,
    quote_id: String,
    digest: String,
    acknowledge_unqualified: bool,
    retry_policy_version: Option<u32>,
    ai_configuration_generation: Option<u64>,
) -> std::result::Result<(), String> {
    approve_and_start(
        state.clone(),
        quote_id,
        &digest,
        false,
        acknowledge_unqualified,
        ApprovalReview {
            retry_policy_version,
            ai_configuration_generation,
        },
    )
    .map_err(err)
}

fn approve_and_start(
    state: AppState,
    quote_id: String,
    digest: &str,
    retry: bool,
    acknowledge_unqualified: bool,
    review: ApprovalReview,
) -> Result<()> {
    let plan = approve_for_execution_with_retry(
        &state,
        &quote_id,
        digest,
        retry,
        acknowledge_unqualified,
        review,
    )?;
    state.runtime.clone().spawn(async move {
        let _ = run_approved(state, quote_id, plan).await;
    });
    Ok(())
}

#[cfg(test)]
fn approve_for_execution(
    state: &AppState,
    quote_id: &str,
    digest: &str,
    retry: bool,
    acknowledge_unqualified: bool,
) -> Result<ApprovedExecution> {
    approve_for_execution_with_retry(
        state,
        quote_id,
        digest,
        retry,
        acknowledge_unqualified,
        ApprovalReview::default(),
    )
}

fn approve_for_execution_with_retry(
    state: &AppState,
    quote_id: &str,
    digest: &str,
    retry: bool,
    acknowledge_unqualified: bool,
    review: ApprovalReview,
) -> Result<ApprovedExecution> {
    let ApprovalReview {
        retry_policy_version,
        ai_configuration_generation,
    } = review;
    // Serialize approval against local transcript correction/adoption. A paused
    // job cannot become dispatchable between the editor's check and its write.
    let review_guard = lock(&state.ai_session.transcript_review)?;
    let settings_guard = state.preferences.settings_transition()?;
    let quote = state.ai.quote(quote_id)?;
    let plan = state.ai.prepared_job(quote_id)?;
    if quote.state == "prepared" {
        let preferences = state.preferences.read()?;
        ensure!(
            ai_configuration_generation.unwrap_or(0)
                == preferences.settings.ai_configuration_generation,
            "AI settings changed. Prepare and review the request again."
        );
    }
    ensure!(
        quote.digest == digest,
        "The reviewed preparation changed. Review the current quote."
    );
    ensure!(
        lock(&state.db)?
            .transcript_adopted(quote_id, digest)?
            .is_none(),
        "Subtitles from this job have already been adopted"
    );
    verify_current_binding(state, &plan)?;
    ensure!(
        quote_for_ui_with_policy(state, quote.clone(), retry, retry_policy_version.is_some())?
            .can_approve,
        "Review the current request before approval"
    );
    if plan.apply_policy == TranscriptApplyPolicy::Auto {
        crate::application::transcript::automatic::verify_publication_binding(
            state, quote_id, digest,
        )?;
    }
    let approval_id = if retry {
        state.ai.reapprove_scope_with_retry(
            quote_id,
            digest,
            acknowledge_unqualified,
            retry_policy_version,
        )?
    } else {
        ensure!(
            quote.state == "prepared",
            "Use explicit retry approval for this job"
        );
        state.ai.approve_scope_with_retry(
            quote_id,
            digest,
            acknowledge_unqualified,
            retry_policy_version,
        )?
    };
    if plan.apply_policy == TranscriptApplyPolicy::Auto {
        let mut db = lock(&state.db)?;
        if db.transcript_publication_exists(quote_id, digest)? {
            db.activate_transcript_publication(quote_id, digest)?;
        }
    }
    drop(review_guard);
    drop(settings_guard);
    state.ai.clear_job_issue_scoped(quote_id, &approval_id)?;
    let _ = super::runtime::begin(state, quote_id, &approval_id);
    Ok(ApprovedExecution { plan, approval_id })
}

// This seam stays inside the application. Production creates the shared provider service;
// integration tests use the same AI worker with offline authorization/transport.
trait JobExecutor: Send + Sync {
    fn execute_next_with_guard(
        &self,
        job_id: &str,
        approval_id: &str,
        before_send: impl FnMut() -> surtitle_ai::Result<()> + Send,
    ) -> impl std::future::Future<Output = surtitle_ai::Result<Option<ExecutionResult>>> + Send;
}

impl JobExecutor for ProviderService {
    async fn execute_next_with_guard(
        &self,
        job_id: &str,
        approval_id: &str,
        before_send: impl FnMut() -> surtitle_ai::Result<()> + Send,
    ) -> surtitle_ai::Result<Option<ExecutionResult>> {
        ProviderService::execute_next_scoped_with_guard(self, job_id, approval_id, before_send)
            .await
    }
}

#[cfg(feature = "e2e-test")]
impl JobExecutor for surtitle_ai::MockProvider {
    async fn execute_next_with_guard(
        &self,
        job_id: &str,
        approval_id: &str,
        before_send: impl FnMut() -> surtitle_ai::Result<()> + Send,
    ) -> surtitle_ai::Result<Option<ExecutionResult>> {
        self.execute_next_scoped_with_guard(job_id, approval_id, before_send)
            .await
    }
}

pub(super) async fn run_approved(
    state: AppState,
    quote_id: String,
    approved: ApprovedExecution,
) -> Result<()> {
    #[cfg(feature = "e2e-test")]
    if let Some(scenario) = state.mock_scenario() {
        return run_approved_with(state, quote_id, approved, |state| {
            Ok(surtitle_ai::MockProvider::new(
                state.ai.clone(),
                scenario,
                super::runtime::observer(state.clone()),
            ))
        })
        .await;
    }
    run_approved_with(state, quote_id, approved, |state| {
        Ok(ProviderService::new(
            state.ai.clone(),
            CredentialVault::new(state.root.join("credentials"))?,
        )?
        .with_observer(super::runtime::observer(state.clone())))
    })
    .await
}

async fn run_approved_with<E: JobExecutor>(
    state: AppState,
    quote_id: String,
    approved: ApprovedExecution,
    make_executor: impl FnOnce(&AppState) -> Result<E>,
) -> Result<()> {
    let ApprovedExecution { plan, approval_id } = approved;
    let Some(_worker) = state.ai_session.dispatch.worker(&approval_id) else {
        return Ok(());
    };
    let interactive = plan.requests.len() == 1
        && !matches!(
            plan.requests.first(),
            Some(RequestTask::AudioTranscription { .. } | RequestTask::TranscribePreview { .. })
        );
    let has_audio = plan.requests.iter().any(|task| {
        matches!(
            task,
            RequestTask::AudioTranscription { .. } | RequestTask::TranscribePreview { .. }
        )
    });
    let mut phase = "source";
    let mut superseded_or_busy = false;
    let execution = async {
        if !state.ai.approval_is_current(&quote_id, &approval_id)? {
            return Ok(());
        }
        if has_audio {
            let verify_state = state.clone();
            let verify_plan = plan.clone();
            state
                .runtime
                .clone()
                .spawn_blocking(move || {
                    crate::application::transcript::storage::verify_audio_source_content(
                        &verify_state,
                        &verify_plan,
                    )
                })
                .await??;
        }
        phase = "execute";
        let service = make_executor(&state)?;
        loop {
            phase = "source";
            if !state.ai.approval_is_current(&quote_id, &approval_id)? {
                return Ok(());
            }
            let current = state.ai.quote(&quote_id)?;
            let state_before = current.state;
            if ["paused", "cancelled", "completed"].contains(&state_before.as_str()) {
                break;
            }
            if state_before == "needs_review"
                && plan.text_failure_policy == TextFailurePolicy::SkipRejected
                && current.request_counts.rejected > 0
                && current.request_counts.pending == 0
                && current.request_counts.in_flight == 0
            {
                break;
            }
            if let Err(error) = verify_current_binding(&state, &plan) {
                state.ai.require_review_scoped(
                    &quote_id,
                    &approval_id,
                    "source_changed_before_dispatch",
                )?;
                return Err(error);
            }
            phase = "execute";
            let mut ready = state.ai.pacing_status(&quote_id)?.is_none();
            let ticket = state
                .ai_session
                .dispatch
                .enqueue(&quote_id, interactive, ready);
            state.changes.publish(
                crate::application::changes::ChangeDomain::Jobs,
                Some(quote_id.clone()),
            );
            let mut waiting_phase = None;
            let permit = loop {
                if !state.ai.approval_is_current(&quote_id, &approval_id)?
                    || state.ai.quote(&quote_id)?.state != "approved"
                {
                    return Ok(());
                }
                if let Some(permit) = ticket.try_acquire(ready) {
                    break permit;
                }
                let waiting = if ready { "queued" } else { "waiting" };
                if waiting_phase != Some(waiting) {
                    let _ = super::runtime::record_phase(&state, &quote_id, &approval_id, waiting);
                    waiting_phase = Some(waiting);
                }
                ticket.changed().await;
                ready = state.ai.pacing_status(&quote_id)?.is_none();
            };
            drop(ticket);
            if waiting_phase.is_some() && has_audio {
                // The source may have been replaced at the same path while this
                // request waited behind another job. Prepared attachments stay
                // immutable, but their original media must still match too.
                phase = "source";
                let verify_state = state.clone();
                let verify_plan = plan.clone();
                state
                    .runtime
                    .clone()
                    .spawn_blocking(move || {
                        crate::application::transcript::storage::verify_audio_source_content(
                            &verify_state,
                            &verify_plan,
                        )
                    })
                    .await??;
            }
            // Hashing is asynchronous. A pause, cancel, or new approval must not
            // acquire a reservation after it; unwinding also releases the lane.
            if !state.ai.approval_is_current(&quote_id, &approval_id)?
                || state.ai.quote(&quote_id)?.state != "approved"
            {
                return Ok(());
            }
            phase = "execute";
            let result = service
                .execute_next_with_guard(&quote_id, &approval_id, || {
                    verify_current_binding(&state, &plan)
                        .map_err(|e| AiError::Invalid(e.to_string()))
                })
                .await;
            // Settlement has finished. Local application and pacing must not
            // hold the dispatch lane needed by an interactive phrase request.
            drop(permit);
            state.changes.publish(
                crate::application::changes::ChangeDomain::Jobs,
                Some(quote_id.clone()),
            );
            state
                .changes
                .publish(crate::application::changes::ChangeDomain::Usage, None);
            let result = match result {
                Ok(Some(result)) => result,
                Ok(None) => break,
                Err(AiError::Superseded | AiError::WorkerBusy) => {
                    superseded_or_busy = true;
                    return Ok(());
                }
                Err(AiError::OutputRejected(reason)) => {
                    state.ai.record_job_issue_scoped(
                        &quote_id,
                        &approval_id,
                        reason.code(),
                        "execute",
                        None,
                        "resume",
                    )?;
                    // Settlement decides whether this exact rejection is safe
                    // to skip. A generic Invalid or unknown outcome never does.
                    let current = state.ai.quote(&quote_id)?;
                    if plan.text_failure_policy == TextFailurePolicy::SkipRejected {
                        if current.state == "approved" {
                            continue;
                        }
                        if current.state == "needs_review"
                            && current.request_counts.pending == 0
                            && current.request_counts.in_flight == 0
                        {
                            break;
                        }
                    }
                    return Err(AiError::OutputRejected(reason).into());
                }
                Err(AiError::RetryWaiting(_) | AiError::PacingWaiting(_)) => {
                    // Re-enter the queue without a permit. Its readiness check observes
                    // both a new server deadline and a user lowering the pacing preference.
                    continue;
                }
                Err(AiError::InFlight) => {
                    if !wait_for_dispatch(&state, &quote_id, &approval_id, state.ai.now_ms() + 250)
                        .await?
                    {
                        return Ok(());
                    }
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            if !state.ai.approval_is_current(&quote_id, &approval_id)? {
                return Ok(());
            }
            phase = "apply";
            let apply =
                apply_received_output(&state, &quote_id, result.ordinal, &plan, result.output);
            if let Err(error) = apply {
                state.ai.require_review_scoped(
                    &quote_id,
                    &approval_id,
                    "result_application_requires_review",
                )?;
                return Err(error);
            }
            state.changes.publish(
                crate::application::changes::ChangeDomain::Review,
                Some(quote_id.clone()),
            );
            state.changes.publish(
                crate::application::changes::ChangeDomain::Subtitles,
                Some(plan.binding.media_id.clone()),
            );
            state.changes.publish(
                crate::application::changes::ChangeDomain::Media,
                Some(plan.binding.media_id.clone()),
            );
        }
        phase = "apply";
        if state.ai.approval_is_current(&quote_id, &approval_id)? {
            crate::application::transcript::automatic::apply_completed(&state, &quote_id)?;
            state.changes.publish(
                crate::application::changes::ChangeDomain::Review,
                Some(quote_id.clone()),
            );
            state.changes.publish(
                crate::application::changes::ChangeDomain::Subtitles,
                Some(plan.binding.media_id.clone()),
            );
            state.changes.publish(
                crate::application::changes::ChangeDomain::Media,
                Some(plan.binding.media_id.clone()),
            );
        }
        Ok(())
    }
    .await;
    if superseded_or_busy {
        return Ok(());
    }
    // A second native invocation can approve before the first one reserves its
    // request. Losing that race must not leave an idle job labelled running.
    if !state.ai.approval_is_current(&quote_id, &approval_id)? {
        return Ok(());
    }
    if execution.is_err() && state.ai.quote(&quote_id)?.state == "approved" {
        state.ai.require_review_scoped(
            &quote_id,
            &approval_id,
            "execution_stopped_before_completion",
        )?;
    }
    if let Err(error) = &execution {
        let (code, http, action) = failure_issue(phase, error);
        state
            .ai
            .record_job_issue_scoped(&quote_id, &approval_id, code, phase, http, action)?;
    }
    let quote = state.ai.quote(&quote_id)?;
    let counts = &quote.request_counts;
    let outcome = if execution.is_err()
        || counts.pending > 0
        || counts.in_flight > 0
        || ["paused", "cancelled"].contains(&quote.state.as_str())
    {
        "stopped"
    } else if counts.rejected > 0 {
        if counts.succeeded > 0 {
            "partial"
        } else {
            "failed"
        }
    } else {
        "completed"
    };
    let _ = super::runtime::finish(&state, &quote_id, &approval_id, outcome);
    state.changes.publish(
        crate::application::changes::ChangeDomain::Jobs,
        Some(quote_id.clone()),
    );
    state
        .changes
        .publish(crate::application::changes::ChangeDomain::Usage, None);
    execution
}

async fn wait_for_dispatch(
    state: &AppState,
    job_id: &str,
    approval_id: &str,
    at: i64,
) -> Result<bool> {
    loop {
        if !state.ai.approval_is_current(job_id, approval_id)?
            || state.ai.quote(job_id)?.state != "approved"
        {
            return Ok(false);
        }
        let remaining = at.saturating_sub(state.ai.now_ms());
        if remaining <= 0 {
            return Ok(true);
        }
        tokio::time::sleep(std::time::Duration::from_millis(
            (remaining as u64).min(250),
        ))
        .await;
    }
}

pub(crate) fn record_failure(
    state: &AppState,
    job_id: &str,
    phase: &str,
    error: &anyhow::Error,
) -> Result<()> {
    let (code, http, action) = failure_issue(phase, error);
    state
        .ai
        .record_job_issue(job_id, code, phase, http, action)?;
    Ok(())
}

fn failure_issue(phase: &str, error: &anyhow::Error) -> (&'static str, Option<u16>, &'static str) {
    match error.downcast_ref::<AiError>() {
        Some(AiError::Credentials) => ("credentials", None, "settings"),
        Some(AiError::CreditExhausted) => ("credit_exhausted", Some(429), "review_unknown"),
        Some(AiError::Provider(429)) => ("provider", Some(429), "resume"),
        Some(AiError::Provider(status)) => ("provider", Some(*status), "settings"),
        Some(AiError::UnknownOutcome) => ("unknown_outcome", None, "review_unknown"),
        Some(AiError::InFlight | AiError::WorkerBusy) => ("waiting", None, "resume"),
        Some(AiError::PreparationChanged) => ("source_changed", None, "prepare_again"),
        Some(AiError::OutputRejected(reason)) => (reason.code(), None, "resume"),
        _ if phase == "apply" => ("local_apply", None, "retry_local"),
        _ if phase == "source" => ("source_changed", None, "prepare_again"),
        Some(AiError::Invalid(_)) => ("invalid_output", None, "review_result"),
        _ => ("execution", None, "resume"),
    }
}

pub async fn reapprove_quote(
    state: AppState,
    quote_id: String,
    digest: String,
    acknowledge_unqualified: bool,
    retry_policy_version: Option<u32>,
    ai_configuration_generation: Option<u64>,
) -> std::result::Result<(), String> {
    approve_and_start(
        state.clone(),
        quote_id,
        &digest,
        true,
        acknowledge_unqualified,
        ApprovalReview {
            retry_policy_version,
            ai_configuration_generation,
        },
    )
    .map_err(err)
}

pub fn pause_ai_job(state: AppState, job_id: String) -> std::result::Result<(), String> {
    state.ai.pause(&job_id).map_err(|e| e.to_string())
}

/// Reapply already received output. This path never creates or dispatches a request.
pub fn retry_ai_application(state: AppState, job_id: String) -> std::result::Result<(), String> {
    (|| {
        let result = (|| {
            let plan = state.ai.prepared_job(&job_id)?;
            crate::application::transcript::automatic::apply_progress(&state, &job_id)?;
            for (ordinal, task) in plan.requests.iter().enumerate() {
                if matches!(task, RequestTask::Translation { .. })
                    && let Some(output) = state.ai.response(&job_id, ordinal as u32)?
                {
                    apply_received_output(&state, &job_id, ordinal as u32, &plan, output)?;
                }
            }
            crate::application::transcript::automatic::apply_completed(&state, &job_id)?;
            state.ai.finish_local_application(&job_id)?;
            Ok::<_, anyhow::Error>(())
        })();
        match result {
            Ok(()) => state.ai.clear_job_issue(&job_id)?,
            Err(error) => {
                record_failure(&state, &job_id, "apply", &error)?;
                return Err(error);
            }
        }
        Ok(())
    })()
    .map_err(err)
}

pub fn cancel_ai_job(state: AppState, job_id: String) -> std::result::Result<(), String> {
    state.ai.cancel(&job_id).map_err(|e| e.to_string())
}

pub fn delete_ai_job(state: AppState, job_id: String) -> std::result::Result<(), String> {
    crate::application::transcript::deletion::delete_job(&state, &job_id).map_err(err)
}

pub fn resolve_unknown_attempt(
    state: AppState,
    attempt_id: String,
) -> std::result::Result<(), String> {
    (|| {
        let mut pending = None;
        for provider in [AiProvider::Vertex, AiProvider::Openai] {
            if let Some(attempt) = state
                .ai
                .summary_for(provider)?
                .unknown_attempts
                .into_iter()
                .find(|attempt| attempt.id == attempt_id)
            {
                pending = Some((provider, attempt.job_id));
                break;
            }
        }
        let (provider, job_id) = pending.context("Unknown request is no longer pending")?;
        state.ai.acknowledge_unknown(&attempt_id)?;
        if !state
            .ai
            .summary_for(provider)?
            .unknown_attempts
            .iter()
            .any(|attempt| attempt.job_id == job_id && attempt.state == "unknown")
        {
            state
                .ai
                .record_job_issue(&job_id, "interrupted", "recovery", None, "resume")?;
        }
        Ok(())
    })()
    .map_err(err)
}

pub fn resolve_all_unknown_attempts(
    state: AppState,
    provider: AiProvider,
) -> std::result::Result<usize, String> {
    (|| {
        let attempts: Vec<String> = state
            .ai
            .summary_for(provider)?
            .unknown_attempts
            .into_iter()
            .filter(|attempt| attempt.state == "unknown")
            .map(|attempt| attempt.id)
            .collect();
        let count = attempts.len();
        for attempt_id in attempts {
            resolve_unknown_attempt(state.clone(), attempt_id).map_err(anyhow::Error::msg)?;
        }
        Ok(count)
    })()
    .map_err(err)
}

#[cfg(test)]
mod tests;
#[cfg(all(test, feature = "e2e-test"))]
mod transcription_tests;
#[cfg(test)]
mod vocabulary_tests;
