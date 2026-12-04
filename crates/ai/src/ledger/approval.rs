//! Preparation, explicit approval, and job lifecycle changes.
use super::accounting::{has_unknown_attempt, read_job};
use super::{audit, AiStore, JobQuote};
use crate::{AiError, PreparedJob, Result};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};

struct ApprovalOptions {
    retry: bool,
    acknowledge_unqualified: bool,
    retry_policy_version: Option<u32>,
}

pub(super) fn insert_job(
    tx: &Transaction<'_>,
    plan: &PreparedJob,
    digest: &str,
    at: i64,
    state: &str,
) -> Result<String> {
    let id = uuid::Uuid::new_v4().to_string();
    tx.execute(
        "INSERT INTO ai_jobs(id,digest,plan_json,state,created_at_ms,quote_expires_at_ms,provider)
         VALUES (?,?,?,?,?,?,?)",
        params![
            id,
            digest,
            serde_json::to_string(plan)?,
            state,
            at,
            at + 30 * 60 * 1000,
            plan.provider().as_str()
        ],
    )?;
    for ordinal in 0..plan.requests.len() {
        tx.execute(
            "INSERT INTO ai_requests(job_id,ordinal) VALUES (?,?)",
            params![id, ordinal as i64],
        )?;
    }
    audit(tx, at, "prepared", Some(&id), digest)?;
    Ok(id)
}

impl AiStore {
    pub fn prepare(&self, plan: PreparedJob) -> Result<JobQuote> {
        self.prepare_at(plan, self.now_ms())
    }

