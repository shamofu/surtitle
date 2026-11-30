//! Retire execution authority and queue device-local cleanup in one transaction.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedJobCleanup {
    pub job_id: String,
    pub media_id: String,
    pub preparation_id: Option<String>,
    /// One validated component below the device's prepared-audio root.
    pub directory_name: Option<String>,
}

impl AiStore {
    pub fn preparation_was_deleted(&self, id: &str) -> Result<bool> {
        Ok(self.connect()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM ai_retired_preparations WHERE id=?)",
            [id],
            |r| r.get(0),
        )?)
    }

    pub fn begin_preparation_cleanup(&self, id: &str, directory_name: &str) -> Result<()> {
        self.connect()?.execute(
            "INSERT OR IGNORE INTO ai_retired_preparations(id,directory_name) VALUES(?,?)",
            params![id, directory_name],
        )?;
        Ok(())
    }

    pub fn pending_preparation_cleanup(&self) -> Result<Vec<(String, String)>> {
        let conn = self.connect()?;
        let mut query=conn.prepare("SELECT id,directory_name FROM ai_retired_preparations WHERE directory_name IS NOT NULL")?;
        let pending = query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(pending)
    }

    pub fn finish_preparation_cleanup(&self, id: &str) -> Result<()> {
        self.connect()?.execute(
            "UPDATE ai_retired_preparations SET directory_name=NULL WHERE id=?",
            [id],
        )?;
        Ok(())
    }

    pub fn job_was_deleted(&self, id: &str) -> Result<bool> {
        Ok(self.connect()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM ai_jobs WHERE id=? AND deleted_at_ms IS NOT NULL)",
            [id],
            |r| r.get(0),
        )?)
    }

    /// Audit references across every live job, including estimates outside the history page.
    pub fn jobs_using_audio(&self, directory: &std::path::Path) -> Result<Vec<String>> {
        let conn = self.connect()?;
        let mut statement = conn.prepare("SELECT id,plan_json FROM ai_jobs WHERE deleted_at_ms IS NULL AND EXISTS(SELECT 1 FROM json_each(plan_json,'$.requests') WHERE json_extract(value,'$.audio.path') IS NOT NULL)")?;
        let mut rows = statement.query([])?;
        let mut jobs = Vec::new();
        let canonical = directory.canonicalize().ok();
        while let Some(row) = rows.next()? {
            let plan: PreparedJob = serde_json::from_str(&row.get::<_, String>(1)?)?;
            if plan
                .requests
                .iter()
                .filter_map(|task| task.audio_attachment())
                .filter_map(|a| a.path.parent())
                .any(|path| {
                    path == directory
                        || canonical
                            .as_ref()
                            .is_some_and(|dir| path.canonicalize().is_ok_and(|p| p == *dir))
                })
            {
                jobs.push(row.get(0)?);
            }
        }
        Ok(jobs)
    }
    #[cfg(test)]
    pub(super) fn delete_job(&self, job_id: &str) -> Result<()> {
        self.retire_jobs(&[job_id.to_owned()], None, None, false)
    }

    /// All free quotes sharing an audio artifact either retire together or stay usable.
    pub fn retire_jobs(
        &self,
        jobs: &[String],
        preparation_id: Option<&str>,
        directory_name: Option<&str>,
        unapproved_only: bool,
    ) -> Result<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for job in jobs {
            let (state, approved, deleted): (String, bool, bool) = tx.query_row(
                "SELECT state,approved_at_ms IS NOT NULL,deleted_at_ms IS NOT NULL FROM ai_jobs WHERE id=?",
                [job], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            if deleted {
                continue;
            }
            let blocked: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM ai_attempts WHERE job_id=? AND state IN ('reserved','unknown'))",
                [job], |r| r.get(0),
            )?;
            if blocked
                || state == "approved"
                || (unapproved_only && (approved || state != "prepared"))
            {
                return Err(AiError::Invalid(format!(
                    "この処理の実行状況を確認してください。 / Review the referencing job and its execution status: {job}"
                )));
            }
            let (plan, _, _, _) = super::accounting::read_job(&tx, job)?;
            tx.execute(
                "INSERT INTO ai_job_cleanup(job_id,media_id,preparation_id,directory_name) VALUES (?,?,?,?)",
                params![job, plan.binding.media_id, preparation_id, directory_name],
            )?;
            for sql in [
                "DELETE FROM ai_transcript_reparses WHERE attempt_id IN (SELECT id FROM ai_attempts WHERE job_id=?)",
                "DELETE FROM ai_transcript_evidence WHERE attempt_id IN (SELECT id FROM ai_attempts WHERE job_id=?)",
                "DELETE FROM ai_job_issues WHERE job_id=?",
                "DELETE FROM ai_local_applications WHERE job_id=?",
                "DELETE FROM ai_approval_requests WHERE job_id=?",
                "DELETE FROM ai_audit WHERE job_id=?",
                "UPDATE ai_requests SET response_json=NULL,error_code=NULL WHERE job_id=?",
            ] {
                tx.execute(sql, [job])?;
            }
            tx.execute(
                "UPDATE ai_jobs SET deleted_at_ms=?,state='cancelled',plan_json='{}',approval_json=NULL WHERE id=?",
                params![self.now_ms(), job],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn pending_job_cleanup(&self) -> Result<Vec<DeletedJobCleanup>> {
        let conn = self.connect()?;
        let mut query = conn.prepare(
            "SELECT job_id,media_id,preparation_id,directory_name FROM ai_job_cleanup ORDER BY rowid",
        )?;
        let pending = query
            .query_map([], |row| {
                Ok(DeletedJobCleanup {
                    job_id: row.get(0)?,
                    media_id: row.get(1)?,
                    preparation_id: row.get(2)?,
                    directory_name: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(pending)
    }

    pub fn finish_job_cleanup(&self, job_id: &str) -> Result<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Also scrub results retired by a previous schema before its first cleanup pass.
        tx.execute("UPDATE ai_jobs SET plan_json='{}',approval_json=NULL,state='cancelled' WHERE id=? AND deleted_at_ms IS NOT NULL",[job_id])?;
        tx.execute("DELETE FROM ai_job_cleanup WHERE job_id=?", [job_id])?;
        tx.commit()?;
        Ok(())
    }
}
