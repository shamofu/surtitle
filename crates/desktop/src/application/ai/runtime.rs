//! User-visible lifecycle evidence. Only provider answer text is kept in memory;
//! persisted history contains bounded, typed phases, never prompts or diagnostics.
use crate::application::{AppState, err, lock};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use surtitle_ai::{ExecutionEvent, ExecutionObserver, ExecutionStage};

const MAX_PREVIEW_BYTES: usize = 1024 * 1024;
const MAX_HISTORY_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeEvent {
    pub(crate) id: String,
    pub(crate) timestamp: String,
    pub(crate) phase: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) ordinal: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) attempt_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) block_total: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) range_start_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) range_end_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) thought_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) elapsed_ms: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePreview {
    pub(crate) attempt_id: String,
    pub(crate) ordinal: u32,
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) rendered_text: String,
    #[serde(default)]
    pub(crate) extracted_count: usize,
    #[serde(default)]
    pub(crate) received_bytes: usize,
    #[serde(default)]
    pub(crate) phase: String,
    #[serde(default)]
    pub(crate) elapsed_ms: u64,
    #[serde(default)]
    pub(crate) block_total: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) range_start_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) range_end_ms: Option<u64>,
    pub(crate) state: String,
    pub(crate) truncated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSnapshot {
    pub(crate) job_id: String,
    pub(crate) approval_id: String,
    pub(crate) revision: u64,
    pub(crate) events: Vec<RuntimeEvent>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub(crate) preview: Option<RuntimePreview>,
}

type Publisher = Arc<dyn Fn(&RuntimeSnapshot) + Send + Sync>;
#[derive(Default)]
pub(crate) struct RuntimeRegistry {
    ordering: Mutex<()>,
    values: Mutex<HashMap<String, RuntimeSnapshot>>,
    last_published: Mutex<HashMap<String, Instant>>,
    publisher: Mutex<Option<Publisher>>,
}

pub(crate) fn install_publisher(
    state: &AppState,
    publish: impl Fn(&RuntimeSnapshot) + Send + Sync + 'static,
) -> Result<()> {
    *lock(&state.ai_session.runtime.publisher)? = Some(Arc::new(publish));
    Ok(())
}

fn history_path(state: &AppState, job_id: &str) -> std::path::PathBuf {
    state.root.join("ai-progress").join(format!(
        "{}.json",
        surtitle_ai::sha256_bytes(job_id.as_bytes())
    ))
}

fn read_history(state: &AppState, job_id: &str) -> Result<Option<RuntimeSnapshot>> {
    let path = history_path(state, job_id);
    if !path.is_file() {
        return Ok(None);
    }
    ensure!(
        path.metadata()?.len() <= MAX_HISTORY_BYTES,
        "AI progress history is too large"
    );
    let snapshot: RuntimeSnapshot = serde_json::from_reader(std::fs::File::open(path)?)?;
    ensure!(
        snapshot.job_id == job_id,
        "AI progress history does not match this job"
    );
    Ok(Some(snapshot))
}

