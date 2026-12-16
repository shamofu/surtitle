//! Read-only job quotes, prepared plans, responses, and reported usage.
use super::accounting::read_job;
use super::{AiStore, AttemptSummary, JobQuote, ProviderUsage, RequestCounts, UsageTotals};
use crate::{AiError, OutputFailureReason, ParsedOutput, PreparedJob, RequestTask, Result};
use rusqlite::params;

pub type StudyHistoryEntry = (String, PreparedJob, Vec<(u32, ParsedOutput)>);

impl AiStore {
    pub fn has_in_flight_attempt(&self, job: &str) -> Result<bool> {
        Ok(self.connect()?.query_row(
            "SELECT EXISTS (SELECT 1 FROM ai_attempts WHERE job_id=? AND state='reserved')",
            [job],
            |row| row.get(0),
        )?)
    }

    /// File-backed application metadata may outlive the ledger job it refers to.
    pub fn job_exists(&self, job_id: &str) -> Result<bool> {
        Ok(self.connect()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM ai_jobs WHERE id=? AND deleted_at_ms IS NULL)",
            [job_id],
            |row| row.get(0),
        )?)
    }

    pub fn quote(&self, job_id: &str) -> Result<JobQuote> {
        let conn = self.connect()?;
        let (plan, digest, state, expiry) = read_job(&conn, job_id)?;
        let requests = plan.request_scopes()?;
        let audio_duration_ms = requests.iter().map(|r| r.audio_duration_ms).sum();
        let mut states = conn.prepare(
            "SELECT ordinal,state,error_code FROM ai_requests WHERE job_id=? ORDER BY ordinal",
        )?;
        let request_states = states
            .query_map([job_id], |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut request_counts = RequestCounts {
            total: request_states.len() as u32,
            ..Default::default()
        };
        for (_, state, code) in &request_states {
            match state.as_str() {
                "completed" => request_counts.succeeded += 1,
                "reserved" => request_counts.in_flight += 1,
                "failed"
                    if code
                        .as_deref()
                        .and_then(OutputFailureReason::from_code)
                        .is_some() =>
                {
                    request_counts.rejected += 1
                }
                _ => request_counts.pending += 1,
            }
        }
        let remaining_ordinals: Vec<u32> = request_states
            .into_iter()
            .filter_map(|(ordinal, state, _)| (state != "completed").then_some(ordinal))
            .collect();
        let completed_requests = requests.len() as u32 - remaining_ordinals.len() as u32;
        let total_output_tokens = plan.total_output_tokens();
        let created_at_ms = conn.query_row(
            "SELECT created_at_ms FROM ai_jobs WHERE id=?",
            [job_id],
            |r| r.get(0),
        )?;
        Ok(JobQuote {
            id: job_id.into(),
            title: plan.title,
            digest,
            project_id: plan.project_id,
            credential_id: plan.credential_id,
            binding: plan.binding,
            state,
            requests,
            usage: usage_totals(&conn, Some(job_id))?,
            remaining_ordinals,
            completed_requests,
            request_counts,
            created_at_ms,
            audio_duration_ms,
            execution: plan.execution,
            total_output_tokens,
            quote_expires_at_ms: expiry,
        })
    }

    pub fn list_jobs(&self) -> Result<Vec<JobQuote>> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
            "SELECT id FROM ai_jobs WHERE deleted_at_ms IS NULL ORDER BY created_at_ms DESC LIMIT 500",
        )?;
        let ids: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        ids.iter().map(|id| self.quote(id)).collect()
    }

    /// Native integration may compare the originally approved input against current
    /// source data before dispatch or applying results. This does not grant approval.
    pub fn prepared_job(&self, job_id: &str) -> Result<PreparedJob> {
        let conn = self.connect()?;
        let (plan, digest, _, _) = read_job(&conn, job_id)?;
        if plan.digest()? != digest {
            return Err(AiError::PreparationChanged);
        }
        Ok(plan)
    }

    /// Read this media's completed study requests in newest-job order.
    pub fn study_history(&self, media_id: &str) -> Result<Vec<StudyHistoryEntry>> {
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        let mut jobs = tx.prepare(
            "SELECT j.id,j.plan_json,j.digest FROM ai_jobs j
             WHERE j.deleted_at_ms IS NULL
             AND json_extract(j.plan_json,'$.binding.media_id')=?1
             AND EXISTS(SELECT 1 FROM ai_requests r WHERE r.job_id=j.id
                 AND r.state='completed'
                 AND json_extract(r.response_json,'$.kind') IN ('scene_study','decision','vocabulary'))
             ORDER BY j.created_at_ms DESC,j.rowid DESC",
        )?;
        let mut requests = tx.prepare(
            "SELECT ordinal,response_json FROM ai_requests
             WHERE job_id=?1 AND state='completed'
             AND json_extract(response_json,'$.kind') IN ('scene_study','decision','vocabulary')
             ORDER BY ordinal",
        )?;
        let mut history = Vec::new();
        let mut rows = jobs.query([media_id])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let plan: PreparedJob = serde_json::from_str(&row.get::<_, String>(1)?)?;
            let expected_digest: String = row.get(2)?;
            if plan.digest()? != expected_digest {
                return Err(AiError::PreparationChanged);
            }
            let mut results = Vec::new();
            let mut result_rows = requests.query([&id])?;
            while let Some(row) = result_rows.next()? {
                let ordinal: u32 = row.get(0)?;
                let task = plan
                    .requests
                    .get(ordinal as usize)
                    .ok_or(AiError::PreparationChanged)?;
                let output = serde_json::from_str(&row.get::<_, String>(1)?)?;
                if matches!(
                    (task, &output),
                    (
                        RequestTask::SceneStudy { .. },
                        ParsedOutput::SceneStudy { .. }
                    ) | (RequestTask::Decision { .. }, ParsedOutput::Decision { .. })
                        | (
                            RequestTask::Vocabulary { .. } | RequestTask::Explanation { .. },
                            ParsedOutput::Vocabulary { .. }
                        )
                ) {
                    results.push((ordinal, output));
                }
            }
            if !results.is_empty() {
                history.push((id, plan, results));
            }
        }
        Ok(history)
    }

    pub fn response(&self, job_id: &str, ordinal: u32) -> Result<Option<ParsedOutput>> {
        let conn = self.connect()?;
        let json: Option<String> = conn.query_row(
            "SELECT response_json FROM ai_requests WHERE job_id=? AND ordinal=?",
            params![job_id, ordinal],
            |r| r.get(0),
        )?;
        json.map(|s| serde_json::from_str(&s).map_err(Into::into))
            .transpose()
    }

    /// Invalid or partial received evidence is still inspectable after a failed first request.
    pub fn has_transcript_result(&self, job_id: &str) -> Result<bool> {
        Ok(self.connect()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM ai_requests WHERE job_id=? AND response_json IS NOT NULL UNION ALL SELECT 1 FROM ai_transcript_evidence e JOIN ai_attempts a ON a.id=e.attempt_id WHERE a.job_id=?)",
            params![job_id, job_id], |row| row.get(0),
        )?)
    }

    pub fn summary(&self) -> Result<ProviderUsage> {
        let conn = self.connect()?;
        let mut stmt = conn.prepare("SELECT id,job_id,ordinal,state,created_at_ms FROM ai_attempts WHERE state='unknown' ORDER BY created_at_ms")?;
        let unknown_attempts = stmt
            .query_map([], |r| {
                Ok(AttemptSummary {
                    id: r.get(0)?,
                    job_id: r.get(1)?,
                    ordinal: r.get(2)?,
                    state: r.get(3)?,
                    created_at_ms: r.get(4)?,
                })
            })?
            .collect::<std::result::Result<_, _>>()?;
        Ok(ProviderUsage {
            totals: usage_totals(&conn, None)?,
            unknown_attempts,
        })
    }
}

fn usage_totals(conn: &rusqlite::Connection, job_id: Option<&str>) -> Result<UsageTotals> {
    let mut stmt = conn.prepare(if job_id.is_some() {
        "SELECT state,usage_json FROM ai_attempts WHERE job_id=? AND dispatched_at_ms IS NOT NULL"
    } else {
        "SELECT state,usage_json FROM ai_attempts WHERE dispatched_at_ms IS NOT NULL"
    })?;
    let mut rows = stmt.query(rusqlite::params_from_iter(job_id))?;
    let mut totals = UsageTotals::default();
    while let Some(row) = rows.next()? {
        totals.started_sends += 1;
        if row.get::<_, String>(0)? != "settled" {
            continue;
        }
        let Some(json) = row.get::<_, Option<String>>(1)? else {
            totals.unreported_sends += 1;
            continue;
        };
        let values: serde_json::Value = serde_json::from_str(&json)?;
        if let Ok((input, output)) = crate::vertex::usage_counts(&values) {
            totals.token_reports += 1;
            totals.input_tokens = totals.input_tokens.saturating_add(input);
            totals.output_tokens = totals.output_tokens.saturating_add(output);
        } else {
            totals.unreported_sends += 1;
        }
    }
    Ok(totals)
}
