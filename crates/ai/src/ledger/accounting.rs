//! Shared transaction queries and approval and dispatch invariants.
use crate::{AiError, AiProvider, PreparedJob, Result};
use rusqlite::Connection;

pub(super) fn validate_scope(
    conn: &Connection,
    job: &str,
    digest: &str,
    already_reserved: bool,
) -> Result<()> {
    let raw: Option<String> =
        conn.query_row("SELECT approval_json FROM ai_jobs WHERE id=?", [job], |r| {
            r.get(0)
        })?;
    let approval: serde_json::Value =
        serde_json::from_str(raw.as_deref().ok_or(AiError::ApprovalRequired)?)?;
    let attempts: u64 = conn.query_row(
        "SELECT COUNT(*) FROM ai_attempts WHERE job_id=?",
        [job],
        |r| r.get::<_, i64>(0),
    )? as u64;
    if approval["digest"].as_str() != Some(digest)
        || approval["acknowledge_unqualified"].as_bool() != Some(true)
        || approval["max_attempts"].as_u64().is_none_or(|limit| {
            if already_reserved {
                attempts > limit
            } else {
                attempts >= limit
            }
        })
    {
        return Err(AiError::ApprovalRequired);
    }
    Ok(())
}
pub(super) fn read_job(conn: &Connection, id: &str) -> Result<(PreparedJob, String, String, i64)> {
    let (s, d, state, expiry): (String, String, String, i64) = conn.query_row(
        "SELECT plan_json,digest,state,quote_expires_at_ms FROM ai_jobs WHERE id=? AND deleted_at_ms IS NULL",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    Ok((serde_json::from_str(&s)?, d, state, expiry))
}
pub(super) fn has_blocking_attempt(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM ai_attempts WHERE state='reserved')",
        [],
        |r| r.get(0),
    )?)
}
pub(super) fn has_unknown_attempt(conn: &Connection, provider: AiProvider) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM ai_attempts a JOIN ai_jobs j ON j.id=a.job_id WHERE a.state='unknown' AND j.provider=?)",
        [provider.as_str()],
        |row| row.get(0),
    )?)
}
