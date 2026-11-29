use crate::{
    models::parse_output, AiError, AiStore, CredentialVault, ParsedOutput, RequestTask,
    ReservedRequest, ResponseMode, Result,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{future::Future, sync::Arc, time::Duration};
use zeroize::Zeroizing;

const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
mod streaming;

/// Observable transport stages, never model reasoning or invented progress.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStage {
    Preparing,
    Sending,
    Thinking,
    Receiving,
    Validating,
    Settled,
    Rejected,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionEvent {
    pub job_id: String,
    pub approval_id: Option<String>,
    pub attempt_id: String,
    pub ordinal: u32,
    pub stage: ExecutionStage,
    /// Only non-thought model output. Native code projects JSON fields before UI display.
    pub text_delta: Option<String>,
    pub http_status: Option<u16>,
    pub rejection_reason: Option<crate::OutputFailureReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
}

pub type ExecutionObserver = Arc<dyn Fn(ExecutionEvent) + Send + Sync>;

#[derive(Default)]
struct ObserveMetrics {
    received_bytes: Option<usize>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    thought_tokens: Option<u64>,
    elapsed_ms: Option<u64>,
}

fn observe(
    observer: Option<&ExecutionObserver>,
    request: &ReservedRequest,
    stage: ExecutionStage,
    text_delta: Option<String>,
    http_status: Option<u16>,
) {
    observe_with_metrics(
        observer,
        request,
        stage,
        text_delta,
        http_status,
        None,
        ObserveMetrics::default(),
    );
}

fn observe_with_metrics(
    observer: Option<&ExecutionObserver>,
    request: &ReservedRequest,
    stage: ExecutionStage,
    text_delta: Option<String>,
    http_status: Option<u16>,
    rejection_reason: Option<crate::OutputFailureReason>,
    metrics: ObserveMetrics,
) {
    if let Some(observer) = observer {
        observer(ExecutionEvent {
            job_id: request.job_id.clone(),
            approval_id: request.approval_id.clone(),
            attempt_id: request.attempt_id.clone(),
            ordinal: request.ordinal,
            stage,
            text_delta,
            http_status,
            rejection_reason,
            received_bytes: metrics.received_bytes,
            input_tokens: metrics.input_tokens,
            output_tokens: metrics.output_tokens,
            thought_tokens: metrics.thought_tokens,
            elapsed_ms: metrics.elapsed_ms,
        });
    }
}

fn observe_rejected(
    observer: Option<&ExecutionObserver>,
    request: &ReservedRequest,
    reason: crate::OutputFailureReason,
    metrics: ObserveMetrics,
) {
    observe_with_metrics(
        observer,
        request,
        ExecutionStage::Rejected,
        None,
        None,
        Some(reason),
        metrics,
    );
}

#[cfg(feature = "test-support")]
pub mod test_support;

// These private seams keep fault injection out of the public API and renderer.
// Production always uses CredentialVault and the HTTPS-only, nonretrying client
// created below. Offline implementations exist only in tests or test-support.
trait Authorization: Send + Sync {
    fn access_token(
        &self,
        request: &ReservedRequest,
    ) -> impl Future<Output = Result<Zeroizing<String>>> + Send;
}

trait Transport: Send + Sync {
    type Response: ResponseBody + Send;
    fn send(
        &self,
        url: &str,
        token: &str,
        body: &Value,
    ) -> impl Future<Output = std::result::Result<Self::Response, ()>> + Send;
}

trait ResponseBody {
    fn status(&self) -> u16;
    fn retry_after(&self) -> Option<&str> {
        None
    }
    fn chunk(&mut self) -> impl Future<Output = std::result::Result<Option<Vec<u8>>, ()>> + Send;
}

impl Authorization for CredentialVault {
    async fn access_token(&self, request: &ReservedRequest) -> Result<Zeroizing<String>> {
        if request.execution.provider == crate::AiProvider::Openai {
            if request.project_id != "openai" {
                return Err(AiError::Credentials);
            }
            return self.load_openai_key(&request.credential_id);
        }
        self.google_access_token(&request.credential_id, Some(&request.project_id))
            .await
    }
}

impl Transport for reqwest::Client {
    type Response = reqwest::Response;

    async fn send(
        &self,
        url: &str,
        token: &str,
        body: &Value,
    ) -> std::result::Result<Self::Response, ()> {
        self.execute(build_provider_request(self, url, token, body)?)
            .await
            .map_err(|_| ())
    }
}

fn build_provider_request(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    body: &Value,
) -> std::result::Result<reqwest::Request, ()> {
    let request = client.post(url).bearer_auth(token);
    let request = if url == "https://api.openai.com/v1/audio/transcriptions" {
        use base64::Engine;
        if body.get("language").is_some() && body.get("languages").is_some() {
            return Err(());
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(
                body.pointer("/file/data")
                    .and_then(Value::as_str)
                    .ok_or(())?,
            )
            .map_err(|_| ())?;
        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name("prepared.flac")
            .mime_str("audio/flac")
            .map_err(|_| ())?;
        let mut form = reqwest::multipart::Form::new()
            .part("file", part)
            .text("model", body["model"].as_str().ok_or(())?.to_owned())
            .text("response_format", "json");
        if let Some(language) = body.get("language").and_then(Value::as_str) {
            form = form.text("language", language.to_owned());
        }
        if let Some(languages) = body.get("languages") {
            let languages = languages.as_array().ok_or(())?;
            if languages.is_empty() {
                return Err(());
            }
            for language in languages {
                form = form.text("languages[]", language.as_str().ok_or(())?.to_owned());
            }
        }
        if let Some(chunking) = body.get("chunking_strategy").and_then(Value::as_str) {
            form = form.text("chunking_strategy", chunking.to_owned());
        }
        if let Some(prompt) = body.get("prompt") {
            form = form.text("prompt", prompt.as_str().ok_or(())?.to_owned());
        }
        request.multipart(form)
    } else {
        request.json(body)
    };
    request.build().map_err(|_| ())
}

impl ResponseBody for reqwest::Response {
    fn status(&self) -> u16 {
        reqwest::Response::status(self).as_u16()
    }

    fn retry_after(&self) -> Option<&str> {
        self.headers()
            .get(reqwest::header::RETRY_AFTER)
            .filter(|value| value.as_bytes().len() <= 128)
            .and_then(|value| value.to_str().ok())
    }

    async fn chunk(&mut self) -> std::result::Result<Option<Vec<u8>>, ()> {
        reqwest::Response::chunk(self)
            .await
            .map(|chunk| chunk.map(|bytes| bytes.to_vec()))
            .map_err(|_| ())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionResult {
    pub job_id: String,
    pub ordinal: u32,
    pub attempt_id: String,
    pub charged_microusd: Option<u64>,
    pub output: ParsedOutput,
}

#[derive(Clone)]
pub struct VertexService {
    store: AiStore,
    vault: CredentialVault,
    client: reqwest::Client,
    observer: Option<ExecutionObserver>,
}

impl VertexService {
    pub fn new(store: AiStore, vault: CredentialVault) -> Result<Self> {
        let client = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(300))
            .tcp_keepalive(Duration::from_secs(30))
            .pool_idle_timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| AiError::Invalid("Unable to initialize provider HTTPS client".into()))?;
        Ok(Self {
            store,
            vault,
            client,
            observer: None,
        })
    }

    pub fn with_observer(mut self, observer: ExecutionObserver) -> Self {
        self.observer = Some(observer);
        self
    }

    /// The sole paid network entrypoint. No ambient credentials, automatic retry,
    /// automatic model fallback, or implicit preparation/approval is performed.
    pub async fn execute_next(&self, job_id: &str) -> Result<Option<ExecutionResult>> {
        self.execute_next_with_guard(job_id, || Ok(())).await
    }

    /// Check native source/settings state after preflight, immediately before the
    /// paid HTTP send. A guard failure releases the unsent reservation only.
    pub async fn execute_next_with_guard(
        &self,
        job_id: &str,
        before_send: impl FnMut() -> Result<()>,
    ) -> Result<Option<ExecutionResult>> {
        execute_observed_with_io(
            &self.store,
            &self.vault,
            &self.client,
            job_id,
            None,
            before_send,
            self.observer.as_ref(),
        )
        .await
    }

    /// Native workers bind every reservation to the approval that started them.
    pub async fn execute_next_scoped_with_guard(
        &self,
        job_id: &str,
        approval_id: &str,
        before_send: impl FnMut() -> Result<()>,
    ) -> Result<Option<ExecutionResult>> {
        execute_observed_with_io(
            &self.store,
            &self.vault,
            &self.client,
            job_id,
            Some(approval_id),
            before_send,
            self.observer.as_ref(),
        )
        .await
    }
}

/// Every transport, including the offline fault harness, uses the same durable
/// reserve, preflight, dispatch validation, bounded parse, and settlement path.
#[cfg(any(test, feature = "test-support"))]
async fn execute_with_io(
    store: &AiStore,
    auth: &impl Authorization,
    transport: &impl Transport,
    job_id: &str,
    before_send: impl FnMut() -> Result<()>,
) -> Result<Option<ExecutionResult>> {
    execute_scoped_with_io(store, auth, transport, job_id, None, before_send).await
}

#[cfg(any(test, feature = "test-support"))]
async fn execute_scoped_with_io(
    store: &AiStore,
    auth: &impl Authorization,
    transport: &impl Transport,
    job_id: &str,
    approval_id: Option<&str>,
    before_send: impl FnMut() -> Result<()>,
) -> Result<Option<ExecutionResult>> {
    execute_observed_with_io(
        store,
        auth,
        transport,
        job_id,
        approval_id,
        before_send,
        None,
    )
    .await
}

async fn execute_observed_with_io(
    store: &AiStore,
    auth: &impl Authorization,
    transport: &impl Transport,
    job_id: &str,
    approval_id: Option<&str>,
    mut before_send: impl FnMut() -> Result<()>,
    observer: Option<&ExecutionObserver>,
) -> Result<Option<ExecutionResult>> {
    let reserved = match approval_id {
        Some(id) => store.reserve_next_scoped(job_id, id)?,
        None => store.reserve_next(job_id)?,
    };
    let Some(reservation) = reserved else {
        return Ok(None);
    };
    observe(
        observer,
        &reservation,
        ExecutionStage::Preparing,
        None,
        None,
    );
    if reservation.execution.response_mode == ResponseMode::StreamGenerateContent
        && !matches!(
            reservation.task,
            RequestTask::Vocabulary { .. }
                | RequestTask::Explanation { .. }
                | RequestTask::Translation { .. }
                | RequestTask::AudioTranscription { .. }
        )
    {
        store.release_unsent(&reservation.attempt_id, "unsupported_stream_task")?;
        return Err(AiError::Invalid(
            "This transcription adapter requires the synchronous API".into(),
        ));
    }
    // Validate and load immutable local input before requesting an OAuth token.
    let prepared = prepare_authenticated(auth, &reservation).await;
    check_current_reservation(store, &reservation)?;
    let (body, token) = match prepared {
        Ok(v) => v,
        Err(error) => {
            store.release_unsent(&reservation.attempt_id, "preflight_failed")?;
            return Err(error);
        }
    };
    // Authentication may take time, and the guard may observe a cancellation.
    // Recheck the exact reservation, current limits, and approval immediately
    // before handing the request to the transport.
    loop {
        check_current_reservation(store, &reservation)?;
        if let Err(error) = before_send() {
            store.release_unsent(&reservation.attempt_id, "source_changed_before_send")?;
            return Err(error);
        }
        match store.validate_dispatch(&reservation) {
            Ok(()) => break,
            Err(AiError::PacingWaiting(_)) => {
                // Keep this unsent reservation; waiting is neither a failed
                // attempt nor a reason to consume another retry. The guard and
                // approval are checked again after every cancellable wait.
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Err(error) => {
                store.release_unsent(&reservation.attempt_id, "dispatch_validation_failed")?;
                return Err(error);
            }
        }
    }
    let url = reservation.execution.endpoint(&reservation.project_id)?;
    let started_at = std::time::Instant::now();
    observe(observer, &reservation, ExecutionStage::Sending, None, None);
    let response = transport.send(&url, &token, &body).await;
    drop(token);
    check_current_reservation(store, &reservation)?;
    let mut response = match response {
        Ok(r) => r,
        Err(_) => {
            store.mark_unknown(&reservation.attempt_id)?;
            observe(observer, &reservation, ExecutionStage::Unknown, None, None);
            return Err(AiError::UnknownOutcome);
        }
    };
    observe(
        observer,
        &reservation,
        ExecutionStage::Receiving,
        None,
        Some(response.status()),
    );
    if !(200..300).contains(&response.status()) {
        let status = response.status();
        let retry_after = response
            .retry_after()
            .filter(|value| value.len() <= 128)
            .map(str::to_owned);
        if reservation.execution.provider == crate::AiProvider::Openai {
            let mut error_bytes = Vec::new();
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) if chunk.len() <= 64 * 1024 - error_bytes.len() => {
                        error_bytes.extend_from_slice(&chunk)
                    }
                    Ok(None) => break,
                    _ => {
                        store.mark_unknown(&reservation.attempt_id)?;
                        return Err(AiError::UnknownOutcome);
                    }
                }
            }
            if crate::openai::quota_exhausted(&error_bytes) {
                store.mark_unknown(&reservation.attempt_id)?;
                observe(
                    observer,
                    &reservation,
                    ExecutionStage::Unknown,
                    None,
                    Some(status),
                );
                return Err(AiError::CreditExhausted);
            }
        }
        if status == 429 {
            let retry = store.handle_429(&reservation, retry_after.as_deref())?;
            if retry.state == "waiting" {
                let next = retry
                    .next_retry_at
                    .as_deref()
                    .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
                    .ok_or(AiError::UnknownOutcome)?;
                return Err(AiError::RetryWaiting(next.timestamp_millis()));
            }
            return Err(AiError::Provider(status));
        }
        if matches!(status, 400 | 401 | 403 | 404 | 409 | 422) {
            store.release_rejected_http(&reservation.attempt_id, status)?;
            observe(
                observer,
                &reservation,
                ExecutionStage::Rejected,
                None,
                Some(status),
            );
            return Err(AiError::Provider(status));
        }
        // Retain the reservation for ambiguous 3xx/5xx/other HTTP responses where
        // the client cannot prove whether paid token generation occurred.
        store.mark_unknown(&reservation.attempt_id)?;
        observe(
            observer,
            &reservation,
            ExecutionStage::Unknown,
            None,
            Some(status),
        );
        return Err(AiError::Provider(status));
    }
    // Bound memory even if a provider response violates the requested token cap.
    let mut bytes = Vec::new();
    let mut stream = (reservation.execution.response_mode == ResponseMode::StreamGenerateContent)
        .then(streaming::StreamResponse::default);
    let mut openai_stream = (reservation.execution.response_mode == ResponseMode::StreamResponses)
        .then(crate::openai::ResponseStream::default);
    let mut received_bytes = 0usize;
    loop {
        let chunk = response.chunk().await;
        check_current_reservation(store, &reservation)?;
        match chunk {
            Ok(Some(chunk)) if chunk.len() <= MAX_RESPONSE_BYTES - received_bytes => {
                received_bytes += chunk.len();
                let elapsed_ms = started_at.elapsed().as_millis().min(u64::MAX as u128) as u64;
                if let Some(stream) = &mut openai_stream {
                    match stream.push(&chunk) {
                        Ok(pushed) => {
                            if pushed.saw_thought && pushed.deltas.is_empty() {
                                observe_with_metrics(
                                    observer,
                                    &reservation,
                                    ExecutionStage::Thinking,
                                    None,
                                    None,
                                    None,
                                    ObserveMetrics {
                                        received_bytes: Some(received_bytes),
                                        elapsed_ms: Some(elapsed_ms),
                                        ..Default::default()
                                    },
                                );
                            }
                            for text in pushed.deltas {
                                observe_with_metrics(
                                    observer,
                                    &reservation,
                                    ExecutionStage::Receiving,
                                    Some(text),
                                    None,
                                    None,
                                    ObserveMetrics {
                                        received_bytes: Some(received_bytes),
                                        elapsed_ms: Some(elapsed_ms),
                                        ..Default::default()
                                    },
                                );
                            }
                        }
                        Err(()) => {
                            store.mark_unknown(&reservation.attempt_id)?;
                            observe(observer, &reservation, ExecutionStage::Unknown, None, None);
                            return Err(AiError::UnknownOutcome);
                        }
                    }
                } else if let Some(stream) = &mut stream {
                    match stream.push(&chunk) {
                        Ok(pushed) => {
                            if pushed.saw_thought && pushed.deltas.is_empty() {
                                observe_with_metrics(
                                    observer,
                                    &reservation,
                                    ExecutionStage::Thinking,
                                    None,
                                    None,
                                    None,
                                    ObserveMetrics {
                                        received_bytes: Some(received_bytes),
                                        elapsed_ms: Some(elapsed_ms),
                                        ..Default::default()
                                    },
                                );
                            }
                            for text in pushed.deltas {
                                observe_with_metrics(
                                    observer,
                                    &reservation,
                                    ExecutionStage::Receiving,
                                    Some(text),
                                    None,
                                    None,
                                    ObserveMetrics {
                                        received_bytes: Some(received_bytes),
                                        elapsed_ms: Some(elapsed_ms),
                                        ..Default::default()
                                    },
                                );
                            }
                        }
                        Err(()) => {
                            store.mark_unknown(&reservation.attempt_id)?;
                            observe(observer, &reservation, ExecutionStage::Unknown, None, None);
                            return Err(AiError::UnknownOutcome);
                        }
                    }
                } else {
                    bytes.extend_from_slice(&chunk);
                }
            }
            Ok(None) => break,
            _ => {
                store.mark_unknown(&reservation.attempt_id)?;
                observe(observer, &reservation, ExecutionStage::Unknown, None, None);
                return Err(AiError::UnknownOutcome);
            }
        }
    }
    let decoded = if let Some(stream) = openai_stream {
        stream.finish()
    } else {
        match stream {
            Some(stream) => stream.finish(),
            None => serde_json::from_slice(&bytes).map_err(|_| ()),
        }
    };
    let decoded = if reservation.execution.provider == crate::AiProvider::Openai {
        decoded.and_then(|raw| {
            crate::openai::normalize_response(
                &raw,
                reservation
                    .task
                    .audio_attachment()
                    .map(|audio| audio.duration_ms.div_ceil(1000)),
            )
            .map_err(|_| ())
        })
    } else {
        decoded
    };
    let value: Value = match decoded {
        Ok(v) => v,
        Err(_) => {
            // Malformed JSON has no safe text fields to retain. Persist a fixed
            // rejection state without copying its bytes or parser diagnostics.
            let _ = store.record_transcript_rejection(
                &reservation,
                crate::TranscriptResultReason::InvalidStructure,
            );
            store.mark_unknown(&reservation.attempt_id)?;
            observe(observer, &reservation, ExecutionStage::Unknown, None, None);
            return Err(AiError::UnknownOutcome);
        }
    };
    observe(
        observer,
        &reservation,
        ExecutionStage::Validating,
        None,
        None,
    );
    // Evidence is durable before settlement. A persistence failure retains the
    // reservation and never exposes an adoptable result or triggers a resend.
    if store
        .record_transcript_evidence(&reservation, &value)
        .is_err()
    {
        store.mark_unknown(&reservation.attempt_id)?;
        return Err(AiError::UnknownOutcome);
    }
    store.record_model_version(
        reservation.execution.provider,
        &reservation.attempt_id,
        value.get("modelVersion").and_then(Value::as_str),
    )?;
    #[cfg(feature = "development-validation")]
    if store
        .record_validation_evidence(&reservation, &value)
        .is_err()
    {
        store.mark_unknown(&reservation.attempt_id)?;
        return Err(AiError::UnknownOutcome);
    }
    let usage = match value.get("usageMetadata") {
        Some(v) => v,
        None => {
            store.mark_unknown(&reservation.attempt_id)?;
            return Err(AiError::UnknownOutcome);
        }
    };
    let (input_tokens, output_tokens) = match usage_counts(usage) {
        Ok(n) => n,
        Err(_) => {
            store.mark_unknown_usage(&reservation.attempt_id, &sanitized_usage(usage))?;
            return Err(AiError::UnknownOutcome);
        }
    };
    let actual = match reservation
        .execution
        .price
        .as_ref()
        .map(|price| {
            if reservation.execution.provider == crate::AiProvider::Openai
                && reservation.task.audio_attachment().is_some()
            {
                usage
                    .get("audioDurationMillis")
                    .and_then(Value::as_u64)
                    .ok_or(AiError::UnknownOutcome)
                    .and_then(|duration| price.audio_cost(duration))
            } else {
                price.cost(input_tokens, output_tokens)
            }
        })
        .transpose()
    {
        Ok(cost) => cost,
        Err(_) => {
            store.mark_unknown_usage(&reservation.attempt_id, &sanitized_usage(usage))?;
            return Err(AiError::UnknownOutcome);
        }
    };
    let usage = &sanitized_usage(usage);
    let text_task = matches!(
        reservation.task,
        RequestTask::Vocabulary { .. }
            | RequestTask::Explanation { .. }
            | RequestTask::Translation { .. }
    );
    let thought_tokens = usage.get("thoughtsTokenCount").and_then(Value::as_u64);
    let final_metrics = || ObserveMetrics {
        received_bytes: Some(received_bytes),
        input_tokens: Some(input_tokens),
        output_tokens: Some(output_tokens),
        thought_tokens,
        elapsed_ms: Some(started_at.elapsed().as_millis().min(u64::MAX as u128) as u64),
    };
    let parsed = if text_task {
        parse_text_response(&reservation.task, &value)
    } else {
        parse_response(&reservation.task, &value)
            .map_err(|_| crate::OutputFailureReason::InvalidFields)
    };
    match parsed {
        Ok(output) => {
            match actual {
                Some(cost) => {
                    store.settle(&reservation.attempt_id, cost, usage, Some(&output), None)?
                }
                None => {
                    store.settle_unpriced(&reservation.attempt_id, usage, Some(&output), None)?
                }
            }
            if output_tokens > reservation.execution.max_output_tokens as u64 {
                let reason =
                    "Provider exceeded approved output setting; response retained, no further send";
                if let Some(approval) = &reservation.approval_id {
                    store.require_review_scoped(job_id, approval, reason)?;
                } else {
                    store.require_review(job_id, reason)?;
                }
                return Err(AiError::Invalid(
                    "Provider exceeded the approved output setting; inspect the saved result"
                        .into(),
                ));
            }
            observe_with_metrics(
                observer,
                &reservation,
                ExecutionStage::Settled,
                None,
                None,
                None,
                final_metrics(),
            );
            Ok(Some(ExecutionResult {
                job_id: job_id.into(),
                ordinal: reservation.ordinal,
                attempt_id: reservation.attempt_id,
                charged_microusd: actual,
                output,
            }))
        }
        Err(reason) => {
            if text_task {
                store.settle_rejected(&reservation, actual, usage, reason)?;
                observe_rejected(observer, &reservation, reason, final_metrics());
                if output_tokens > reservation.execution.max_output_tokens as u64
                    || actual
                        .zip(reservation.reserved_microusd)
                        .is_some_and(|(cost, reserved)| cost > reserved)
                {
                    return Err(AiError::Invalid(
                        "Provider exceeded the approved output or cost limit; review the settled request"
                            .into(),
                    ));
                }
                return Err(AiError::OutputRejected(reason));
            }
            match actual {
                Some(cost) => store.settle(
                    &reservation.attempt_id,
                    cost,
                    usage,
                    None,
                    Some("output_requires_review"),
                )?,
                None => store.settle_unpriced(
                    &reservation.attempt_id,
                    usage,
                    None,
                    Some("output_requires_review"),
                )?,
            }
            observe(observer, &reservation, ExecutionStage::Rejected, None, None);
            // Deserializers may embed provider-controlled strings in their
            // diagnostics. The renderer gets a static message, never raw
            // response content, transport diagnostics, or credential details.
            Err(AiError::Invalid(
                    "Provider output failed validation and requires review; no automatic retry was made"
                        .into(),
                ))
        }
    }
}

