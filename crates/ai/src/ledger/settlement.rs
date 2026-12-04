//! Durable settlement, unknown outcomes, and interrupted-work recovery.
use super::{audit, AiStore};
use crate::{
    AiError, OutputFailureReason, ParsedOutput, ReservedRequest, Result, TextFailurePolicy,
};
use rusqlite::{params, TransactionBehavior};

impl AiStore {
    pub fn require_review(&self, job_id: &str, reason: &str) -> Result<()> {
        let conn = self.connect()?;
        conn.execute(
            "UPDATE ai_jobs SET state='needs_review' WHERE id=? AND state!='cancelled'",
            [job_id],
        )?;
        audit(
            &conn,
            self.now_ms(),
            "source_review_required",
            Some(job_id),
            reason,
        )?;
        Ok(())
    }

    /// Only call when the native worker knows no paid request was sent (e.g. key import
    /// or fingerprint failed).
    pub fn release_unsent(&self, attempt_id: &str, code: &str) -> Result<()> {
        self.finish_attempt(attempt_id, None, None, Some(code), "released")
    }

    /// Record a definitive pre-generation HTTP client rejection
    /// (400, 401, 403, 404, 409, 422) while moving the request and job to review.
    pub fn release_rejected_http(&self, attempt_id: &str, status: u16) -> Result<()> {
        let code = format!("http_{status}");
        self.finish_attempt(attempt_id, None, None, Some(&code), "rejected_http")
    }

    pub fn settle(
        &self,
        attempt_id: &str,
        usage: &serde_json::Value,
        response: Option<&ParsedOutput>,
        validation_error: Option<&str>,
    ) -> Result<()> {
        self.finish_attempt(
            attempt_id,
            Some(usage),
            response,
            validation_error,
            "settled",
        )
    }

    pub(crate) fn settle_valid_output(
        &self,
        attempt_id: &str,
        usage: Option<&serde_json::Value>,
        output: &ParsedOutput,
    ) -> Result<()> {
        self.finish_attempt(attempt_id, usage, Some(output), None, "settled")
    }

    /// Record a fully received text response rejected by output validation.
    /// Only this fixed diagnostic class can be skipped by an opted-in plan.
    /// Unknown usage, transport failure, and local persistence errors never
    /// become settled rejections and therefore still block further dispatch.
    pub fn settle_rejected(
        &self,
        request: &ReservedRequest,
        usage: &serde_json::Value,
        reason: OutputFailureReason,
    ) -> Result<()> {
        self.finish_attempt(
            &request.attempt_id,
            Some(usage),
            None,
            Some(reason.code()),
            "settled",
        )
    }

    pub(crate) fn record_model_version(
        &self,
        provider: crate::AiProvider,
        attempt_id: &str,
        value: Option<&str>,
    ) -> Result<()> {
        if let Some(version) =
            value.filter(|v| crate::execution::valid_provider_model_id(provider, v))
        {
            self.connect()?.execute(
                "UPDATE ai_attempts SET model_version=? WHERE id=? AND state='reserved'",
                params![version, attempt_id],
            )?;
        }
        Ok(())
    }

    pub(crate) fn mark_unknown_usage(
        &self,
        attempt_id: &str,
        observed: &serde_json::Value,
    ) -> Result<()> {
        self.finish_attempt(
            attempt_id,
            Some(observed),
            None,
            Some("usage_unknown"),
            "unknown",
        )
    }

    pub fn mark_unknown(&self, attempt_id: &str) -> Result<()> {
        self.finish_attempt(attempt_id, None, None, Some("unknown_outcome"), "unknown")
    }

