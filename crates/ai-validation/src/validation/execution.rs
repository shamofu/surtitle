//! Explicit send approval, dispatch, and manual recovery.
use super::arguments::Arguments;
use super::context::{Context, Manifest, manifest_path, read_manifest};
use super::{Result, ai_error, campaigns, ensure_windows};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Instant,
};
use surtitle_ai::{AiError, ExecutionEvent, ExecutionStage, ValidationApproval, VertexService};

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct TransportObservation {
    text_chunks: usize,
    text_bytes: usize,
    first_text_ms: Option<u128>,
    last_text_ms: Option<u128>,
    settled_ms: Option<u128>,
}
impl TransportObservation {
    fn observe(&mut self, event: &ExecutionEvent, elapsed_ms: u128) {
        if let Some(text) = &event.text_delta {
            self.text_chunks += 1;
            self.text_bytes += text.len();
            self.first_text_ms.get_or_insert(elapsed_ms);
            self.last_text_ms = Some(elapsed_ms);
        }
        if matches!(
            event.stage,
            ExecutionStage::Settled | ExecutionStage::Rejected
        ) {
            self.settled_ms = Some(elapsed_ms);
        }
    }
}

pub(super) async fn execute(root: &Path, mut args: Arguments) -> Result<Value> {
    let id = args.string("--job-id")?;
    let digest = args.string("--digest")?;
    let approved = args.take("--approve-send").is_some();
    let unqualified = args.take("--acknowledge-unqualified").is_some();
    if !approved || !unqualified {
        return Err("Review this request and explicitly approve its dispatch".into());
    }
    let retry = args.take("--retry").is_some();
    let campaign = campaigns::run_scope(&mut args, retry)?;
    args.finish()?;
    ensure_windows()?;
    let context = Context::open(root)?;
    let manifest = context.manifest(&id)?;
    let quote = context.store.quote(&id).map_err(ai_error)?;
    validate_approval(&manifest, &quote, &digest, retry)?;
    let approval = ValidationApproval {
        plan_digest: digest.clone(),
        model: manifest.prepared.execution.model_id.clone(),
        max_requests: 1,
        expires_at_ms: chrono::Utc::now().timestamp_millis() + 30 * 60 * 1000,
    };
    let scoped = if let Some((campaign_id, campaign_digest)) = campaign {
        context
            .store
            .with_development_campaign(&id, &campaign_id, &campaign_digest, approval)
    } else {
        context.store.with_development_validation(&id, approval)
    }
    .map_err(ai_error)?;
    if retry {
        scoped.reapprove_scope(&id, &digest, unqualified)
    } else {
        scoped.approve_scope(&id, &digest, unqualified)
    }
    .map_err(ai_error)?;
    let path = manifest_path(&context.root, &id)?;
    let observation = Arc::new(Mutex::new(TransportObservation::default()));
    let observed = observation.clone();
    let started = Instant::now();
    let service = VertexService::new(scoped.clone(), context.vault.clone())
        .map_err(ai_error)?
        .with_observer(Arc::new(move |event| {
            if let Ok(mut value) = observed.lock() {
                value.observe(&event, started.elapsed().as_millis());
            }
        }));
    let output = service
        .execute_next_with_guard(&id, || {
            if read_manifest(&path).ok().as_ref() != Some(&manifest) {
                return Err(AiError::PreparationChanged);
            }
            Ok(())
        })
        .await
        .map_err(ai_error)?;
    Ok(
        json!({"execution":output,"transportObservation":&*observation.lock().map_err(|_| "Observation interrupted")?,"requestScope":scoped.quote(&id).map_err(ai_error)?,"validation":scoped.validation_totals().map_err(ai_error)?}),
    )
}

pub(super) fn acknowledge_unknown(root: &Path, mut args: Arguments) -> Result<Value> {
    let id = args.string("--attempt-id")?;
    args.finish()?;
    let context = Context::open(root)?;
    context.store.acknowledge_unknown(&id).map_err(ai_error)?;
    Ok(
        json!({"acknowledged":id,"retryApproved":false,"validation":context.store.validation_totals().map_err(ai_error)?}),
    )
}

pub(super) fn refresh_scope(root: &Path, mut args: Arguments) -> Result<Value> {
    let id = args.string("--job-id")?;
    args.finish()?;
    let context = Context::open(root)?;
    context.manifest(&id)?;
    Ok(
        json!({"requestScope":context.store.refresh_quote(&id).map_err(ai_error)?,"sendApproved":false}),
    )
}

pub(super) fn validate_approval(
    manifest: &Manifest,
    quote: &surtitle_ai::JobQuote,
    digest: &str,
    retry: bool,
) -> Result<()> {
    if digest != manifest.plan_digest
        || digest != quote.digest
        || manifest.prepared.requests.len() != 1
        || quote.completed_requests != 0
        || (!retry && quote.state != "prepared")
        || (retry && !["paused", "needs_review"].contains(&quote.state.as_str()))
    {
        return Err(
            "Review the current digest. Retrying requires --retry and explicit consent to send."
                .into(),
        );
    }
    Ok(())
}