fn check_current_reservation(store: &AiStore, reservation: &ReservedRequest) -> Result<()> {
    if let Some(approval) = &reservation.approval_id {
        if !store.approval_is_current(&reservation.job_id, approval)? {
            return Err(AiError::Superseded);
        }
    }
    Ok(())
}

async fn prepare_authenticated(
    auth: &impl Authorization,
    reservation: &ReservedRequest,
) -> Result<(Value, Zeroizing<String>)> {
    let body = prepare_body(reservation)?;
    let token = auth.access_token(reservation).await?;
    Ok((body, token))
}

fn prepare_body(r: &ReservedRequest) -> Result<Value> {
    r.task
        .validate_with_execution(&r.execution)
        .map_err(|_| AiError::PreparationChanged)?;
    let audio = r
        .task
        .audio_attachment()
        .map(|audio| audio.verified_bytes_with_limits(r.execution.audio_limits()))
        .transpose()?;
    let mut body = r.body_snapshot.clone();
    if let Some(bytes) = audio {
        use base64::Engine;
        let pointer = if r.execution.provider == crate::AiProvider::Openai {
            "/file/data"
        } else {
            "/contents/0/parts/0/inlineData/data"
        };
        let data = body
            .pointer_mut(pointer)
            .ok_or(AiError::PreparationChanged)?;
        *data = base64::engine::general_purpose::STANDARD
            .encode(bytes)
            .into();
    }
    if let Some(policy) = r.execution.vertex_audio_policy {
        policy.validate_request_size(serde_json::to_vec(&body)?.len() as u64)?;
    }
    Ok(body)
}

