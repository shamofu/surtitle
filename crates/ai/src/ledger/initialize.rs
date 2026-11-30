//! SQLite schema and connection configuration.
#[cfg(test)]
use super::TEST_NOW_MS;
use super::{transcript_evidence, AiStore};
use crate::{AiError, Result};
use rusqlite::{Connection, TransactionBehavior};
use std::path::Path;
use std::time::Duration;

impl AiStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        // Inspect the SQLite header before opening writable SQLite/WAL handles.
        // Older evaluation databases are evidence and are never migrated in place.
        if path.exists() && path.metadata()?.len() != 0 {
            use std::io::Read;
            let mut header = [0u8; 100];
            std::fs::File::open(&path)?.read_exact(&mut header)?;
            if &header[..16] != b"SQLite format 3\0"
                || u32::from_be_bytes(header[60..64].try_into().unwrap()) != 1
                || &header[68..72] != b"SAIU"
            {
                return Err(AiError::Invalid("Existing AI database has a different schema; preserve it and use a new data root".into()));
            }
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let store = Self {
            path,
            pacing_interval: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(
                super::DEFAULT_PACING_INTERVAL_MS,
            )),
            #[cfg(feature = "development-validation")]
            development: None,
            #[cfg(test)]
            clock: std::sync::Arc::new(std::sync::atomic::AtomicI64::new(TEST_NOW_MS)),
            // Dependency builds remain on real time until a test explicitly
            // freezes this store. Unit tests above retain their fixed epoch.
            #[cfg(all(not(test), feature = "test-support"))]
            clock: std::sync::Arc::new(std::sync::atomic::AtomicI64::new(i64::MIN)),
        };
        let mut conn = store.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("
            CREATE TABLE IF NOT EXISTS ai_jobs (
                id TEXT PRIMARY KEY, digest TEXT NOT NULL, plan_json TEXT NOT NULL,
                state TEXT NOT NULL DEFAULT 'prepared', created_at_ms INTEGER NOT NULL,
                quote_expires_at_ms INTEGER NOT NULL, approved_at_ms INTEGER, approval_json TEXT,
                provider TEXT NOT NULL CHECK(provider IN ('vertex','openai')),
                deleted_at_ms INTEGER);
            CREATE UNIQUE INDEX IF NOT EXISTS ai_jobs_prepared_digest ON ai_jobs(digest) WHERE state='prepared';
            CREATE INDEX IF NOT EXISTS ai_jobs_digest ON ai_jobs(digest);
            CREATE TABLE IF NOT EXISTS ai_requests (
                job_id TEXT NOT NULL REFERENCES ai_jobs(id), ordinal INTEGER NOT NULL,
                state TEXT NOT NULL DEFAULT 'pending', response_json TEXT, error_code TEXT,
                PRIMARY KEY(job_id,ordinal));
            CREATE TABLE IF NOT EXISTS ai_attempts (
                id TEXT PRIMARY KEY, job_id TEXT NOT NULL, ordinal INTEGER NOT NULL,
                state TEXT NOT NULL, created_at_ms INTEGER NOT NULL,
                dispatched_at_ms INTEGER, settled_at_ms INTEGER, usage_json TEXT, model_version TEXT,
                FOREIGN KEY(job_id,ordinal) REFERENCES ai_requests(job_id,ordinal));
            CREATE UNIQUE INDEX IF NOT EXISTS ai_one_outbound_request ON ai_attempts((1)) WHERE state='reserved';
            CREATE INDEX IF NOT EXISTS ai_job_attempts ON ai_attempts(job_id,dispatched_at_ms);
            CREATE INDEX IF NOT EXISTS ai_unknown_attempts ON ai_attempts(job_id) WHERE state='unknown';
            CREATE TABLE IF NOT EXISTS ai_audit (id INTEGER PRIMARY KEY, at_ms INTEGER NOT NULL, event TEXT NOT NULL, job_id TEXT, detail TEXT);
            CREATE TABLE IF NOT EXISTS ai_job_issues (id INTEGER PRIMARY KEY, job_id TEXT NOT NULL REFERENCES ai_jobs(id), data TEXT NOT NULL, active INTEGER NOT NULL DEFAULT 1);
            CREATE TABLE IF NOT EXISTS ai_local_applications (job_id TEXT PRIMARY KEY REFERENCES ai_jobs(id), job_digest TEXT NOT NULL, applied_at_ms INTEGER NOT NULL);
        ")?;
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS ai_jobs_provider ON ai_jobs(provider);
            CREATE TABLE IF NOT EXISTS ai_job_cleanup (
                job_id TEXT PRIMARY KEY REFERENCES ai_jobs(id), media_id TEXT NOT NULL,
                preparation_id TEXT, directory_name TEXT);
            CREATE TABLE IF NOT EXISTS ai_retired_preparations (
                id TEXT PRIMARY KEY, directory_name TEXT);",
        )?;
        transcript_evidence::initialize(&tx)?;
        super::retries::initialize(&tx)?;
        super::pacing::initialize(&tx)?;
        tx.execute_batch("PRAGMA application_id=0x53414955; PRAGMA user_version=1;")?;
        tx.commit()?;
        conn.execute_batch("PRAGMA journal_mode=WAL;")?;
        Ok(store)
    }

    pub(super) fn connect(&self) -> Result<Connection> {
        let conn = Connection::open(&self.path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;")?;
        Ok(conn)
    }
}
