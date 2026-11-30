use crate::{models::*, AiError, ExecutionConfig, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod accounting;
mod approval;
mod deletion;
pub use deletion::DeletedJobCleanup;
mod dispatch;
mod initialize;
mod issues;
mod local_applications;
mod pacing;
mod read;
mod retries;
mod settlement;
pub use issues::JobIssue;
pub use pacing::{PacingStatus, DEFAULT_PACING_INTERVAL_MS, MAX_PACING_INTERVAL_MS};
pub use retries::{RetryPolicy, RetryStatus};

mod transcript_evidence;
pub use transcript_evidence::*;

#[cfg(feature = "development-validation")]
mod development;
#[cfg(feature = "development-validation")]
pub use development::{ValidationApproval, ValidationAttempt, ValidationTotals};
#[cfg(feature = "development-validation")]
pub use development::{ValidationCampaignApproval, ValidationCampaignJob, ValidationCampaignQuote};
#[cfg(feature = "e2e-fixtures")]
mod e2e_fixtures;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobQuote {
    pub id: String,
    pub title: String,
    pub digest: String,
    pub project_id: String,
    pub credential_id: String,
    pub binding: PreparationBinding,
    pub state: String,
    pub requests: Vec<RequestScope>,
    pub usage: UsageTotals,
    pub remaining_ordinals: Vec<u32>,
    pub completed_requests: u32,
    #[serde(default)]
    pub request_counts: RequestCounts,
    pub audio_duration_ms: u64,
    pub execution: ExecutionConfig,
    pub total_output_tokens: u64,
    #[serde(rename = "expiresAtMs")]
    pub quote_expires_at_ms: i64,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RequestCounts {
    pub total: u32,
    pub succeeded: u32,
    /// Received output rejected after its usage was durably settled.
    pub rejected: u32,
    /// Unresolved work, including blocked or unknown requests, excluding in-flight work.
    pub pending: u32,
    pub in_flight: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderUsage {
    pub totals: UsageTotals,
    pub unknown_attempts: Vec<AttemptSummary>,
}

/// Sums cover only provider-reported usage. Duration-only and missing reports
/// do not contribute synthetic token observations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageTotals {
    pub started_sends: u64,
    #[serde(default)]
    pub unreported_sends: u64,
    pub token_reports: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub duration_reports: u64,
    pub audio_duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttemptSummary {
    pub id: String,
    pub job_id: String,
    pub ordinal: u32,
    pub state: String,
    pub created_at_ms: i64,
}

/// A native-only reservation token. Do not expose this token as a renderer command.
#[derive(Debug, Clone)]
pub struct ReservedRequest {
    /// Generation of the approval that reserved this exact attempt.
    pub approval_id: Option<String>,
    pub(crate) previous_retry: Option<(String, i64)>,
    pub attempt_id: String,
    pub job_id: String,
    pub ordinal: u32,
    pub task: RequestTask,
    pub project_id: String,
    pub credential_id: String,
    pub execution: ExecutionConfig,
    pub body_snapshot: serde_json::Value,
}

#[derive(Debug, Clone)]
pub struct AiStore {
    path: PathBuf,
    // Runtime copy of the user preference; observed provider deadlines live in SQLite.
    pacing_interval: std::sync::Arc<std::sync::atomic::AtomicU64>,
    #[cfg(feature = "development-validation")]
    development: Option<std::sync::Arc<development::DevelopmentScope>>,
    #[cfg(any(test, feature = "test-support"))]
    clock: std::sync::Arc<std::sync::atomic::AtomicI64>,
}

#[cfg(test)]
pub(crate) const TEST_NOW_MS: i64 = 1_788_825_600_000; // 2026-09-08 00:00:00 UTC

impl AiStore {
    /// The clock used by ledger deadlines and the native worker waiting on them.
    pub fn now_ms(&self) -> i64 {
        #[cfg(any(test, feature = "test-support"))]
        {
            let at = self.clock.load(std::sync::atomic::Ordering::SeqCst);
            if at != i64::MIN {
                return at;
            }
        }
        crate::now_ms()
    }

    /// Per-store deterministic clock shared by clones, absent from production builds.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn set_test_time(&self, at: i64) {
        assert_ne!(at, i64::MIN, "reserved for the system clock");
        self.clock.store(at, std::sync::atomic::Ordering::SeqCst);
    }
}

fn audit(conn: &Connection, at: i64, event: &str, job: Option<&str>, detail: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO ai_audit(at_ms,event,job_id,detail) VALUES (?,?,?,?)",
        params![at, event, job, detail],
    )?;
    Ok(())
}

#[cfg(test)]
mod provider_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod fault_tests;
#[cfg(test)]
mod vocabulary_tests;