pub(crate) fn usage_counts(usage: &Value) -> Result<(u64, u64)> {
    let input = usage
        .get("promptTokenCount")
        .and_then(Value::as_u64)
        .ok_or(AiError::UnknownOutcome)?;
    let output = match usage.get("candidatesTokenCount") {
        Some(value) => value.as_u64().ok_or(AiError::UnknownOutcome)?,
        None if verified_zero_output(usage) => 0,
        None => return Err(AiError::UnknownOutcome),
    };
    let thoughts = match usage.get("thoughtsTokenCount") {
        None => 0,
        Some(value) => value.as_u64().ok_or(AiError::UnknownOutcome)?,
    };
    let output = output
        .checked_add(thoughts)
        .ok_or(AiError::UnknownOutcome)?;
    Ok((input, output))
}

pub(crate) fn sanitized_usage(usage: &Value) -> Value {
    let mut result = serde_json::Map::new();
    for name in [
        "promptTokenCount",
        "candidatesTokenCount",
        "thoughtsTokenCount",
        "totalTokenCount",
        "cachedContentTokenCount",
        "toolUsePromptTokenCount",
        "audioDurationMillis",
        "audioSubmittedSeconds",
    ] {
        if let Some(n) = usage.get(name).and_then(Value::as_u64) {
            result.insert(name.into(), n.into());
        }
    }
    Value::Object(result)
}