    fn finish_attempt(
        &self,
        id: &str,
        usage: Option<&serde_json::Value>,
        response: Option<&ParsedOutput>,
        error: Option<&str>,
        state: &str,
    ) -> Result<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (job_id, ordinal, previous): (String, u32, String) = tx.query_row(
            "SELECT job_id,ordinal,state FROM ai_attempts WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        if !["reserved", "unknown"].contains(&previous.as_str()) {
            return Err(AiError::Invalid(
                "Attempt is already final; settlement is never applied twice".into(),
            ));
        }
        if matches!(state, "released" | "rejected_http") && previous != "reserved" {
            return Err(AiError::UnknownOutcome);
        }
        tx.execute(
            "UPDATE ai_attempts SET state=?,settled_at_ms=?,usage_json=? WHERE id=?",
            params![
                state,
                self.now_ms(),
                usage.map(serde_json::to_string).transpose()?,
                id
            ],
        )?;
        tx.execute("UPDATE ai_approval_requests SET retry_state=NULL,retry_at_ms=NULL WHERE last_attempt_id=?", [id])?;
        let success = response.is_some() && error.is_none() && state == "settled";
        let dispatched: bool = tx.query_row(
            "SELECT dispatched_at_ms IS NOT NULL FROM ai_attempts WHERE id=?",
            [id],
            |row| row.get(0),
        )?;
        let (plan, _, _, _) = super::accounting::read_job(&tx, &job_id)?;
        if previous == "reserved" && dispatched && state != "released" {
            self.pace_outcome(&tx, &plan, ordinal, success)?;
        }
        tx.execute("UPDATE ai_requests SET state=?,response_json=?,error_code=? WHERE job_id=? AND ordinal=?",params![if success {"completed"} else if state == "unknown" {"unknown"} else {"failed"},response.map(serde_json::to_string).transpose()?,error,job_id,ordinal])?;
        // Both adapters normalize text usage before settlement. In particular,
        // OpenAI output_tokens already includes reasoning; the shared parser
        // must never add its provider-specific details a second time.
        // OpenAI transcription can report duration alone.
        let duration_usage = plan.execution.provider == crate::AiProvider::Openai
            && plan
                .requests
                .get(ordinal as usize)
                .and_then(|task| task.audio_attachment())
                .is_some();
        let output_within_limit = duration_usage
            || usage
                .and_then(|usage| crate::vertex::usage_counts(usage).ok())
                .is_some_and(|(_, tokens)| tokens <= u64::from(plan.execution.max_output_tokens));
        let skip_rejection = !success
            && state == "settled"
            && dispatched
            && error.and_then(OutputFailureReason::from_code).is_some()
            && output_within_limit
            && plan.text_failure_policy == TextFailurePolicy::SkipRejected;
        if !success && !skip_rejection {
            tx.execute(
                "UPDATE ai_jobs SET state='needs_review' WHERE id=? AND state NOT IN ('cancelled','paused')",
                [&job_id],
            )?;
        } else {
            // A drained batch with rejected requests is finished, but it still
            // has work the user may explicitly reapprove. Never leave it running.
            tx.execute("UPDATE ai_jobs SET state=CASE WHEN EXISTS(SELECT 1 FROM ai_requests WHERE job_id=? AND state!='completed') THEN 'needs_review' ELSE 'completed' END WHERE id=? AND state='approved' AND NOT EXISTS(SELECT 1 FROM ai_requests WHERE job_id=? AND state IN ('pending','reserved','unknown'))",params![job_id,job_id,job_id])?;
        }
        audit(&tx, self.now_ms(), state, Some(&job_id), id)?;
        tx.commit()?;
        Ok(())
    }

    /// Call once at application startup, before starting workers. Dispatch history is retained.
    pub fn recover_interrupted(&self) -> Result<u64> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let interrupted = {
            let mut statement = tx.prepare("SELECT id FROM ai_jobs WHERE state='approved'")?;
            let jobs = statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            jobs
        };
        let dispatched = {
            let mut statement = tx.prepare("SELECT job_id,ordinal FROM ai_attempts WHERE state='reserved' AND dispatched_at_ms IS NOT NULL")?;
            let rows = statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            rows
        };
        for (job, ordinal) in dispatched {
            let (plan, _, _, _) = super::accounting::read_job(&tx, &job)?;
            self.pace_outcome(&tx, &plan, ordinal, false)?;
        }
        tx.execute("UPDATE ai_requests SET state='pending',error_code=NULL
            WHERE state='reserved' AND EXISTS (SELECT 1 FROM ai_attempts a WHERE a.job_id=ai_requests.job_id AND a.ordinal=ai_requests.ordinal AND a.state='reserved' AND a.dispatched_at_ms IS NULL)", [])?;
        tx.execute("UPDATE ai_attempts SET state='released' WHERE state='reserved' AND dispatched_at_ms IS NULL", [])?;
        let changed = tx.execute(
            "UPDATE ai_attempts SET state='unknown' WHERE state='reserved'",
            [],
        )?;
        tx.execute(
            "UPDATE ai_approval_requests SET retry_state=NULL,retry_at_ms=NULL
            WHERE last_attempt_id IN (SELECT id FROM ai_attempts WHERE state IN ('unknown','released'))",
            [],
        )?;
        tx.execute("UPDATE ai_requests SET state='unknown',error_code='interrupted' WHERE state='reserved'",[])?;
        tx.execute(
            "UPDATE ai_jobs SET state='needs_review' WHERE state='approved'",
            [],
        )?;
        audit(
            &tx,
            self.now_ms(),
            "recovered_interrupted",
            None,
            &changed.to_string(),
        )?;
        tx.commit()?;
        for job in interrupted {
            let unknown: bool = self.connect()?.query_row(
                "SELECT EXISTS(SELECT 1 FROM ai_attempts WHERE job_id=? AND state='unknown')",
                [&job],
                |row| row.get(0),
            )?;
            self.record_job_issue(
                &job,
                if unknown {
                    "unknown_outcome"
                } else {
                    "interrupted"
                },
                "recovery",
                None,
                if unknown { "review_unknown" } else { "resume" },
            )?;
        }
        Ok(changed as u64)
    }

    /// Finish only locally applied jobs whose requests are already durably complete.
    pub fn finish_local_application(&self, job_id: &str) -> Result<()> {
        self.connect()?.execute("UPDATE ai_jobs SET state='completed' WHERE id=? AND state IN ('needs_review','paused') AND NOT EXISTS(SELECT 1 FROM ai_requests WHERE job_id=? AND state!='completed')", params![job_id,job_id])?;
        Ok(())
    }

    /// Record review of an unknown outcome. The attempt remains in history and any
    /// subsequent send requires a separate approval.
    pub fn acknowledge_unknown(&self, attempt_id: &str) -> Result<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (job, ordinal): (String, u32) = tx.query_row(
            "SELECT job_id,ordinal FROM ai_attempts WHERE id=? AND state='unknown'",
            [attempt_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        tx.execute(
            "UPDATE ai_attempts SET state='accepted_unknown' WHERE id=?",
            [attempt_id],
        )?;
        tx.execute("UPDATE ai_requests SET state='needs_review' WHERE job_id=? AND ordinal=? AND state='unknown'",params![job,ordinal])?;
        audit(
            &tx,
            self.now_ms(),
            "unknown_outcome_acknowledged",
            Some(&job),
            attempt_id,
        )?;
        tx.commit()?;
        Ok(())
    }
}