pub(crate) fn remove_history(state: &AppState, job_id: &str) -> Result<()> {
    let _ordering = lock(&state.ai_session.runtime.ordering)?;
    lock(&state.ai_session.runtime.values)?.remove(job_id);
    lock(&state.ai_session.runtime.last_published)?.remove(job_id);
    let path = history_path(state, job_id);
    let directory = state.root.join("ai-progress");
    if directory.try_exists()? {
        ensure!(
            directory.canonicalize()? == state.root.canonicalize()?.join("ai-progress"),
            "Progress directory changed"
        );
    }
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

pub fn get_ai_runtime(
    state: AppState,
    job_id: String,
) -> std::result::Result<Option<RuntimeSnapshot>, String> {
    (|| {
        state.ai.quote(&job_id)?;
        if let Some(snapshot) = lock(&state.ai_session.runtime.values)?
            .get(&job_id)
            .cloned()
        {
            return Ok(Some(snapshot));
        }
        read_history(&state, &job_id)
    })()
    .map_err(err)
}

pub(crate) fn observer(state: AppState) -> ExecutionObserver {
    Arc::new(move |event| {
        // Progress cannot alter the usage history or hide an execution result.
        // Accounting and validated results are independently durable.
        let _ = record_provider(&state, event);
    })
}

pub(crate) fn begin(state: &AppState, job_id: &str, approval_id: &str) -> Result<()> {
    let _ordering = lock(&state.ai_session.runtime.ordering)?;
    if !state.ai.approval_is_current(job_id, approval_id)? {
        return Ok(());
    }
    // Approval changes are visible before source verification or the first
    // reservation, so a reconnect cannot show the preceding attempt's preview.
    record_detail(
        state,
        job_id,
        approval_id,
        "preparing",
        EventDetail::default(),
    )
}

pub(crate) fn record_phase(
    state: &AppState,
    job_id: &str,
    approval_id: &str,
    phase: &str,
) -> Result<()> {
    let _ordering = lock(&state.ai_session.runtime.ordering)?;
    if !state.ai.approval_is_current(job_id, approval_id)? {
        return Ok(());
    }
    record_detail(state, job_id, approval_id, phase, EventDetail::default())
}

fn block_meta(
    state: &AppState,
    job_id: &str,
    ordinal: u32,
) -> (Option<u32>, Option<u64>, Option<u64>) {
    let Ok(plan) = state.ai.prepared_job(job_id) else {
        return (None, None, None);
    };
    let total = u32::try_from(plan.requests.len()).ok();
    let range = plan
        .requests
        .get(ordinal as usize)
        .and_then(|task| match task {
            surtitle_ai::RequestTask::Decision { scenes, .. }
            | surtitle_ai::RequestTask::SceneStudy { scenes, .. } => {
                let cues = scenes.iter().flat_map(|s| &s.cues);
                Some((
                    cues.clone().map(|c| c.start_ms).min()?,
                    cues.map(|c| c.end_ms).max()?,
                ))
            }
            surtitle_ai::RequestTask::Vocabulary { cues, .. }
            | surtitle_ai::RequestTask::Explanation { cues, .. }
            | surtitle_ai::RequestTask::Translation { cues, .. } => {
                let start = cues.iter().map(|c| c.start_ms).min()?;
                let end = cues.iter().map(|c| c.end_ms).max()?;
                Some((start, end))
            }
            surtitle_ai::RequestTask::AudioTranscription { audio, .. }
            | surtitle_ai::RequestTask::TranscribePreview { audio, .. } => Some((
                audio.source_start_ms,
                audio.source_start_ms.saturating_add(audio.duration_ms),
            )),
            #[allow(unreachable_patterns)]
            _ => None,
        });
    (total, range.map(|(s, _)| s), range.map(|(_, e)| e))
}

fn record_provider(state: &AppState, event: ExecutionEvent) -> Result<()> {
    // Serialize the approval check with all runtime publications: an older
    // callback cannot overwrite a newer approval after waiting for the cache.
    let _ordering = lock(&state.ai_session.runtime.ordering)?;
    let Some(approval_id) = event.approval_id.as_deref() else {
        return Ok(());
    };
    if !state.ai.approval_is_current(&event.job_id, approval_id)? {
        return Ok(());
    }
    let phase = match event.stage {
        ExecutionStage::Preparing => "preparing",
        ExecutionStage::Sending => "sending",
        ExecutionStage::Thinking => "thinking",
        ExecutionStage::Receiving => "receiving",
        ExecutionStage::Validating => "validating",
        ExecutionStage::Settled => "settled",
        ExecutionStage::Rejected => "rejected",
        ExecutionStage::Unknown => "unknown",
    };
    let (block_total, range_start_ms, range_end_ms) =
        block_meta(state, &event.job_id, event.ordinal);
    record_detail(
        state,
        &event.job_id,
        approval_id,
        phase,
        EventDetail {
            request: Some((event.ordinal, &event.attempt_id)),
            delta: event.text_delta.as_deref(),
            reason: event.rejection_reason.map(|reason| reason.code()),
            http_status: event.http_status,
            block_total,
            range_start_ms,
            range_end_ms,
            received_bytes: event.received_bytes,
            input_tokens: event.input_tokens,
            output_tokens: event.output_tokens,
            thought_tokens: event.thought_tokens,
            elapsed_ms: event.elapsed_ms,
        },
    )
}

pub(crate) fn finish(state: &AppState, job_id: &str, approval_id: &str, phase: &str) -> Result<()> {
    let _ordering = lock(&state.ai_session.runtime.ordering)?;
    ensure!(
        ["completed", "partial", "failed", "stopped"].contains(&phase),
        "Invalid runtime outcome"
    );
    if !state.ai.approval_is_current(job_id, approval_id)? {
        return Ok(());
    }
    let issue = state.ai.job_issue(job_id)?;
    record_detail(
        state,
        job_id,
        approval_id,
        phase,
        EventDetail {
            reason: issue.as_ref().map(|issue| issue.code.as_str()),
            http_status: issue.as_ref().and_then(|issue| issue.http_status),
            ..Default::default()
        },
    )
}

#[derive(Default)]
struct EventDetail<'a> {
    request: Option<(u32, &'a str)>,
    delta: Option<&'a str>,
    reason: Option<&'a str>,
    http_status: Option<u16>,
    block_total: Option<u32>,
    range_start_ms: Option<u64>,
    range_end_ms: Option<u64>,
    received_bytes: Option<usize>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    thought_tokens: Option<u64>,
    elapsed_ms: Option<u64>,
}

#[cfg(test)]
fn record(
    state: &AppState,
    job_id: &str,
    approval_id: &str,
    phase: &str,
    request: Option<(u32, &str)>,
    delta: Option<&str>,
) -> Result<()> {
    record_detail(
        state,
        job_id,
        approval_id,
        phase,
        EventDetail {
            request,
            delta,
            ..Default::default()
        },
    )
}

fn record_detail(
    state: &AppState,
    job_id: &str,
    approval_id: &str,
    phase: &str,
    detail: EventDetail<'_>,
) -> Result<()> {
    let EventDetail {
        request,
        delta,
        reason,
        http_status,
        block_total,
        range_start_ms,
        range_end_ms,
        received_bytes,
        input_tokens,
        output_tokens,
        thought_tokens,
        elapsed_ms,
    } = detail;
    let registry = &state.ai_session.runtime;
    let mut values = lock(&registry.values)?;
    if !values.contains_key(job_id) {
        let prior = read_history(state, job_id)?.unwrap_or_else(|| RuntimeSnapshot {
            job_id: job_id.into(),
            approval_id: approval_id.into(),
            revision: 0,
            events: vec![],
            preview: None,
        });
        values.insert(job_id.into(), prior);
    }
    let value = values.get_mut(job_id).expect("runtime initialized");
    if value.approval_id != approval_id {
        value.approval_id = approval_id.into();
        value.preview = None;
    }
    value.revision += 1;
    let changed_phase = value.events.last().is_none_or(|last| {
        last.phase != phase
            || last.attempt_id.as_deref() != request.map(|(_, id)| id)
            || last.reason.as_deref() != reason
            || last.http_status != http_status
    });
    if changed_phase {
        value.events.push(RuntimeEvent {
            id: value.revision.to_string(),
            timestamp: surtitle_core::now(),
            phase: phase.into(),
            ordinal: request.map(|(ordinal, _)| ordinal),
            attempt_id: request.map(|(_, id)| id.into()),
            reason: reason.map(str::to_owned),
            http_status,
            block_total,
            range_start_ms,
            range_end_ms,
            input_tokens,
            output_tokens,
            thought_tokens,
            elapsed_ms,
        });
    } else if let Some(last) = value.events.last_mut() {
        if input_tokens.is_some() {
            last.input_tokens = input_tokens;
        }
        if output_tokens.is_some() {
            last.output_tokens = output_tokens;
        }
        if thought_tokens.is_some() {
            last.thought_tokens = thought_tokens;
        }
        if elapsed_ms.is_some() {
            last.elapsed_ms = elapsed_ms;
        }
    }
    if let Some((ordinal, attempt_id)) = request {
        if value
            .preview
            .as_ref()
            .is_some_and(|preview| preview.attempt_id != attempt_id)
        {
            value.preview = None;
        }
        if delta.is_some() || phase == "thinking" {
            let preview = value.preview.get_or_insert_with(|| RuntimePreview {
                attempt_id: attempt_id.into(),
                ordinal,
                text: String::new(),
                rendered_text: String::new(),
                extracted_count: 0,
                received_bytes: 0,
                phase: phase.into(),
                elapsed_ms: elapsed_ms.unwrap_or(0),
                block_total: block_total.unwrap_or(0),
                range_start_ms,
                range_end_ms,
                state: "streaming".into(),
                truncated: false,
            });
            preview.phase = phase.into();
            if let Some(bytes) = received_bytes {
                preview.received_bytes = bytes;
            }
            if let Some(ms) = elapsed_ms {
                preview.elapsed_ms = ms;
            }
            if let Some(total) = block_total {
                preview.block_total = total;
            }
            if range_start_ms.is_some() {
                preview.range_start_ms = range_start_ms;
            }
            if range_end_ms.is_some() {
                preview.range_end_ms = range_end_ms;
            }
            if let Some(delta) = delta {
                let mut end = delta
                    .len()
                    .min(MAX_PREVIEW_BYTES.saturating_sub(preview.text.len()));
                while !delta.is_char_boundary(end) {
                    end -= 1;
                }
                preview.truncated |= end < delta.len();
                preview.text.push_str(&delta[..end]);
                let (rendered, count) = project_streaming_preview(&preview.text);
                preview.rendered_text = rendered;
                preview.extracted_count = count;
            }
        }
    }
    if let Some(preview) = value.preview.as_mut() {
        if phase == "validating" {
            preview.phase = "validating".into();
        }
        if phase == "settled" {
            preview.phase = "settled".into();
            preview.state = "validated".into();
        }
        if ["rejected", "unknown", "failed", "stopped"].contains(&phase)
            && preview.state != "validated"
        {
            preview.phase = phase.into();
            preview.state = "rejected".into();
        }
    }
    // Never persist provisional generated text. Lifecycle events alone survive restart.
    let persisted = if changed_phase {
        let mut durable = value.clone();
        durable.preview = None;
        let path = history_path(state, job_id);
        (|| -> Result<()> {
            std::fs::create_dir_all(path.parent().expect("history directory"))?;
            surtitle_core::store::write_json_atomic(&path, &durable)?;
            Ok(())
        })()
    } else {
        Ok(())
    };
    let snapshot = value.clone();
    drop(values);
    let mut last = lock(&registry.last_published)?;
    let now = Instant::now();
    let publish = changed_phase
        || last
            .get(job_id)
            .is_none_or(|at| now.duration_since(*at) >= Duration::from_millis(100));
    if publish {
        last.insert(job_id.into(), now);
    }
    drop(last);
    if publish && let Some(publish) = lock(&registry.publisher)?.as_ref() {
        publish(&snapshot);
    }
    // Cache invalidation and live publication still take effect if writing the
    // optional history fails. Telemetry failure never revokes approval.
    persisted
}

/// Extract readable provisional fields from a streaming JSON payload without
/// assuming valid or complete JSON. Never panics on arbitrary UTF-8 slices.
pub(crate) fn project_streaming_preview(raw: &str) -> (String, usize) {
    let mut terms = Vec::new();
    let mut meanings = Vec::new();
    let mut explanations = Vec::new();
    let mut translations = Vec::new();
    let mut cue_texts = Vec::new();

    for (key, value) in scan_json_string_fields(raw) {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        match key.as_str() {
            "term" => terms.push(trimmed.to_owned()),
            "meaning" => meanings.push(trimmed.to_owned()),
            "explanation" => explanations.push(trimmed.to_owned()),
            "translation" => translations.push(trimmed.to_owned()),
            "text" => cue_texts.push(trimmed.to_owned()),
            _ => {}
        }
    }

    if !terms.is_empty() || !meanings.is_empty() || !explanations.is_empty() {
        let count = terms.len().max(meanings.len()).max(explanations.len());
        let mut lines = Vec::new();
        for i in 0..count {
            let term = terms.get(i).map(String::as_str).unwrap_or("");
            let meaning = meanings.get(i).map(String::as_str).unwrap_or("");
            let mut header = String::new();
            if !term.is_empty() {
                header.push_str("• ");
                header.push_str(term);
            }
            if !meaning.is_empty() {
                if !header.is_empty() {
                    header.push_str(" — ");
                }
                header.push_str(meaning);
            }
            if !header.is_empty() {
                lines.push(header);
            }
            if let Some(exp) = explanations.get(i) {
                lines.push(format!("  {exp}"));
            }
        }
        return (lines.join("\n"), count);
    }

    if !translations.is_empty() {
        let count = translations.len();
        let tail = translations
            .iter()
            .rev()
            .take(6)
            .rev()
            .map(|line| format!("• {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        return (tail, count);
    }

    if !cue_texts.is_empty() {
        let count = cue_texts.len();
        let tail = cue_texts
            .iter()
            .rev()
            .take(6)
            .rev()
            .map(|line| format!("• {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        return (tail, count);
    }

    (String::new(), 0)
}

fn scan_json_string_fields(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '"' {
            continue;
        }
        let Some((key, closed)) = read_json_string(&mut chars) else {
            break;
        };
        if !closed {
            break;
        }
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek() != Some(&':') {
            continue;
        }
        chars.next();
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        if chars.peek() == Some(&'"') {
            chars.next();
            if let Some((val, _)) = read_json_string(&mut chars) {
                out.push((key, val));
            }
        }
    }
    out
}

fn read_json_string(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Option<(String, bool)> {
    let mut out = String::new();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some((out, true)),
            '\\' => {
                let Some(esc) = chars.next() else {
                    return Some((out, false));
                };
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000c}'),
                    'u' => {
                        let mut hex = String::with_capacity(4);
                        for _ in 0..4 {
                            if let Some(h) = chars.next() {
                                hex.push(h);
                            }
                        }
                        if hex.len() == 4
                            && let Ok(code) = u32::from_str_radix(&hex, 16)
                            && let Some(decoded) = char::from_u32(code)
                        {
                            out.push(decoded);
                        }
                    }
                    other => out.push(other),
                }
            }
            other => out.push(other),
        }
    }
    Some((out, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lifecycle_is_durable_but_preview_is_session_only() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::application::Services::open(root.path().to_path_buf()).unwrap();
        record(
            &state,
            "job",
            "approval",
            "receiving",
            Some((0, "attempt")),
            Some("{\"term\":\"秘密\"}"),
        )
        .unwrap();
        record(
            &state,
            "job",
            "approval",
            "receiving",
            Some((0, "attempt")),
            Some("more"),
        )
        .unwrap();
        let snapshot = lock(&state.ai_session.runtime.values)
            .unwrap()
            .get("job")
            .unwrap()
            .clone();
        assert_eq!(snapshot.events.len(), 1);
        assert_eq!(snapshot.revision, 2);
        assert!(snapshot.preview.unwrap().text.contains("秘密"));
        let saved = std::fs::read_to_string(history_path(&state, "job")).unwrap();
        assert!(!saved.contains("秘密"));
        assert!(
            read_history(&state, "job")
                .unwrap()
                .unwrap()
                .preview
                .is_none()
        );
    }
    #[test]
    fn new_attempt_or_approval_cannot_inherit_an_old_preview() {
        let root = tempfile::tempdir().unwrap();
        let state = crate::application::Services::open(root.path().to_path_buf()).unwrap();
        record(
            &state,
            "job",
            "first",
            "receiving",
            Some((0, "a")),
            Some("old"),
        )
        .unwrap();
        record(&state, "job", "first", "rejected", Some((0, "a")), None).unwrap();
        record(&state, "job", "first", "sending", Some((1, "b")), None).unwrap();
        assert!(
            lock(&state.ai_session.runtime.values).unwrap()["job"]
                .preview
                .is_none()
        );
        record(
            &state,
            "job",
            "first",
            "receiving",
            Some((1, "b")),
            Some("new"),
        )
        .unwrap();
        record(&state, "job", "second", "preparing", Some((1, "c")), None).unwrap();
        let values = lock(&state.ai_session.runtime.values).unwrap();
        assert!(values["job"].preview.is_none());
        assert_eq!(values["job"].approval_id, "second");
        assert_eq!(values["job"].events.len(), 5);
    }
    #[test]
    fn streaming_preview_projects_partial_json_fields_safely() {
        let partial = r#"{"items":[{"term":"look forward to","meaning":"楽しみにする","explanation":"期待を表す。"},{"term":"take your time","meaning":"ゆっくり"#;
        let (rendered, count) = project_streaming_preview(partial);
        assert_eq!(count, 2);
        assert!(rendered.contains("look forward to — 楽しみにする"));
        assert!(rendered.contains("期待を表す。"));
        assert!(rendered.contains("take your time — ゆっくり"));
        let trans = r#"{"translations":[{"id":"S1","translation":"こんにちは。"},{"id":"S2","translation":"お元気"#;
        let (rendered, count) = project_streaming_preview(trans);
        assert_eq!(count, 2);
        assert!(rendered.contains("こんにちは。"));
        assert!(rendered.contains("お元気"));
    }
}