#[cfg(test)]
fn usage_cost(model: &str, usage: &Value) -> Result<u64> {
    let (input, output) = usage_counts(usage)?;
    let (ir, or) = match model {
        crate::TRANSCRIBE_MODEL => (2_000_000, 12_000_000),
        _ => (300_000, 2_500_000),
    };
    crate::execution::checked_cost(input, output, ir, or)
}

/// ProtoJSON can omit zero counters. Infer zero only when the independently
/// reported total equals the input count and every other output/tool counter is
/// absent or explicitly zero. Missing or malformed usage still retains the hold.
/// Vertex's total is prompt + candidates + tool-use prompt + thoughts.
fn verified_zero_output(usage: &Value) -> bool {
    let Some(input) = usage.get("promptTokenCount").and_then(Value::as_u64) else {
        return false;
    };
    usage.get("totalTokenCount").and_then(Value::as_u64) == Some(input)
        && [
            "candidatesTokenCount",
            "thoughtsTokenCount",
            "toolUsePromptTokenCount",
        ]
        .iter()
        .all(|key| match usage.get(*key) {
            None => true,
            Some(value) => value.as_u64() == Some(0),
        })
}

fn empty_candidate_content(candidate: &Value) -> bool {
    let Some(content) = candidate.get("content") else {
        return true;
    };
    let Some(content) = content.as_object() else {
        return false;
    };
    if content
        .keys()
        .any(|key| !["role", "parts"].contains(&key.as_str()))
        || content
            .get("role")
            .is_some_and(|role| role.as_str() != Some("model"))
    {
        return false;
    }
    match content.get("parts") {
        None => true,
        Some(parts) => parts.as_array().is_some_and(|parts| {
            parts.iter().all(|part| {
                part.as_object().is_some_and(|fields| {
                    fields.len() == 1 && fields.get("text").and_then(Value::as_str) == Some("")
                })
            })
        }),
    }
}

