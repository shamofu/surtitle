//! Atomic reservations and final authorization before paid dispatch.
use super::accounting::{has_blocking_attempt, has_unknown_attempt, read_job, validate_scope};
use super::{audit, AiStore, ReservedRequest};
#[cfg(feature = "development-validation")]
use crate::RequestTask;
use crate::{AiError, PreparedJob, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

impl AiStore {
    /// Native worker entrypoint; claims exactly one immutable request transactionally.
    pub fn reserve_next(&self, job_id: &str) -> Result<Option<ReservedRequest>> {
        self.reserve_next_at(job_id, self.now_ms())
    }

    pub(super) fn reserve_next_at(&self, job_id: &str, at: i64) -> Result<Option<ReservedRequest>> {
        self.reserve_next_inner(job_id, at, None)
    }

    pub fn reserve_next_scoped(
        &self,
        job_id: &str,
        approval_id: &str,
    ) -> Result<Option<ReservedRequest>> {
        self.reserve_next_inner(job_id, self.now_ms(), Some(approval_id))
    }

    fn reserve_next_inner(
        &self,
        job_id: &str,
        at: i64,
        expected_approval: Option<&str>,
    ) -> Result<Option<ReservedRequest>> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.require_validation_scope(&tx)?;
        let (plan, digest, state, _) = read_job(&tx, job_id)?;
        let approval_id = super::retries::current_approval(&tx, job_id)?;
        if let Some(expected) = expected_approval {
            super::retries::check_generation(&tx, job_id, Some(expected))?;
        }
        if state != "approved" || plan.digest()? != digest {
            return Err(AiError::ApprovalRequired);
        }
        if has_unknown_attempt(&tx, plan.execution.provider)? {
            return Err(AiError::UnknownOutcome);
        }
        if has_blocking_attempt(&tx)? {
            if expected_approval.is_some()
                && tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM ai_attempts WHERE job_id=? AND state='reserved')",
                    [job_id],
                    |row| row.get::<_, bool>(0),
                )?
            {
                return Err(AiError::WorkerBusy);
            }
            return Err(AiError::InFlight);
        }
        let ordinal: Option<u32> = tx.query_row("SELECT ordinal FROM ai_requests WHERE job_id=? AND state='pending' ORDER BY ordinal LIMIT 1",[job_id],|r|r.get(0)).optional()?;
        let Some(ordinal) = ordinal else {
            tx.commit()?;
            return Ok(None);
        };
        let retry_scope: Option<(u32,u32,Option<i64>,Option<String>)> = tx.query_row(
            "SELECT max_retries,attempts_started,retry_at_ms,last_attempt_id FROM ai_approval_requests WHERE approval_id=? AND job_id=? AND ordinal=?",
            params![approval_id,job_id,ordinal], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?)),
        ).optional()?;
        let mut previous_retry = None;
        if let Some((max, started, next, last_attempt)) = retry_scope {
            // A legacy executor cannot opt into automatic retry by discovering
            // a newer approval. Native scoped workers carry the reviewed ID.
            if max > 0 && expected_approval.is_none() {
                return Err(AiError::ApprovalRequired);
            }
            if started > max {
                return Err(AiError::ApprovalRequired);
            }
            if let Some(next) = next.filter(|next| *next > at) {
                return Err(AiError::RetryWaiting(next));
            }
            if started > 0 {
                let retryable: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM ai_approval_requests s JOIN ai_attempts a ON a.id=s.last_attempt_id WHERE s.approval_id=? AND s.ordinal=? AND a.state='rejected_429' AND s.retry_state='waiting')",
                    params![approval_id,ordinal], |row| row.get(0))?;
                if !retryable {
                    return Err(AiError::ApprovalRequired);
                }
                previous_retry = Some(last_attempt.zip(next).ok_or(AiError::ApprovalRequired)?);
            }
        } else if approval_id.is_some() {
            return Err(AiError::ApprovalRequired);
        }
        let task = plan
            .requests
            .get(ordinal as usize)
            .ok_or(AiError::PreparationChanged)?
            .clone();
        self.check_model_permission(&plan, job_id, at)?;
        validate_scope(&tx, job_id, &digest, false)?;
        self.check_pacing(&tx, &plan, ordinal, at)?;
        #[cfg(feature = "development-validation")]
        self.check_development_scope(&tx, true)?;
        let attempt_id = uuid::Uuid::new_v4().to_string();
        tx.execute("INSERT INTO ai_attempts(id,job_id,ordinal,state,created_at_ms) VALUES (?,?,?,'reserved',?)",params![attempt_id,job_id,ordinal,at])?;
        if approval_id.is_some() {
            tx.execute(
                "UPDATE ai_approval_requests SET attempts_started=attempts_started+1,
                retry_state=CASE WHEN attempts_started>0 THEN 'retrying' ELSE NULL END,
                retry_at_ms=NULL,last_attempt_id=? WHERE approval_id=? AND ordinal=?",
                params![attempt_id, approval_id, ordinal],
            )?;
        }
        tx.execute(
            "UPDATE ai_requests SET state='reserved' WHERE job_id=? AND ordinal=?",
            params![job_id, ordinal],
        )?;
        audit(&tx, at, "reserved", Some(job_id), &attempt_id)?;
        tx.commit()?;
        Ok(Some(ReservedRequest {
            approval_id,
            previous_retry,
            attempt_id,
            job_id: job_id.into(),
            ordinal,
            task,
            body_snapshot: plan.request_body_snapshot(ordinal)?.clone(),
            execution: plan.execution,
            project_id: plan.project_id,
            credential_id: plan.credential_id,
        }))
    }

    /// Yield a claim if the final pacing check requires a wait after preflight.
    /// The reservation must still be unsent. Restore the previous approved retry,
    /// including its deadline, so waiting cannot consume a provider attempt.
    pub(crate) fn defer_unsent_for_pacing(&self, reservation: &ReservedRequest) -> Result<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let unsent: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM ai_attempts WHERE id=? AND job_id=? AND ordinal=?
             AND state='reserved' AND dispatched_at_ms IS NULL)",
            params![
                reservation.attempt_id,
                reservation.job_id,
                reservation.ordinal
            ],
            |r| r.get(0),
        )?;
        if !unsent {
            return Err(AiError::ApprovalRequired);
        }
        if let Some(approval) = &reservation.approval_id {
            let previous = reservation.previous_retry.as_ref();
            let updated = tx.execute(
                "UPDATE ai_approval_requests SET attempts_started=attempts_started-1,
                 retry_state=CASE WHEN attempts_started>1 THEN 'waiting' END,
                 last_attempt_id=?,retry_at_ms=?
                 WHERE approval_id=? AND job_id=? AND ordinal=? AND last_attempt_id=? AND attempts_started>0",
                params![previous.map(|(id, _)| id), previous.map(|(_, at)| at),
                        approval, reservation.job_id, reservation.ordinal, reservation.attempt_id],
            )?;
            if updated != 1 {
                return Err(AiError::Superseded);
            }
        }
        tx.execute(
            "DELETE FROM ai_attempts WHERE id=?",
            [&reservation.attempt_id],
        )?;
        let updated = tx.execute(
            "UPDATE ai_requests SET state='pending' WHERE job_id=? AND ordinal=? AND state='reserved'",
            params![reservation.job_id, reservation.ordinal],
        )?;
        if updated != 1 {
            return Err(AiError::ApprovalRequired);
        }
        audit(
            &tx,
            self.now_ms(),
            "unsent_pacing_wait",
            Some(&reservation.job_id),
            &reservation.attempt_id,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Recheck authorization immediately before dispatch, after asynchronous local
    /// preflight. The attempt identity must still match the original claim;
    /// its request must still belong to the active approval. This does not create or renew approval.
    pub fn validate_dispatch(&self, reservation: &ReservedRequest) -> Result<()> {
        let at = self.now_ms();
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.require_validation_scope(&tx)?;
        let (plan, digest, state, _) = read_job(&tx, &reservation.job_id)?;
        super::retries::check_generation(
            &tx,
            &reservation.job_id,
            reservation.approval_id.as_deref(),
        )?;
        if state != "approved" {
            return Err(AiError::ApprovalRequired);
        }
        self.check_model_permission(&plan, &reservation.job_id, at)?;
        if plan.digest()? != digest
            || plan.execution != reservation.execution
            || plan.request_body_snapshot(reservation.ordinal)? != &reservation.body_snapshot
            || plan.project_id != reservation.project_id
            || plan.credential_id != reservation.credential_id
            || plan.requests.get(reservation.ordinal as usize) != Some(&reservation.task)
        {
            return Err(AiError::PreparationChanged);
        }
        let actual: Option<(String, u32, String, String)> = tx.query_row(
            "SELECT a.job_id,a.ordinal,a.state,r.state FROM ai_attempts a JOIN ai_requests r ON r.job_id=a.job_id AND r.ordinal=a.ordinal WHERE a.id=?",
            [&reservation.attempt_id],
            |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)),
        ).optional()?;
        if actual
            .as_ref()
            .is_none_or(|(job, ordinal, attempt_state, request_state)| {
                job != &reservation.job_id
                    || *ordinal != reservation.ordinal
                    || attempt_state != "reserved"
                    || request_state != "reserved"
            })
        {
            return Err(AiError::ApprovalRequired);
        }
        validate_scope(&tx, &reservation.job_id, &digest, true)?;
        #[cfg(feature = "development-validation")]
        self.check_development_scope(&tx, false)?;
        let dispatched: Option<i64> = tx.query_row(
            "SELECT dispatched_at_ms FROM ai_attempts WHERE id=?",
            [&reservation.attempt_id],
            |row| row.get(0),
        )?;
        if dispatched.is_none() {
            self.pace_dispatch(&tx, &plan, reservation.ordinal, at)?;
        }
        // Preflight may take time. Record the dispatch boundary independently of
        // the timestamp when the worker claimed its request.
        tx.execute(
            "UPDATE ai_attempts SET dispatched_at_ms=COALESCE(dispatched_at_ms,?) WHERE id=?",
            params![at, reservation.attempt_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn check_model_permission(
        &self,
        plan: &PreparedJob,
        _job_id: &str,
        _at: i64,
    ) -> Result<()> {
        #[cfg(feature = "development-validation")]
        {
            if let Some(scope) = &self.development {
                return scope.verify(plan, _job_id, _at);
            }
            if plan
                .requests
                .iter()
                .any(|task| matches!(task, RequestTask::TranscribeDiagnostic { .. }))
            {
                return Err(AiError::ApprovalRequired);
            }
        }
        let _ = plan;
        Ok(())
    }

    /// This guard is compiled into ordinary desktop builds too. Opening an
    /// evaluation database without its development feature must never turn its
    /// validation campaign and request limits from an ordinary desktop handle.
    pub(super) fn require_validation_scope(&self, connection: &Connection) -> Result<()> {
        let isolated: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name IN ('ai_validation_settings','ai_validation_campaigns','ai_validation_campaign_jobs'))",
            [], |row| row.get(0),
        )?;
        #[cfg(feature = "development-validation")]
        let scoped = self.development.is_some();
        #[cfg(not(feature = "development-validation"))]
        let scoped = false;
        if isolated && !scoped {
            return Err(AiError::ApprovalRequired);
        }
        Ok(())
    }
}