    pub(super) fn prepare_at(&self, plan: PreparedJob, at: i64) -> Result<JobQuote> {
        plan.validate()?;
        let digest = plan.digest()?;
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT id FROM ai_jobs WHERE digest=? AND state='prepared'",
                [&digest],
                |r| r.get(0),
            )
            .optional()?;
        let id = if let Some(id) = existing {
            id
        } else {
            insert_job(&tx, &plan, &digest, at, "prepared")?
        };
        tx.commit()?;
        self.quote(&id)
    }

    /// Produce a fresh review window without approving or replaying anything.
    pub fn refresh_quote(&self, job_id: &str) -> Result<JobQuote> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (_, _, state, _) = read_job(&tx, job_id)?;
        if !["prepared", "paused", "needs_review"].contains(&state.as_str()) {
            return Err(AiError::ApprovalRequired);
        }
        tx.execute(
            "UPDATE ai_jobs SET quote_expires_at_ms=? WHERE id=?",
            params![self.now_ms() + 30 * 60 * 1000, job_id],
        )?;
        audit(
            &tx,
            self.now_ms(),
            "quote_refreshed",
            Some(job_id),
            "No additional work approved",
        )?;
        tx.commit()?;
        self.quote(job_id)
    }

    pub fn approve(&self, job_id: &str, expected_digest: &str) -> Result<()> {
        self.approve_at(job_id, expected_digest, self.now_ms(), false)
    }

    /// Explicitly approve another attempt after reviewing its new reservation. Completed
    /// requests are never replayed. Unknown outcomes must be acknowledged separately first.
    pub fn reapprove(&self, job_id: &str, expected_digest: &str) -> Result<()> {
        self.approve_at(job_id, expected_digest, self.now_ms(), true)
    }

    pub fn approve_scope(
        &self,
        job_id: &str,
        digest: &str,
        acknowledge_unqualified: bool,
    ) -> Result<()> {
        self.approve_scoped_at(
            job_id,
            digest,
            self.now_ms(),
            false,
            acknowledge_unqualified,
        )
    }

    pub fn reapprove_scope(
        &self,
        job_id: &str,
        digest: &str,
        acknowledge_unqualified: bool,
    ) -> Result<()> {
        self.approve_scoped_at(job_id, digest, self.now_ms(), true, acknowledge_unqualified)
    }

    pub(super) fn approve_at(
        &self,
        job_id: &str,
        digest: &str,
        at: i64,
        retry: bool,
    ) -> Result<()> {
        self.approve_scoped_at(job_id, digest, at, retry, true)
    }

    fn approve_scoped_at(
        &self,
        job_id: &str,
        expected_digest: &str,
        at: i64,
        retry: bool,
        acknowledge_unqualified: bool,
    ) -> Result<()> {
        self.approve_retry_scoped_at(
            job_id,
            expected_digest,
            at,
            ApprovalOptions {
                retry,

                acknowledge_unqualified,
                retry_policy_version: None,
            },
        )
        .map(|_| ())
    }

    /// Approval explicitly includes the displayed, fixed retry policy. Omitting
    /// its version preserves the previous one-send-per-request scope.
    pub fn approve_scope_with_retry(
        &self,
        job_id: &str,
        digest: &str,
        acknowledge_unqualified: bool,
        retry_policy_version: Option<u32>,
    ) -> Result<String> {
        self.approve_retry_scoped_at(
            job_id,
            digest,
            self.now_ms(),
            ApprovalOptions {
                retry: false,
                acknowledge_unqualified,
                retry_policy_version,
            },
        )
    }

    pub fn reapprove_scope_with_retry(
        &self,
        job_id: &str,
        digest: &str,
        acknowledge_unqualified: bool,
        retry_policy_version: Option<u32>,
    ) -> Result<String> {
        self.approve_retry_scoped_at(
            job_id,
            digest,
            self.now_ms(),
            ApprovalOptions {
                retry: true,
                acknowledge_unqualified,
                retry_policy_version,
            },
        )
    }

    fn approve_retry_scoped_at(
        &self,
        job_id: &str,
        expected_digest: &str,
        at: i64,
        options: ApprovalOptions,
    ) -> Result<String> {
        let ApprovalOptions {
            retry,
            acknowledge_unqualified,
            retry_policy_version,
        } = options;
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.require_validation_scope(&tx)?;
        let (plan, digest, state, expiry) = read_job(&tx, job_id)?;
        plan.validate()?;
        let max_retries = match retry_policy_version {
            None => 0,
            Some(version) => {
                self.retry_policy_for_plan(&plan)
                    .filter(|policy| policy.version == version)
                    .ok_or(AiError::ApprovalRequired)?
                    .max_retries
            }
        };
        if digest != expected_digest
            || digest != plan.digest()?
            || ["approved", "completed", "cancelled"].contains(&state.as_str())
            || at > expiry
            || !acknowledge_unqualified
        {
            return Err(AiError::ApprovalRequired);
        }
        self.check_model_permission(&plan, job_id, at)?;
        if has_unknown_attempt(&tx, plan.execution.provider)? {
            return Err(AiError::UnknownOutcome);
        }
        // Other approved jobs may join the native dispatch queue. A currently
        // executing attempt on this same job cannot be superseded by reapproval.
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM ai_attempts WHERE job_id=? AND state='reserved')",
            [job_id],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(AiError::WorkerBusy);
        }
        if let Some(until) = super::retries::retry_floor(&tx, job_id, at)? {
            return Err(AiError::RetryWaiting(until));
        }
        if !retry && state == "needs_review" {
            return Err(AiError::ApprovalRequired);
        }
        let pending: u64 = tx.query_row(
            "SELECT COUNT(*) FROM ai_requests WHERE job_id=? AND state!='completed'",
            [job_id],
            |r| r.get::<_, i64>(0),
        )? as u64;
        if pending == 0 {
            return Err(AiError::Invalid(
                "All provider requests already completed; no retry is needed".into(),
            ));
        }
        #[cfg(feature = "development-validation")]
        self.check_development_scope(&tx, true)?;
        let previous: u64 = tx.query_row(
            "SELECT COUNT(*) FROM ai_attempts WHERE job_id=?",
            [job_id],
            |r| r.get::<_, i64>(0),
        )? as u64;
        let approval_id = uuid::Uuid::new_v4().to_string();
        let approval = serde_json::json!({"digest":digest,"max_attempts":previous + pending * u64::from(max_retries + 1),
            "approval_id":approval_id,"retry_policy_version":retry_policy_version,
            "acknowledge_unqualified":acknowledge_unqualified});
        if retry {
            tx.execute("UPDATE ai_requests SET state='pending',error_code=NULL WHERE job_id=? AND state IN ('failed','needs_review')",[job_id])?;
        }
        tx.execute("INSERT INTO ai_approval_requests(approval_id,job_id,ordinal,max_retries,retry_at_ms,retry_floor_ms,retry_state)
            SELECT ?,r.job_id,r.ordinal,?,
                (SELECT MAX(s.retry_floor_ms) FROM ai_approval_requests s WHERE s.job_id=r.job_id AND s.ordinal=r.ordinal),
                (SELECT MAX(s.retry_floor_ms) FROM ai_approval_requests s WHERE s.job_id=r.job_id AND s.ordinal=r.ordinal),
                CASE WHEN EXISTS(SELECT 1 FROM ai_approval_requests s WHERE s.job_id=r.job_id AND s.ordinal=r.ordinal AND s.retry_floor_ms>?) THEN 'waiting' ELSE NULL END
            FROM ai_requests r WHERE r.job_id=? AND r.state!='completed'",
            params![approval_id,max_retries,at,job_id])?;
        tx.execute(
            "UPDATE ai_jobs SET state='approved',approved_at_ms=?,approval_json=? WHERE id=?",
            params![at, serde_json::to_string(&approval)?, job_id],
        )?;
        audit(
            &tx,
            at,
            if retry { "reapproved" } else { "approved" },
            Some(job_id),
            &serde_json::to_string(&approval)?,
        )?;
        tx.commit()?;
        Ok(approval_id)
    }

    pub fn pause(&self, job_id: &str) -> Result<()> {
        self.stop(job_id, "paused")
    }

    pub fn cancel(&self, job_id: &str) -> Result<()> {
        self.stop(job_id, "cancelled")
    }

    fn stop(&self, job_id: &str, state: &str) -> Result<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed=tx.execute(
            "UPDATE ai_jobs SET state=? WHERE id=? AND deleted_at_ms IS NULL AND state NOT IN ('completed','cancelled')",
            params![state, job_id],
        )?;
        if changed == 0 {
            return Ok(());
        }
        audit(
            &tx,
            self.now_ms(),
            state,
            Some(job_id),
            "The provider may finish an in-flight request",
        )?;
        tx.commit()?;
        Ok(())
    }
}