pub(crate) fn parse_response(task: &RequestTask, response: &Value) -> Result<ParsedOutput> {
    let candidates = response
        .get("candidates")
        .and_then(Value::as_array)
        .ok_or_else(|| AiError::Invalid("Provider returned no candidates".into()))?;
    if candidates.len() != 1 {
        return Err(AiError::Invalid(
            "Expected exactly one response candidate".into(),
        ));
    }
    let candidate = &candidates[0];
    if candidate.get("finishReason").and_then(Value::as_str) != Some("STOP") {
        return Err(AiError::Invalid(
            "Provider response was blocked, truncated, or incomplete; no automatic retry was made"
                .into(),
        ));
    }
    #[cfg(feature = "development-validation")]
    if matches!(task, RequestTask::TranscribeDiagnostic { .. })
        && verified_zero_output(&response["usageMetadata"])
        && empty_candidate_content(candidate)
    {
        return Ok(ParsedOutput::UntimedTranscript {
            text: String::new(),
        });
    }
    // Synchronous Transcribe returns no content for silence. Accept that only
    // with STOP and independently consistent zero-output usage; never treat a
    // missing transcription with nonzero/unknown usage as an empty subtitle set.
    if matches!(
        task,
        RequestTask::TranscribePreview { .. } | RequestTask::AudioTranscription { .. }
    ) && verified_zero_output(&response["usageMetadata"])
        && empty_candidate_content(candidate)
    {
        return Ok(ParsedOutput::Transcript { cues: Vec::new() });
    }
    let parts = candidate
        .pointer("/content/parts")
        .and_then(Value::as_array)
        .ok_or_else(|| AiError::Invalid("Provider response has no content".into()))?;
    #[cfg(feature = "development-validation")]
    if matches!(task, RequestTask::TranscribeDiagnostic { .. }) {
        return crate::transcribe::parse_untimed_transcribe_parts(parts);
    }
    if let RequestTask::TranscribePreview { audio, .. } = task {
        return crate::transcribe::parse_transcribe_parts(audio, parts);
    }
    if let RequestTask::AudioTranscription { audio, .. } = task {
        if parts.iter().any(|p| p.get("audioTranscription").is_some()) {
            return crate::transcribe::parse_transcribe_parts(audio, parts);
        }
    }
    let text = parts
        .iter()
        .filter(|p| p.get("thought").and_then(Value::as_bool) != Some(true))
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect::<String>();
    parse_output(task, &text)
}

