//! Read prepared jobs and produce bounded validation evidence reports.
use super::arguments::Arguments;
use super::context::Context;
use super::files::{absolute, write_json_new};
use super::preparation::source_metadata;
use super::{Result, ai_error};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use surtitle_ai::{RequestTask, sha256_bytes};

pub(super) fn show(root: &Path, mut args: Arguments) -> Result<Value> {
    let id = args.string("--job-id")?;
    args.finish()?;
    let context = Context::open(root)?;
    let quote = context.store.quote(&id).map_err(ai_error)?;
    Ok(
        json!({"manifest":context.manifest(&id)?,"requestScope":quote,"validation":context.store.validation_totals().map_err(ai_error)?,"networkRequests":0}),
    )
}

pub(super) fn report_command(root: &Path, mut args: Arguments) -> Result<Value> {
    let output = args.take("--output").map(PathBuf::from);
    args.finish()?;
    let context = Context::open(root)?;
    let report = report(&context)?;
    if let Some(path) = output {
        absolute(&path)?;
        write_json_new(&path, &report)?;
    }
    Ok(report)
}

pub(super) fn report(context: &Context) -> Result<Value> {
    let mut requests = Vec::new();
    let attempts = context.store.validation_attempts().map_err(ai_error)?;
    for quote in context.store.list_jobs().map_err(ai_error)? {
        let manifest = context.manifest(&quote.id)?;
        let task = &manifest.prepared.requests[0];
        let (cues, hash) = source_metadata(task);
        let (term, proficiency) = match task {
            RequestTask::Explanation {
                term, proficiency, ..
            } => (Some(term), Some(proficiency)),
            RequestTask::SceneStudy {
                focus, proficiency, ..
            } => (focus.as_ref(), Some(proficiency)),
            RequestTask::Decision { card, .. } => (card.as_ref().map(|c| &c.term), None),
            _ => (None, None),
        };
        let request_body_sha256 = sha256_bytes(
            &serde_json::to_vec(
                manifest
                    .prepared
                    .request_body_snapshot(0)
                    .map_err(ai_error)?,
            )
            .map_err(|_| "Cannot encode request snapshot")?,
        );
        let task_kind =
            serde_json::to_value(task).map_err(|_| "Cannot encode report")?["kind"].clone();
        let job_attempts: Vec<_> = attempts
            .iter()
            .filter(|attempt| attempt.job_id == quote.id)
            .collect();
        requests.push(json!({"id":quote.id,"caseId":manifest.case_id,"taskKind":task_kind,"model":manifest.prepared.execution.model_id,"execution":manifest.prepared.execution,
            "digest":quote.digest,"requestBodySha256":request_body_sha256,"term":term,"proficiency":proficiency,"state":quote.state,"usage":quote.usage,
            "sourceCues":cues,"sourceAudioSha256":hash,"maxAudioSeconds":manifest.max_audio_seconds,"attempts":job_attempts,"output":context.store.response(&quote.id,0).map_err(ai_error)?}));
    }
    Ok(
        json!({"schemaVersion":1,"evidenceKind":"provider-validation","generatedAtMs":context.store.now_ms(),
        "validation":context.store.validation_totals().map_err(ai_error)?,"campaigns":context.store.validation_campaigns().map_err(ai_error)?,"usage":context.store.summary().map_err(ai_error)?,"requests":requests}),
    )
}
