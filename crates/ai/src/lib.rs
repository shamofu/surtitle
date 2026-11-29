//! Paid work passes through an immutable plan and durable SQLite reservation.
//! Credentials and HTTP clients stay in native Rust, never in a renderer.
mod chunks;
mod credentials;
mod discovery;
mod execution;
mod ledger;
mod models;
mod openai;
mod prepare;
mod text_blocks;
mod transcribe;
mod transcript_review;
mod vad;
mod vertex;

pub use chunks::*;
pub use credentials::{CredentialMetadata, CredentialVault, OpenAiCredentialMetadata};
pub use surtitle_core::AiProvider;
pub type ProviderService = VertexService;
pub use discovery::*;
pub use execution::*;
pub use ledger::*;
pub use models::*;
pub use prepare::*;
pub use text_blocks::*;
#[cfg(feature = "development-validation")]
pub use transcribe::reparse_validation_transcribe_evidence;
pub use transcript_review::*;
pub use vad::*;
#[cfg(feature = "test-support")]
pub use vertex::test_support;
pub use vertex::{
    ExecutionEvent, ExecutionObserver, ExecutionResult, ExecutionStage, VertexService,
};

use sha2::{Digest, Sha256};

#[derive(Debug, thiserror::Error)]
pub enum AiError {
    #[error("This execution belongs to an earlier approval")]
    Superseded,
    #[error("Another worker already owns this approved request")]
    WorkerBusy,
    #[error("Waiting to retry a rate-limited request at {0}")]
    RetryWaiting(i64),
    #[error("Waiting for the transcription dispatch interval until {0}")]
    PacingWaiting(i64),
    #[error("{0}")]
    Invalid(String),
    /// The provider response was received and its usage durably settled, but
    /// its output cannot be published. This never means a transport failure.
    #[error("Provider output was rejected: {0}")]
    OutputRejected(OutputFailureReason),
    #[error("Paid work is disabled until nonzero daily, monthly, and job limits are configured")]
    BudgetDisabled,
    #[error("This request exceeds the configured {0} budget")]
    BudgetExceeded(&'static str),
    #[error("Approval is missing, expired, or belongs to a different preparation")]
    ApprovalRequired,
    #[error(
        "A request is running or its outcome is unknown; resolve it before sending another request"
    )]
    InFlight,
    #[error("The provider capability has not been qualified: {0}")]
    Unqualified(String),
    #[error("The price catalog expired; update and review it before paid work")]
    PriceExpired,
    #[error("Credentials could not be read, validated, or unlocked")]
    Credentials,
    #[error("The request may have been billed; automatic retry is disabled")]
    UnknownOutcome,
    #[error("OpenAI credit or quota is exhausted; acknowledge the unresolved hold and approve a new request after funding the account")]
    CreditExhausted,
    #[error(
        "The provider rejected the request (HTTP {0}); inspect project, model availability, and permissions"
    )]
    Provider(u16),
    #[error("Prepared input changed; prepare and approve a new job")]
    PreparationChanged,
    #[error("{0}")]
    Database(#[from] rusqlite::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid data: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, AiError>;

pub fn sha256_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