fn parse_text_response(
    task: &RequestTask,
    response: &Value,
) -> std::result::Result<ParsedOutput, crate::OutputFailureReason> {
    use crate::OutputFailureReason as Reason;
    if response.pointer("/promptFeedback/blockReason").is_some() {
        return Err(Reason::Blocked);
    }
    let candidates = response
        .get("candidates")
        .and_then(Value::as_array)
        .ok_or(Reason::InvalidFields)?;
    if candidates.len() != 1 {
        return Err(Reason::InvalidFields);
    }
    let candidate = &candidates[0];
    match candidate.get("finishReason").and_then(Value::as_str) {
        Some("STOP") => {}
        Some("MAX_TOKENS" | "CONTINUATION") => return Err(Reason::OutputLimit),
        Some(
            "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" | "IMAGE_SAFETY",
        ) => return Err(Reason::Blocked),
        _ => return Err(Reason::Incomplete),
    }
    let parts = candidate
        .pointer("/content/parts")
        .and_then(Value::as_array)
        .ok_or(Reason::InvalidFields)?;
    let mut text = String::new();
    for part in parts {
        match part.get("thought") {
            Some(Value::Bool(true)) => continue,
            None | Some(Value::Bool(false)) => {}
            _ => return Err(Reason::InvalidFields),
        }
        if let Some(value) = part.get("text") {
            text.push_str(value.as_str().ok_or(Reason::InvalidFields)?);
        }
    }
    crate::models::parse_text_output(task, &text)
}

#[cfg(test)]
mod fault_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn billing_includes_hidden_thinking() {
        let u = serde_json::json!({"promptTokenCount":1000,"candidatesTokenCount":1000,"thoughtsTokenCount":1000});
        assert_eq!(usage_cost(crate::VOCABULARY_MODEL, &u).unwrap(), 5300);
    }
    #[test]
    fn absent_usage_is_not_zero() {
        assert!(usage_cost(crate::VOCABULARY_MODEL, &serde_json::json!({})).is_err());
    }

    #[test]
    fn omitted_zero_output_requires_consistent_total_and_all_other_counters() {
        let empty = serde_json::json!({"promptTokenCount":52,"totalTokenCount":52});
        assert_eq!(usage_cost(crate::TRANSCRIBE_MODEL, &empty).unwrap(), 104);
        for invalid in [
            serde_json::json!({"promptTokenCount":52}),
            serde_json::json!({"totalTokenCount":52}),
            serde_json::json!({"promptTokenCount":52,"totalTokenCount":53}),
            serde_json::json!({"promptTokenCount":52,"totalTokenCount":52,"candidatesTokenCount":null}),
            serde_json::json!({"promptTokenCount":52,"totalTokenCount":52,"thoughtsTokenCount":1}),
            serde_json::json!({"promptTokenCount":52,"totalTokenCount":52,"toolUsePromptTokenCount":1}),
            serde_json::json!({"promptTokenCount":52,"totalTokenCount":52,"thoughtsTokenCount":-1}),
            serde_json::json!({"promptTokenCount":52,"totalTokenCount":52,"toolUsePromptTokenCount":0.5}),
        ] {
            assert!(!verified_zero_output(&invalid), "{invalid}");
            assert!(
                usage_cost(crate::TRANSCRIBE_MODEL, &invalid).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn silent_transcribe_requires_stop_zero_usage_and_no_substantive_content() {
        let audio = crate::AudioAttachment {
            path: "unused.wav".into(),
            sha256: crate::sha256_bytes(b"silence"),
            byte_len: 64044,
            mime_type: "audio/wav".into(),
            source_start_ms: 0,
            duration_ms: 2000,
        };
        let raw = serde_json::json!({"candidates":[{"finishReason":"STOP","content":{"role":"model"}}],"usageMetadata":{"promptTokenCount":52,"totalTokenCount":52}});
        for task in [
            RequestTask::TranscribePreview {
                language: "en-US".into(),
                audio: audio.clone(),
            },
            RequestTask::AudioTranscription {
                language: "en-US".into(),
                audio,
            },
        ] {
            for content in [
                None,
                Some(serde_json::json!({})),
                Some(serde_json::json!({"role":"model","parts":[]})),
                Some(serde_json::json!({"parts":[{"text":""}]})),
            ] {
                let mut response = raw.clone();
                if let Some(content) = content {
                    response["candidates"][0]["content"] = content;
                } else {
                    response["candidates"][0]
                        .as_object_mut()
                        .unwrap()
                        .remove("content");
                }
                assert!(
                    matches!(parse_response(&task, &response).unwrap(), ParsedOutput::Transcript { cues } if cues.is_empty())
                );
            }
            for content in [
                serde_json::json!({"parts":[{"text":"speech without timing"}]}),
                serde_json::json!({"parts":[{"functionCall":{"name":"untrusted"}}]}),
                serde_json::json!({"parts":null}),
                serde_json::json!(null),
            ] {
                let mut response = raw.clone();
                response["candidates"][0]["content"] = content;
                assert!(parse_response(&task, &response).is_err());
            }
            let mut incomplete = raw.clone();
            incomplete["candidates"][0]["finishReason"] = serde_json::json!("MAX_TOKENS");
            assert!(parse_response(&task, &incomplete).is_err());
            let mut uncertain = raw.clone();
            uncertain["usageMetadata"]["totalTokenCount"] = serde_json::json!(53);
            assert!(parse_response(&task, &uncertain).is_err());
        }
    }

    #[test]
    fn changed_prepared_audio_fails_before_sending() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("clip.flac");
        std::fs::write(&path, b"original").unwrap();
        let audio = crate::AudioAttachment::from_file(path.clone(), 0, 1000).unwrap();
        std::fs::write(path, b"modified").unwrap();
        assert!(matches!(
            audio.verified_bytes(),
            Err(AiError::PreparationChanged)
        ));
    }
    #[test]
    fn source_refs_are_validated() {
        let task = RequestTask::Vocabulary {
            learning_language: "en".into(),
            explanation_language: "ja".into(),
            proficiency: None,
            context_cues: vec![],
            cues: vec![crate::SourceCue {
                id: "known".into(),
                start_ms: 0,
                end_ms: 1000,
                text: "word".into(),
            }],
            max_items: 2,
        };
        let raw = serde_json::json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"text":"{\"items\":[{\"term\":\"x\",\"meaning\":\"y\",\"explanation\":\"\",\"example\":\"\",\"sourceCueIds\":[\"invented\"]}]}"}]}}]});
        assert!(parse_response(&task, &raw).is_err());
    }
    #[test]
    fn truncated_json_is_not_accepted() {
        let task = RequestTask::Vocabulary {
            learning_language: "en".into(),
            explanation_language: "ja".into(),
            proficiency: None,
            cues: vec![],
            context_cues: vec![],
            max_items: 1,
        };
        let raw = serde_json::json!({"candidates":[{"finishReason":"MAX_TOKENS","content":{"parts":[{"text":"{\"items\":[]}"}]}}]});
        assert!(parse_response(&task, &raw).is_err());
        let cont = serde_json::json!({"candidates":[{"finishReason":"CONTINUATION","content":{"parts":[{"text":"{\"items\":[]}"}]}}]});
        assert!(parse_response(&task, &cont).is_err());
    }
}
