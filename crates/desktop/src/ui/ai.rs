// SPDX-License-Identifier: GPL-3.0-or-later
//! Explicit AI sends, durable unfinished flows, and local result review.
use crate::ui::style::Button;
use gpui_kit::base::{Disableable, TestSupportExt};
mod draft_study;
mod manual;
mod model_form;
mod persistence;
mod policy;
mod request;
mod review;
use super::{
    editors::{EditorRegistry, FlushFuture, FlushPurpose},
    scrollbar::Scrollbar,
    session::{Route, Session, UiEvent, run},
    style::{
        RADIUS_SM, column, job_status_tone, row, state_label, status_tag, surfaces, tabular_numbers,
    },
};
use crate::{
    application::{
        ai::{AiQuote, AppSnapshot, QuoteSubtitles, SubtitleBlock, SubtitleSpan},
        continuations::AiContinuation,
        operations::OperationProgress,
    },
    commands,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable,
    alert::Alert,
    button::ButtonVariants,
    description_list::{DescriptionItem, DescriptionList},
    progress::Progress,
};
use gpui_kit::{
    AppContext, Context, Entity, IntoElement, Subscription, Window, div, prelude::*, px,
};
use persistence::Persistence;
use request::RequestDialog;
use review::ReviewDialog;
use std::{
    collections::{BTreeMap, HashMap},
    hash::Hash,
    rc::Rc,
    sync::Arc,
};
fn can_remove_job(job: &crate::application::ai::JobSummary) -> bool {
    job.request_counts.in_flight == 0
        && !matches!(job.status.as_str(), "running" | "queued" | "unknown")
}
struct AiSession(Entity<Session>);
impl gpui_kit::Global for AiSession {}
pub(super) fn ui_text<'a>(cx: &gpui_kit::App, ja: &'a str, en: &'a str) -> &'a str {
    cx.try_global::<AiSession>()
        .map_or(ja, |session| session.0.read(cx).text(ja, en))
}
fn japanese(cx: &gpui_kit::App) -> bool {
    ui_text(cx, "ja", "en") == "ja"
}
#[cfg(test)]
pub(super) use request::preparation_metrics;
pub(super) fn localized(cx: &gpui_kit::App, value: impl AsRef<str>) -> String {
    localized_label(japanese(cx), value.as_ref())
}
macro_rules! locale_format {
    ($cx:expr,$ja:literal,$en:literal $(,$arg:expr)* $(,)?) => {
        if $crate::ui::ai::japanese($cx) { format!($ja $(,$arg)*) } else { format!($en $(,$arg)*) }
    };
}
pub(super) use locale_format;
fn localized_label(japanese: bool, value: &str) -> String {
    if !value
        .chars()
        .any(|c| ('\u{3040}'..='\u{9fff}').contains(&c))
    {
        return value.into();
    }
    let Some((position, _)) = value.match_indices(" / ").find(|(position, _)| {
        value[position + 3..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
    }) else {
        return value.into();
    };
    let (ja, en) = (&value[..position], &value[position + 3..]);
    if japanese {
        ja.into()
    } else if let Some(prefix) = ["✓ ", "□ "]
        .into_iter()
        .find(|prefix| ja.starts_with(prefix))
    {
        format!("{prefix}{en}")
    } else {
        en.into()
    }
}
pub(super) fn job_kind_label(kind: &str, cx: &gpui_kit::App) -> String {
    match kind {
        "transcribe" => ui_text(cx, "文字起こし", "Transcription").to_owned(),
        "translate" => ui_text(cx, "翻訳", "Translation").to_owned(),
        "vocabulary" => ui_text(cx, "語彙・解説", "Vocabulary and explanation").to_owned(),
        "study" => ui_text(cx, "選んだ場面を学ぶ", "Study selected scenes").to_owned(),
        "recommend" => ui_text(cx, "学ぶ場面を探す", "Find scenes to study").to_owned(),
        "examples" => ui_text(cx, "別の用例を探す", "Find other examples").to_owned(),
        other => other.to_owned(),
    }
}
pub(super) fn job_status_label(status: &str, cx: &gpui_kit::App) -> String {
    match status {
        "queued" => ui_text(cx, "開始待ち", "Queued").to_owned(),
        "running" => ui_text(cx, "実行中", "Running").to_owned(),
        "paused" => ui_text(cx, "一時停止", "Paused").to_owned(),
        "completed" => ui_text(cx, "完了", "Completed").to_owned(),
        "failed" => ui_text(cx, "失敗", "Failed").to_owned(),
        "cancelled" => ui_text(cx, "中止", "Cancelled").to_owned(),
        "unknown" => ui_text(cx, "結果不明", "Unknown outcome").to_owned(),
        other => other.to_owned(),
    }
}
pub(super) fn result_state_label(
    state: crate::application::ai::JobResultState,
    cx: &gpui_kit::App,
) -> String {
    use crate::application::ai::JobResultState;
    match state {
        JobResultState::Applied => ui_text(cx, "反映済み", "Applied"),
        JobResultState::AppliedWithWarnings => {
            ui_text(cx, "警告付きで反映済み", "Applied with warnings")
        }
        JobResultState::Ready => ui_text(cx, "確認待ち", "Ready for review"),
        JobResultState::Received => ui_text(cx, "受信済み", "Received"),
        JobResultState::None => ui_text(cx, "保存した結果なし", "No saved results"),
    }
    .to_owned()
}
pub(super) fn execution_outcome_label(outcome: Option<&str>, cx: &gpui_kit::App) -> String {
    match outcome {
        None => ui_text(cx, "未確定", "Pending").to_owned(),
        Some("running") => ui_text(cx, "実行中", "Running").to_owned(),
        Some("complete" | "completed" | "succeeded") => ui_text(cx, "完了", "Completed").to_owned(),
        Some("partial") => ui_text(cx, "一部完了", "Partial").to_owned(),
        Some("stopped") => ui_text(cx, "停止", "Stopped").to_owned(),
        Some("failed") => ui_text(cx, "失敗", "Failed").to_owned(),
        Some("cancelled") => ui_text(cx, "中止", "Cancelled").to_owned(),
        Some("unknown") => ui_text(cx, "結果不明", "Unknown").to_owned(),
        Some(other) => other.to_owned(),
    }
}
pub(super) fn timing_precision_label(precision: &str, cx: &gpui_kit::App) -> String {
    match precision {
        "word" => ui_text(cx, "単語時刻", "Word timing").to_owned(),
        "cue" => ui_text(cx, "字幕時刻", "Cue timing").to_owned(),
        "source_block" => ui_text(
            cx,
            "時刻未確定（送信音声の範囲）",
            "Untimed (submitted audio range)",
        )
        .to_owned(),
        other => other.to_owned(),
    }
}
pub(super) fn range_source_label(
    source: surtitle_ai::TranscriptRangeSource,
    cx: &gpui_kit::App,
) -> String {
    match source {
        surtitle_ai::TranscriptRangeSource::Provider => ui_text(cx, "AI応答", "Provider"),
        surtitle_ai::TranscriptRangeSource::LocalReparse => {
            ui_text(cx, "ローカル再解析", "Local reparse")
        }
        surtitle_ai::TranscriptRangeSource::Manual => ui_text(cx, "手動修正", "Manual"),
        surtitle_ai::TranscriptRangeSource::Unresolved => ui_text(cx, "未確定", "Unresolved"),
    }
    .to_owned()
}
pub(super) fn transcript_result_state_label(
    state: surtitle_ai::TranscriptResultState,
    cx: &gpui_kit::App,
) -> String {
    match state {
        surtitle_ai::TranscriptResultState::Pending => ui_text(cx, "待機中", "Pending"),
        surtitle_ai::TranscriptResultState::Invalid => ui_text(cx, "形式不正", "Invalid"),
        surtitle_ai::TranscriptResultState::Empty => ui_text(cx, "空の結果", "Empty"),
        surtitle_ai::TranscriptResultState::Received => ui_text(cx, "受信済み", "Received"),
    }
    .to_owned()
}
pub(super) fn transcript_result_reason_label(
    reason: surtitle_ai::TranscriptResultReason,
    cx: &gpui_kit::App,
) -> String {
    match reason {
        surtitle_ai::TranscriptResultReason::NotReceived => ui_text(cx, "未受信", "Not received"),
        surtitle_ai::TranscriptResultReason::EvidenceUnavailable => {
            ui_text(cx, "応答データなし", "Response unavailable")
        }
        surtitle_ai::TranscriptResultReason::EvidenceIncomplete => {
            ui_text(cx, "応答データ不完全", "Response incomplete")
        }
        surtitle_ai::TranscriptResultReason::CandidateMissing => {
            ui_text(cx, "候補なし", "Candidate missing")
        }
        surtitle_ai::TranscriptResultReason::CandidateCount => {
            ui_text(cx, "候補数不一致", "Unexpected candidate count")
        }
        surtitle_ai::TranscriptResultReason::IncompleteResponse => {
            ui_text(cx, "応答が途中で終了", "Incomplete response")
        }
        surtitle_ai::TranscriptResultReason::ContentMissing => {
            ui_text(cx, "本文なし", "Content missing")
        }
        surtitle_ai::TranscriptResultReason::InvalidStructure => {
            ui_text(cx, "構造不正", "Invalid structure")
        }
        surtitle_ai::TranscriptResultReason::InvalidWordTiming => {
            ui_text(cx, "単語時刻不正", "Invalid word timing")
        }
        surtitle_ai::TranscriptResultReason::ReversedTime => {
            ui_text(cx, "時刻の逆転", "Reversed timestamps")
        }
        surtitle_ai::TranscriptResultReason::TimeOutsideAudio => {
            ui_text(cx, "音声範囲外の時刻", "Timestamp outside audio")
        }
        surtitle_ai::TranscriptResultReason::UnalignedWords => {
            ui_text(cx, "単語時刻の不一致", "Unaligned words")
        }
        surtitle_ai::TranscriptResultReason::UsageUnknown => {
            ui_text(cx, "利用量不明", "Usage unknown")
        }
        surtitle_ai::TranscriptResultReason::SettlementPending => {
            ui_text(cx, "精算待ち", "Settlement pending")
        }
    }
    .to_owned()
}
pub(super) fn runtime_phase_label(phase: &str, cx: &gpui_kit::App) -> String {
    match phase {
        "preparing" => ui_text(cx, "準備中", "Preparing").to_owned(),
        "queued" => ui_text(cx, "順番待ち", "Queued").to_owned(),
        "waiting" => ui_text(
            cx,
            "待機中（制限・間隔調整）",
            "Waiting (rate limit / pacing)",
        )
        .to_owned(),
        "sending" => ui_text(cx, "送信中", "Sending").to_owned(),
        "thinking" => ui_text(cx, "思考中", "Thinking").to_owned(),
        "receiving" => ui_text(cx, "生成・受信中", "Streaming").to_owned(),
        "validating" => ui_text(cx, "形式検証中", "Validating").to_owned(),
        "settled" => ui_text(cx, "ブロック完了", "Block settled").to_owned(),
        "rejected" => ui_text(cx, "出力拒否", "Output rejected").to_owned(),
        "unknown" => ui_text(cx, "結果不明", "Unknown outcome").to_owned(),
        "completed" => ui_text(cx, "全ブロック完了", "Completed").to_owned(),
        "partial" => ui_text(cx, "一部完了", "Partial").to_owned(),
        "failed" => ui_text(cx, "失敗", "Failed").to_owned(),
        "stopped" => ui_text(cx, "停止", "Stopped").to_owned(),
        other => other.to_owned(),
    }
}
pub(super) fn short_clock(timestamp: &str) -> &str {
    timestamp
        .split_once('T')
        .and_then(|(_, rest)| rest.get(..8))
        .unwrap_or(timestamp)
}
pub(super) fn format_elapsed(ms: u64, cx: &gpui_kit::App) -> String {
    if ms >= 1000 {
        locale_format!(cx, "{:.1}秒", "{:.1}s", ms as f64 / 1000.0)
    } else {
        locale_format!(cx, "{ms}ミリ秒", "{ms}ms")
    }
}
fn format_block_span(
    ordinal: u32,
    block_total: Option<u32>,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    cx: &gpui_kit::App,
) -> String {
    let index = ordinal + 1;
    let block = match block_total.filter(|total| *total > 0) {
        Some(total) => locale_format!(cx, "ブロック {index}/{total}", "Block {index}/{total}"),
        None => locale_format!(cx, "ブロック {index}", "Block {index}"),
    };
    match (start_ms, end_ms) {
        (Some(start), Some(end)) => {
            let fmt = |ms: u64| format!("{:02}:{:02}", ms / 60_000, (ms / 1000) % 60);
            format!("{block} ({}–{})", fmt(start), fmt(end))
        }
        _ => block,
    }
}
pub(super) fn format_live_runtime_status(
    runtime: &crate::application::ai::runtime::RuntimeSnapshot,
    cx: &gpui_kit::App,
) -> Option<String> {
    if let Some(preview) = &runtime.preview {
        let block = format_block_span(
            preview.ordinal,
            (preview.block_total > 0).then_some(preview.block_total),
            preview.range_start_ms,
            preview.range_end_ms,
            cx,
        );
        let phase = runtime_phase_label(
            if preview.phase.is_empty() {
                "receiving"
            } else {
                &preview.phase
            },
            cx,
        );
        let mut parts = vec![block, phase];
        if preview.extracted_count > 0 {
            parts.push(locale_format!(
                cx,
                "{}件抽出中",
                "{} items extracted",
                preview.extracted_count
            ));
        }
        if preview.received_bytes > 0 {
            let kb = (preview.received_bytes as f64) / 1024.0;
            parts.push(if kb >= 1.0 {
                format!("{kb:.1} KB")
            } else {
                format!("{} B", preview.received_bytes)
            });
        }
        if preview.elapsed_ms > 0 {
            parts.push(format_elapsed(preview.elapsed_ms, cx));
        }
        return Some(parts.join(" · "));
    }
    runtime.events.last().map(|event| {
        let mut parts = Vec::new();
        if let Some(ordinal) = event.ordinal {
            parts.push(format_block_span(
                ordinal,
                event.block_total,
                event.range_start_ms,
                event.range_end_ms,
                cx,
            ));
        }
        parts.push(runtime_phase_label(&event.phase, cx));
        if let Some(ms) = event.elapsed_ms.filter(|ms| *ms > 0) {
            parts.push(format_elapsed(ms, cx));
        }
        parts.join(" · ")
    })
}
pub(super) fn format_runtime_event(
    event: &crate::application::ai::runtime::RuntimeEvent,
    cx: &gpui_kit::App,
) -> String {
    let mut parts = vec![short_clock(&event.timestamp).to_owned()];
    if let Some(ordinal) = event.ordinal {
        parts.push(format_block_span(
            ordinal,
            event.block_total,
            event.range_start_ms,
            event.range_end_ms,
            cx,
        ));
    }
    parts.push(runtime_phase_label(&event.phase, cx));
    if let Some(code) = event.http_status {
        parts.push(format!("HTTP {code}"));
    }
    if let Some(reason) = event.reason.as_deref().filter(|reason| !reason.is_empty()) {
        let label = match reason {
            "output_limit" => ui_text(cx, "出力トークン上限", "Output limit").to_owned(),
            "output_blocked" => ui_text(cx, "出力ブロック", "Blocked").to_owned(),
            "output_incomplete" => ui_text(cx, "出力不完全", "Incomplete").to_owned(),
            "output_json" | "output_fields" => {
                ui_text(cx, "形式不一致", "Format mismatch").to_owned()
            }
            "output_source" => ui_text(cx, "出典不一致", "Source mismatch").to_owned(),
            other => other.to_owned(),
        };
        parts.push(label);
    }
    if let (Some(input), Some(output)) = (event.input_tokens, event.output_tokens) {
        let token_note = if let Some(thought) = event.thought_tokens.filter(|t| *t > 0) {
            locale_format!(
                cx,
                "入力 {input} / 思考 {thought} / 出力 {output} トークン",
                "in {input} / thought {thought} / out {output} tok"
            )
        } else {
            locale_format!(
                cx,
                "入力 {input} / 出力 {output} トークン",
                "in {input} / out {output} tok"
            )
        };
        parts.push(token_note);
    }
    if let Some(ms) = event.elapsed_ms.filter(|ms| *ms > 0) {
        parts.push(format_elapsed(ms, cx));
    }
    parts.join(" · ")
}
pub(super) fn runtime_preview_text(
    preview: &crate::application::ai::runtime::RuntimePreview,
) -> &str {
    if !preview.rendered_text.is_empty() {
        &preview.rendered_text
    } else {
        &preview.text
    }
}
pub(super) fn job_issue_summary(issue: &surtitle_ai::JobIssue, cx: &gpui_kit::App) -> String {
    let cause = match issue.code.as_str() {
        "credentials" => ui_text(cx, "認証エラー", "Credential issue").to_owned(),
        "budget" => ui_text(cx, "処理を停止", "Job stopped").to_owned(),
        "provider" if issue.http_status == Some(429) => {
            ui_text(cx, "利用制限 (HTTP 429)", "Rate limited (HTTP 429)").to_owned()
        }
        "provider" => ui_text(cx, "サービス応答エラー", "Provider error").to_owned(),
        "unknown_outcome" => ui_text(cx, "結果不明", "Unknown outcome").to_owned(),
        "source_changed" => ui_text(cx, "元データの変更", "Source changed").to_owned(),
        "invalid_output" => ui_text(cx, "出力の検証失敗", "Invalid output").to_owned(),
        "output_limit" => ui_text(cx, "出力トークン上限", "Output limit reached").to_owned(),
        "output_blocked" => ui_text(cx, "出力ブロック", "Output blocked").to_owned(),
        "output_incomplete" => ui_text(cx, "出力が不完全", "Incomplete output").to_owned(),
        "output_json" | "output_fields" => {
            ui_text(cx, "出力形式エラー", "Output format mismatch").to_owned()
        }
        "output_source" => ui_text(cx, "出典不一致", "Source mismatch").to_owned(),
        "local_apply" => ui_text(cx, "ローカル反映失敗", "Local apply failed").to_owned(),
        "local_io" => ui_text(cx, "ローカル保存失敗", "Local I/O error").to_owned(),
        "interrupted" => ui_text(cx, "中断", "Interrupted").to_owned(),
        "rate_limited" => ui_text(cx, "利用制限", "Rate limited").to_owned(),
        "execution" => ui_text(cx, "実行エラー", "Execution error").to_owned(),
        other => other.to_owned(),
    };
    let action = match issue.next_action.as_str() {
        "settings" => ui_text(cx, "AI設定を確認", "Check AI settings").to_owned(),
        "review_unknown" => ui_text(cx, "利用明細を確認", "Check provider usage").to_owned(),
        "prepare_again" => ui_text(cx, "送信内容を更新", "Refresh request").to_owned(),
        "review_result" => ui_text(cx, "受信結果を確認", "Review received results").to_owned(),
        "retry_local" => ui_text(cx, "ローカル反映を再試行", "Retry local apply").to_owned(),
        "resume" => ui_text(cx, "残りを確認して再開", "Review and resume").to_owned(),
        other => other.to_owned(),
    };
    let status_note = issue
        .http_status
        .filter(|_| issue.code != "provider" || issue.http_status != Some(429))
        .map(|code| format!(" (HTTP {code})"))
        .unwrap_or_default();
    let range_note = issue
        .ordinal
        .map(|ordinal| locale_format!(cx, " · ブロック {}", " · block {}", ordinal + 1))
        .unwrap_or_default();
    locale_format!(
        cx,
        "問題: {cause}{status_note}{range_note} · 次の操作: {action}",
        "Issue: {cause}{status_note}{range_note} · Next: {action}"
    )
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AiKind {
    Translation,
    #[cfg(test)]
    Vocabulary,
    Study,
    Recommend,
    Examples(String),
    Transcription,
}
impl AiKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Translation => "translate",
            #[cfg(test)]
            Self::Vocabulary => "vocabulary",
            Self::Study => "study",
            Self::Recommend => "recommend",
            Self::Examples(_) => "examples",
            Self::Transcription => "transcribe",
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) struct AiIntent {
    pub media_id: String,
    pub kind: AiKind,
    pub start_ms: u64,
    pub end_ms: u64,
    pub focus_term: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AiPanel {
    Request(String),
    Result(String),
    Drafts(String),
}

pub(super) struct PanelOpened;
impl gpui_kit::EventEmitter<PanelOpened> for AiView {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ActivityGroup {
    Attention,
    Running,
    History,
}
impl ActivityGroup {
    pub(super) fn job(job: &crate::application::ai::JobSummary) -> Self {
        if matches!(job.status.as_str(), "running" | "queued") {
            Self::Running
        } else if job.needs_attention
            || matches!(job.status.as_str(), "failed" | "unknown" | "paused")
            || job.transcript_review
            || job.pending_results > 0
        {
            Self::Attention
        } else {
            Self::History
        }
    }
    pub(super) fn operation(operation: &OperationProgress) -> Self {
        match operation.status.as_str() {
            "running" => Self::Running,
            "failed" => Self::Attention,
            _ => Self::History,
        }
    }
}
pub(crate) struct AiView {
    session: Entity<Session>,
    editors: Entity<EditorRegistry>,
    store: Persistence,
    requests: BTreeMap<String, Entity<RequestDialog>>,
    reviews: BTreeMap<String, Entity<ReviewDialog>>,
    draft_study: BTreeMap<String, Entity<draft_study::DraftStudyDialog>>,
    panel: Option<AiPanel>,
    suspended_panel: Option<AiPanel>,
    group: Option<ActivityGroup>,
    list: gpui_kit::ListState,
    row_keys: Vec<String>,
    last_group: Option<ActivityGroup>,
    activity_projection: Option<ActivityProjection>,
    #[cfg(test)]
    activity_projections_built: usize,
    continuations: Vec<AiContinuation>,
    error: Option<String>,
    discard_confirmation: Option<String>,
    delete_job_confirmation: Option<String>,
    cancelling_operations: std::collections::BTreeSet<String>,
    expanded_operation_error: Option<String>,
    refreshing: bool,
    refresh_again: bool,
    _continuation_changes: gpui_kit::Task<()>,
    _subscriptions: Vec<Subscription>,
}
impl AiView {
    pub fn rebind_request(
        &mut self,
        id: String,
        cues: Vec<surtitle_core::SubtitleSegment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.frozen(cx) {
            return;
        }
        if !self.requests.contains_key(&id) {
            let Some(value) = self
                .continuations
                .iter()
                .find(|value| value.id == id)
                .cloned()
            else {
                self.error = Some(
                    ui_text(
                        cx,
                        "未完了のAIリクエストが見つかりません。開き直してから字幕を選び直してください。",
                        "The unfinished AI request is missing; reopen it before selecting its source.",
                    )
                    .to_owned(),
                );
                return;
            };
            let session = self.session.clone();
            let store = self.store.clone();
            let entity = cx.new(|cx| RequestDialog::new(session, store, value, window, cx));
            self.requests.insert(id.clone(), entity);
        }
        let entity = self.requests[&id].clone();
        entity.update(cx, |view, cx| view.rebind(cues, window, cx));
        self.show_panel(AiPanel::Request(id), cx);
    }
    pub fn open_continuation(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.frozen(cx) {
            return;
        }
        if let Some(value) = self
            .continuations
            .iter()
            .find(|value| value.id == id)
            .cloned()
        {
            self.open_request(value, window, cx);
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let handle = window.window_handle();
        let read_epoch = self.store.continuation_read_epoch();
        let missing_msg = ui_text(
            cx,
            "未完了のAIリクエストが見つかりません。",
            "The unfinished AI request no longer exists.",
        )
        .to_owned();
        run(
            &backend,
            cx,
            async move {
                commands::continuations::list_ai_continuations(&state)?
                    .into_iter()
                    .find(|value| value.id == id)
                    .ok_or(missing_msg)
            },
            move |this, result, cx| {
                if !this.store.continuation_read_current(read_epoch) {
                    return;
                }
                match result {
                    Ok(value) => {
                        cx.spawn(async move |this, cx| {
                            let _ = handle.update(cx, |_, window, cx| {
                                this.update(cx, |this, cx| {
                                    if this.store.continuation_read_current(read_epoch) {
                                        this.open_request(value, window, cx);
                                    }
                                })
                            });
                        })
                        .detach();
                    }
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
    pub fn open_ui_draft(
        &mut self,
        draft: surtitle_core::workspace::UiDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.frozen(cx) {
            return;
        }
        let target = draft.fields.get("target").cloned().unwrap_or_default();
        if draft.kind == "transcript_review" && !target.starts_with("selection:") {
            if let Some(job) = draft.fields.get("jobId").cloned() {
                self.open_transcript(job.clone(), window, cx);
                if let Some(view) = self.reviews.get(&job) {
                    view.update(cx, |view, cx| view.open_raw(&draft, cx));
                }
            }
            return;
        }
        let selection = if draft.kind == "draft_card" {
            draft.entity_id.clone()
        } else {
            target.trim_start_matches("selection:").into()
        };
        let media_ids: Vec<_> = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .into_iter()
            .flat_map(|s| s.media.iter().map(|m| m.id.clone()))
            .collect();
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let handle = window.window_handle();
        let missing_bookmark = ui_text(
            cx,
            "元のブックマークが見つかりません。保存されている未完了の入力はコピーや破棄ができます。",
            "The original bookmark is missing. This raw input remains available for copying or discarding.",
        )
        .to_owned();
        run(
            &backend,
            cx,
            async move {
                for media in media_ids {
                    let views =
                        commands::transcript_study::list_draft_selections(&state, media.clone())
                            .await?;
                    if views.iter().any(|view| {
                        view.selection.get("id").and_then(|id| id.as_str())
                            == Some(selection.as_str())
                    }) {
                        return Ok(media);
                    }
                }
                Err(missing_bookmark)
            },
            move |this, result, cx| match result {
                Ok(media) => {
                    cx.spawn(async move |this, cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            this.update(cx, |this, cx| {
                                if this.frozen(cx) {
                                    return;
                                }
                                let view = this.draft_study_entry(media.clone(), window, cx);
                                view.update(cx, |view, cx| view.open_raw(&draft, cx));
                                this.show_panel(AiPanel::Drafts(media), cx);
                            })
                        });
                    })
                    .detach();
                }
                Err(error) => this.error = Some(error),
            },
        );
    }
    pub fn recover_ui_draft(
        &mut self,
        draft: &surtitle_core::workspace::UiDraft,
        cx: &mut Context<Self>,
    ) {
        if draft.kind == "draft_card" {
            self.store.request_card_recovery(draft.entity_id.clone());
            self.notify_forms(cx);
        }
    }
    /// The caller has already CAS-deleted this record under the combined gate.
    pub fn retire_ui_draft(
        &mut self,
        draft: &surtitle_core::workspace::UiDraft,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if draft.kind == "transcript_review" && draft.archive_id.is_none() {
            self.store.retire_raw(&draft.entity_id)?;
            for view in self.reviews.values() {
                view.update(cx, |view, cx| view.retire_raw(&draft.entity_id, cx));
            }
            for view in self.draft_study.values() {
                view.update(cx, |view, cx| view.retire_raw(&draft.entity_id, cx));
            }
        }
        self.notify_forms(cx);
        Ok(())
    }
    pub fn new(
        session: Entity<Session>,
        editors: Entity<EditorRegistry>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.set_global(AiSession(session.clone()));
        let store = Persistence::new(session.read(cx).backend.clone());
        let snapshot = cx.subscribe(&session, |this, _, event: &UiEvent, cx| {
            if matches!(event, UiEvent::Snapshot | UiEvent::Recovery) {
                this.refresh(cx);
                this.notify_forms(cx);
            }
            cx.notify();
        });
        let observed = cx.observe(&session, |_, _, cx| cx.notify());
        let changes = store.clone();
        let mut read_epoch = changes.continuation_read_epoch();
        // A sleeping observer owns no backend in-flight guard. Only a finite
        // serialized input drain plus native read participates in root gates.
        let continuation_changes = cx.spawn(async move |view, cx| {
            loop {
                read_epoch = changes.continuation_changed(read_epoch).await;
                if view.update(cx, |view, cx| view.refresh(cx)).is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            session,
            editors,
            store,
            requests: BTreeMap::new(),
            reviews: BTreeMap::new(),
            draft_study: BTreeMap::new(),
            panel: None,
            suspended_panel: None,
            group: None,
            list: gpui_kit::ListState::new(0, gpui_kit::ListAlignment::Top, px(600.)),
            row_keys: Vec::new(),
            last_group: None,
            activity_projection: None,
            #[cfg(test)]
            activity_projections_built: 0,
            continuations: vec![],
            error: None,
            discard_confirmation: None,
            delete_job_confirmation: None,
            cancelling_operations: Default::default(),
            expanded_operation_error: None,
            refreshing: false,
            refresh_again: false,
            _continuation_changes: continuation_changes,
            _subscriptions: vec![snapshot, observed],
        };
        this.refresh(cx);
        this
    }
    pub fn request(&mut self, intent: AiIntent, window: &mut Window, cx: &mut Context<Self>) {
        self.request_for_cues(intent, vec![], window, cx);
    }
    pub fn request_for_cues(
        &mut self,
        intent: AiIntent,
        source_cues: Vec<surtitle_core::SubtitleSegment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.frozen(cx) {
            return;
        }
        let Some(media) = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|s| s.media.iter().find(|m| m.id == intent.media_id))
            .cloned()
        else {
            self.error = Some(
                ui_text(
                    cx,
                    "選択した教材が見つかりません。",
                    "The selected media is no longer available.",
                )
                .to_owned(),
            );
            cx.notify();
            return;
        };
        let settings = &self.session.read(cx).snapshot.as_ref().unwrap().settings;
        let value = AiContinuation {
            example_card_id: match &intent.kind {
                AiKind::Examples(card_id) => Some(card_id.clone()),
                _ => None,
            },
            ai_configuration_generation: settings.ai_configuration_generation,
            id: uuid::Uuid::new_v4().to_string(),
            media_id: media.id.clone(),
            kind: intent.kind.as_str().into(),
            start: policy::timestamp(intent.start_ms),
            end: policy::timestamp(if intent.end_ms > intent.start_ms {
                intent.end_ms
            } else {
                media.duration_ms
            }),
            whole_media: intent.start_ms == 0 && intent.end_ms >= media.duration_ms,
            focus_term: intent.focus_term.unwrap_or_default(),
            models: Default::default(),
            model_inputs: Default::default(),
            preparation_id: None,
            quote_id: None,
            source_cue_ids: source_cues.iter().map(|cue| cue.id.clone()).collect(),
            source_revision: (!source_cues.is_empty())
                .then(|| serde_json::to_string(&source_cues).unwrap()),
            source_media_signature: Some(
                serde_json::to_string(&(
                    &media.path,
                    media.audio_stream_index,
                    &media.learning_language,
                    &media.explanation_language,
                ))
                .unwrap(),
            ),
            updated_at_ms: 0,
        };
        self.open_request(value, window, cx);
    }
    fn show_panel(&mut self, panel: AiPanel, cx: &mut Context<Self>) {
        self.suspended_panel = None;
        self.panel = Some(panel);
        self.delete_job_confirmation = None;
        cx.emit(PanelOpened);
        cx.notify();
    }

    pub(super) fn current_panel(&self) -> Option<&AiPanel> {
        self.panel.as_ref()
    }

    pub(super) fn panel_media(&self, cx: &gpui_kit::App) -> Option<String> {
        let session = self.session.read(cx);
        let snapshot = session.snapshot.as_ref()?;
        let id = match self.panel.as_ref()? {
            AiPanel::Request(id) => self.requests.get(id)?.read(cx).media_id(),
            AiPanel::Result(id) => snapshot
                .jobs
                .iter()
                .find(|job| job.id == *id)
                .and_then(|job| job.media_id.as_deref())
                .or_else(|| {
                    snapshot
                        .prepared_requests
                        .iter()
                        .find(|q| q.id == *id)
                        .map(|q| q.media_id.as_str())
                })
                .or_else(|| self.reviews.get(id)?.read(cx).media_id())?,
            AiPanel::Drafts(id) => id,
        };
        snapshot
            .media
            .iter()
            .find(|media| media.id == id)
            .map(|media| media.id.clone())
    }

    pub(super) fn open_index(&mut self, cx: &mut Context<Self>) {
        if self.panel_media(cx).is_some() {
            self.suspended_panel = self.panel.take();
        } else {
            self.panel = None;
        }
        self.delete_job_confirmation = None;
        cx.notify();
    }

    pub(super) fn return_from_index(&mut self, media: Option<&str>, cx: &mut Context<Self>) {
        self.panel = self.suspended_panel.take();
        if media.is_none() || self.panel_media(cx).as_deref() != media {
            self.panel = None;
        }
        self.delete_job_confirmation = None;
        cx.notify();
    }

    pub(super) fn show_list(&mut self, cx: &mut Context<Self>) {
        self.panel = None;
        self.suspended_panel = None;
        self.delete_job_confirmation = None;
        cx.notify();
    }

    fn open_request(&mut self, value: AiContinuation, window: &mut Window, cx: &mut Context<Self>) {
        if self.frozen(cx) {
            return;
        }
        if let Some(binding) = value
            .source_revision
            .as_deref()
            .and_then(|revision| revision.strip_prefix("draft-study:"))
            && let Some((selection, _)) = binding.rsplit_once(':')
        {
            let media = value.media_id.clone();
            let entity = self.draft_study_entry(media.clone(), window, cx);
            entity.update(cx, |view, cx| view.open_selection(selection.into(), cx));
            self.show_panel(AiPanel::Drafts(media), cx);
            return;
        }
        let id = value.id.clone();
        if !self.requests.contains_key(&id) {
            let session = self.session.clone();
            let store = self.store.clone();
            let entity = cx.new(|cx| RequestDialog::new(session, store, value, window, cx));
            self.requests.insert(id.clone(), entity);
        }
        self.show_panel(AiPanel::Request(id), cx);
    }
    pub fn open_job(&mut self, job_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_transcript(job_id, window, cx);
    }
    #[cfg(all(test, feature = "e2e-test"))]
    pub(super) fn replace_saved_translations_for_test(
        &self,
        job: &str,
        saved: Vec<crate::application::ai::SavedAiResult>,
        cx: &mut Context<Self>,
    ) {
        self.reviews[job].update(cx, |review, cx| {
            review.replace_saved_translations(saved, cx)
        });
    }
    #[cfg(all(test, feature = "e2e-test"))]
    pub(super) fn saved_translation_list_for_test(
        &self,
        job: &str,
        cx: &gpui_kit::App,
    ) -> (gpui_kit::ListState, usize) {
        self.reviews[job].read(cx).saved_list_observation()
    }
    pub fn open_approved_job(
        &mut self,
        job_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let media = self.panel_media(cx);
        self.open_transcript(job_id.clone(), window, cx);
        if let Some(review) = self.reviews.get(&job_id) {
            review.update(cx, |view, _| view.bind_source(media));
        }
    }
    pub fn open_transcript(&mut self, job_id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.frozen(cx) {
            return;
        }
        let entity = if let Some(existing) = self.reviews.get(&job_id) {
            existing.clone()
        } else {
            let session = self.session.clone();
            let store = self.store.clone();
            let id = job_id.clone();
            let owner = cx.entity().downgrade();
            let entity = cx.new(|cx| ReviewDialog::new(session, store, owner, id, window, cx));
            self.reviews.insert(job_id.clone(), entity.clone());
            entity
        };
        entity.update(cx, |view, cx| view.refresh(cx));
        self.show_panel(AiPanel::Result(job_id), cx);
    }
    pub fn flush_all(&mut self, purpose: FlushPurpose, cx: &mut Context<Self>) -> FlushFuture {
        let result = self.store.flush(purpose);
        self.notify_forms(cx);
        result
    }
    pub fn open_draft_study(
        &mut self,
        media_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.frozen(cx) {
            return;
        }
        self.draft_study_entry(media_id.clone(), window, cx);
        self.show_panel(AiPanel::Drafts(media_id), cx);
    }
    pub fn prepare_draft_study(
        &mut self,
        job_id: String,
        cue_ids: Option<Vec<String>>,
        ordinal: Option<u32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.frozen(cx) {
            return;
        }
        let media = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.jobs.iter().find(|job| job.id == job_id))
            .and_then(|job| job.media_id.clone());
        let Some(media) = media else {
            self.error = Some(
                ui_text(
                    cx,
                    "元の処理または教材が見つかりません。",
                    "The source job or media is missing.",
                )
                .to_owned(),
            );
            return;
        };
        let entity = self.draft_study_entry(media.clone(), window, cx);
        entity.update(cx, |view, cx| {
            view.prepare(
                crate::application::transcript::study::PrepareSelection {
                    job_id,
                    cue_ids,
                    ordinal,
                },
                cx,
            )
        });
        self.show_panel(AiPanel::Drafts(media), cx);
    }
    fn draft_study_entry(
        &mut self,
        media: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<draft_study::DraftStudyDialog> {
        if let Some(entity) = self.draft_study.get(&media) {
            return entity.clone();
        }
        let session = self.session.clone();
        let editors = self.editors.clone();
        let store = self.store.clone();
        let id = media.clone();
        let entity = cx
            .new(|cx| draft_study::DraftStudyDialog::new(session, editors, store, id, window, cx));
        self.draft_study.insert(media, entity.clone());
        entity
    }
    pub fn frozen(&self, cx: &gpui_kit::App) -> bool {
        self.store.frozen() || self.editors.read(cx).frozen()
    }
    pub fn resume(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let result = self.store.resume();
        if result.is_ok() && self.refresh_again {
            self.refresh(cx);
        }
        self.notify_forms(cx);
        result
    }
    pub fn invalidate_after_restore(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.store.restored()?;
        self.panel = None;
        self.suspended_panel = None;
        self.group = None;
        self.row_keys.clear();
        self.last_group = None;
        self.activity_projection = None;
        self.list.splice(0..self.list.item_count(), 0);
        self.list.scroll_to(gpui_kit::ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        self.requests.clear();
        self.reviews.clear();
        self.draft_study.clear();
        self.continuations.clear();
        self.delete_job_confirmation = None;
        self.cancelling_operations.clear();
        self.refreshing = false;
        self.refresh_again = false;
        self.refresh(cx);
        self.notify_forms(cx);
        Ok(())
    }
    fn notify_forms(&self, cx: &mut Context<Self>) {
        for entity in self.requests.values() {
            entity.update(cx, |view, cx| view.notify_forms(cx));
        }
        for entity in self.reviews.values() {
            entity.update(cx, |view, cx| view.notify_forms(cx));
        }
        for entity in self.draft_study.values() {
            entity.update(cx, |view, cx| view.notify_forms(cx));
        }
        cx.notify();
    }
    pub fn entered(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);
    }
    #[cfg(test)]
    pub(super) fn test_refresh_diagnostics(&self, cx: &gpui_kit::App) -> String {
        format!(
            "continuation_epoch={} generation={} refreshing={} again={} frozen={} pending={} error={:?} save_error={:?} continuation_ids={:?}",
            self.store.continuation_read_epoch(),
            self.store.generation(),
            self.refreshing,
            self.refresh_again,
            self.frozen(cx),
            self.store.pending(),
            self.error,
            self.store.error(),
            self.continuations
                .iter()
                .map(|value| value.id.as_str())
                .collect::<Vec<_>>(),
        )
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.frozen(cx) || self.refreshing {
            self.refresh_again = true;
            return;
        }
        self.refreshing = true;
        self.refresh_again = false;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let read_epoch = self.store.continuation_read_epoch();
        let saved = self.store.drain_inputs();
        run(
            &backend,
            cx,
            async move {
                saved.await?;
                commands::continuations::list_ai_continuations(&state)
            },
            move |this, result, cx| {
                this.refreshing = false;
                if this.frozen(cx) {
                    this.refresh_again = true;
                    return;
                }
                if !this.store.continuation_read_current(read_epoch) || this.refresh_again {
                    this.refresh(cx);
                    return;
                }
                match result {
                    Ok(values) => {
                        if !this
                            .continuations
                            .iter()
                            .map(|value| (&value.id, &value.quote_id))
                            .eq(values.iter().map(|value| (&value.id, &value.quote_id)))
                        {
                            this.activity_projection = None;
                        }
                        this.continuations = values;
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
    fn resolve_unknown(&mut self, id: String, cx: &mut Context<Self>) {
        let Ok(guard) = self.store.operation() else {
            return;
        };
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        run(
            &backend,
            cx,
            async move {
                let _guard = guard;
                commands::ai::resolve_unknown_attempt(&state, id)
            },
            |this, result, cx| {
                this.error = result.err();
                this.session.update(cx, |session, cx| session.refresh(cx));
            },
        );
    }
    fn resolve_all_unknown(&mut self, cx: &mut Context<Self>) {
        let Ok(guard) = self.store.operation() else {
            return;
        };
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        run(
            &backend,
            cx,
            async move {
                let _guard = guard;
                commands::ai::resolve_all_unknown_attempts(&state).map(|_| ())
            },
            |this, result, cx| {
                this.error = result.err();
                this.session.update(cx, |session, cx| session.refresh(cx));
            },
        );
    }
    fn cancel_operation(&mut self, id: String, cx: &mut Context<Self>) {
        if self.frozen(cx) || self.cancelling_operations.contains(&id) {
            return;
        }
        if !self.session.read(cx).operations.iter().any(|operation| {
            operation.id == id && operation.kind == "preparation" && operation.status == "running"
        }) {
            return;
        }
        self.cancelling_operations.insert(id.clone());
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let cancelled = id.clone();
        run(
            &backend,
            cx,
            async move { commands::ai::cancel_preparation(&state, Some(id)) },
            move |this, result, cx| {
                this.cancelling_operations.remove(&cancelled);
                this.error = result.err();
                this.session.update(cx, |session, cx| session.refresh(cx));
            },
        );
    }
}

fn render_operation_row(
    operation: &OperationProgress,
    compact: bool,
    frozen: bool,
    expanded: bool,
    cancelling: bool,
    view: &Entity<AiView>,
    cx: &gpui_kit::App,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let theme = cx.theme();
    let surface = surfaces(cx);
    let status = match operation.status.as_str() {
        "running" => ui_text(cx, "実行中", "Running"),
        "completed" => ui_text(cx, "完了", "Completed"),
        "cancelled" => ui_text(cx, "中止", "Cancelled"),
        _ => ui_text(cx, "失敗", "Failed"),
    };
    let phase = match operation.phase.as_str() {
        "preparing" => ui_text(cx, "準備中", "Preparing"),
        "inspecting" => ui_text(cx, "確認中", "Inspecting"),
        "downloading" => ui_text(cx, "ダウンロード中", "Downloading"),
        "verifying" => ui_text(cx, "検証中", "Verifying"),
        "extracting" => ui_text(cx, "抽出中", "Extracting"),
        "fingerprinting" => ui_text(cx, "教材ファイルを確認中", "Checking source file"),
        "detecting_speech" => ui_text(cx, "発話の区切りを解析中", "Analyzing speech pauses"),
        "extracting_audio" => ui_text(cx, "音声ブロックを抽出中", "Extracting audio blocks"),
        "saving" => ui_text(cx, "保存中", "Saving"),
        "completed" => ui_text(cx, "完了", "Completed"),
        other => other,
    };
    let unit = match operation.unit.as_deref() {
        Some("bytes") => ui_text(cx, "バイト", "bytes"),
        Some("milliseconds") => ui_text(cx, "ミリ秒", "ms"),
        Some("items") => ui_text(cx, "件", "items"),
        Some(other) => other,
        None => "",
    };
    let progress = match (
        operation.completed,
        operation.total.filter(|total| *total > 0),
    ) {
        (Some(done), total) if operation.unit.as_deref() == Some("milliseconds") => {
            let time = policy::progress_time(done);
            total.map_or_else(
                || time.clone(),
                |end| format!("{time} / {}", policy::progress_time(end)),
            )
        }
        (Some(completed), Some(total)) => format!("{completed} / {total} {unit}"),
        (Some(completed), None) => format!("{completed} {unit}"),
        _ => String::new(),
    };
    let summary = format!("{} · {status} · {phase} · {progress}", operation.label);
    let long_error = operation
        .error
        .as_deref()
        .is_some_and(|error| error.lines().count() > 4 || error.chars().count() > 400);
    let accessible = match operation.error.as_deref() {
        Some(error) if !long_error => format!("{summary} · {error}"),
        _ => summary.clone(),
    };
    let element_id = format!("local-operation-{}", operation.id);
    let mut card = column()
        .id(element_id.clone())
        .role(gpui_kit::accesskit::Role::Group)
        .accessibility_id(element_id)
        .aria_label(accessible)
        .p_3()
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(surface.card_border)
        .when(!compact, |card| card.bg(surface.card))
        .when(compact, |card| card.ml_4())
        .child(
            column()
                .id(format!("operation-details-{}", operation.id))
                .test_support()
                .min_h(px(60.))
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .gap_1()
                .font_features(tabular_numbers())
                .child(
                    div()
                        .flex_shrink_0()
                        .child(gpui_kit::base::SelectableText::new(
                            format!("operation-summary-{}", operation.id),
                            summary,
                        )),
                )
                .when_some(operation.error.clone(), |body, error| {
                    body.when(long_error, |body| {
                        let id = operation.id.clone();
                        let label = if expanded {
                            ui_text(cx, "エラー全文を閉じる", "Hide full error")
                        } else {
                            ui_text(cx, "エラー全文を読む", "Read full error")
                        };
                        let click_view = view.clone();
                        body.child(
                            super::style::compact_button(format!("read-operation-error-{id}"))
                                .self_start()
                                .label(label)
                                .on_click(move |_, _, cx| {
                                    click_view.update(cx, |this, cx| {
                                        this.expanded_operation_error =
                                            (!expanded).then(|| id.clone());
                                        cx.notify();
                                    });
                                }),
                        )
                    })
                    .when(!long_error || expanded, |body| {
                        body.child(
                            div()
                                .id(format!("operation-error-body-{}", operation.id))
                                .test_support()
                                .role(gpui_kit::accesskit::Role::Label)
                                .aria_value(error.clone())
                                .w_full()
                                .min_w_0()
                                .flex_shrink_0()
                                .whitespace_normal()
                                .text_color(theme.danger)
                                .child(gpui_kit::base::SelectableText::new(
                                    format!("operation-error-{}", operation.id),
                                    error,
                                )),
                        )
                    })
                }),
        )
        .child(operation.updated_at.clone());
    if !compact {
        let mut actions = row();
        if operation.kind == "preparation" {
            let id = operation.id.clone();
            let cancel_view = view.clone();
            actions = actions.child(
                Button::new(format!("cancel-operation-{id}"))
                    .label(ui_text(cx, "中止", "Cancel"))
                    .disabled(frozen || operation.status != "running" || cancelling)
                    .when(operation.status != "running", |button| button.invisible())
                    .on_click(move |_, _, cx| {
                        let id = id.clone();
                        cancel_view.update(cx, |this, cx| this.cancel_operation(id, cx));
                    }),
            );
        }
        let destination = if let Some(media) = &operation.media_id {
            Some((
                Route::Study(media.clone()),
                ui_text(cx, "教材を開く", "Open media"),
            ))
        } else if ["tool", "tool_check", "models", "tool_scan", "tool_updates"]
            .contains(&operation.kind.as_str())
        {
            Some((Route::Settings, ui_text(cx, "設定を開く", "Open settings")))
        } else if [
            "import_check",
            "import",
            "restore",
            "restore_preview",
            "export",
        ]
        .contains(&operation.kind.as_str())
        {
            Some((
                Route::Library,
                ui_text(cx, "ライブラリを開く", "Open library"),
            ))
        } else {
            None
        };
        if let Some((route, label)) = destination {
            let nav_view = view.clone();
            actions = actions.child(
                Button::new(format!("open-operation-{}", operation.id))
                    .label(label)
                    .disabled(frozen)
                    .on_click(move |_, _, cx| {
                        let route = route.clone();
                        nav_view.update(cx, |this, cx| {
                            this.session
                                .update(cx, |session, cx| session.navigate(route, cx));
                        });
                    }),
            );
        }
        card = card.child(actions);
    }
    card
}

pub(super) fn sync_virtual_list<K: Eq + Hash>(
    list: &gpui_kit::ListState,
    prev: &mut Vec<K>,
    next: Vec<K>,
    reset: bool,
) {
    if !reset && *prev == next {
        list.remeasure_items(0..next.len());
        return;
    }
    let anchor = if reset {
        None
    } else {
        let current = list.logical_scroll_top();
        let positions: HashMap<_, _> = next
            .iter()
            .enumerate()
            .map(|(index, key)| (key, index))
            .collect();
        prev.iter()
            .enumerate()
            .skip(current.item_ix)
            .chain(prev.iter().enumerate().take(current.item_ix).rev())
            .find_map(|(old_index, key)| {
                Some(gpui_kit::ListOffset {
                    item_ix: *positions.get(key)?,
                    offset_in_item: if old_index == current.item_ix {
                        current.offset_in_item
                    } else {
                        px(0.)
                    },
                })
            })
    };
    list.splice(0..list.item_count(), next.len());
    list.scroll_to(anchor.unwrap_or_default());
    *prev = next;
}

fn keyboard_list(
    id: impl Into<gpui_kit::SharedString>,
    label: String,
    list: &gpui_kit::ListState,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> gpui_kit::base::ObservedElement<gpui_kit::Stateful<gpui_kit::Div>> {
    let id = id.into();
    let focus = window
        .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle().tab_stop(true))
        .read(cx)
        .clone();
    let list = list.clone();
    let ring = cx.theme().ring;
    div()
        .id(id.clone())
        .test_support()
        .track_focus(&focus)
        .role(gpui_kit::accesskit::Role::List)
        .accessibility_id(id)
        .aria_label(label)
        .focus_visible(move |style| {
            style.shadow(vec![
                gpui_kit::BoxShadow::new(px(0.), px(0.), ring).spread_radius(px(1.)),
            ])
        })
        .on_key_down(move |event, window, cx| {
            if !super::keyboard::page_shortcut(event, &[&focus], window) {
                return;
            }
            let page = list.viewport_bounds().size.height;
            match event.keystroke.key.as_str() {
                "home" => list.scroll_to(gpui_kit::ListOffset::default()),
                "end" => list.scroll_to_end(),
                "pageup" => list.scroll_by(-page),
                "pagedown" => list.scroll_by(page),
                _ => return,
            }
            window.refresh();
            cx.stop_propagation();
        })
}

#[derive(Clone)]
pub(super) struct UnknownAttemptRow {
    pub id: String,
    pub label: String,
}

pub(super) struct UnknownAttemptsPanelConfig {
    pub panel_id: &'static str,
    pub subtitle: Option<String>,
    pub ack_row_prefix: &'static str,
    pub ack_row_label: String,
    pub ack_all_id: &'static str,
    pub show_ack_all: bool,
    pub disabled: bool,
    pub extra_action: Option<gpui_kit::AnyElement>,
}

pub(super) fn unknown_attempts_heading(count: usize, cx: &gpui_kit::App) -> String {
    if japanese(cx) {
        format!("結果不明の要求が {count} 件あります（利用明細を確認してください）")
    } else {
        format!("{count} request(s) with unknown outcomes (acknowledge here to continue)")
    }
}

pub(super) fn unknown_ack_all_button(
    id: impl Into<gpui_kit::ElementId>,
    label: String,
    disabled: bool,
    primary: bool,
    on_click: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
) -> Button {
    Button::new(id)
        .when(primary, |button| button.primary())
        .label(label)
        .disabled(disabled)
        .on_click(move |_, window, cx| on_click(window, cx))
}

pub(super) fn render_unknown_attempts_panel(
    attempts: &[UnknownAttemptRow],
    config: UnknownAttemptsPanelConfig,
    on_ack: impl Fn(String, &mut gpui_kit::App) + Clone + 'static,
    on_ack_all: Option<impl Fn(&mut gpui_kit::App) + 'static>,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    let theme = cx.theme();
    let surface = surfaces(cx);
    let mut panel = column()
        .id(config.panel_id)
        .test_support()
        .p_3()
        .gap_2()
        .rounded(px(RADIUS_SM))
        .border_1()
        .border_color(theme.danger)
        .bg(surface.card)
        .child(
            div()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(theme.danger)
                .child(unknown_attempts_heading(attempts.len(), cx)),
        )
        .when_some(config.subtitle, |panel, subtitle| {
            panel.child(
                div()
                    .text_size(px(13.))
                    .text_color(theme.muted_foreground)
                    .child(subtitle),
            )
        });
    for attempt in attempts {
        let ack_id = attempt.id.clone();
        let on_ack = on_ack.clone();
        panel = panel.child(
            row()
                .justify_between()
                .flex_wrap()
                .gap_2()
                .p_2()
                .rounded(px(RADIUS_SM))
                .border_1()
                .border_color(surface.card_border)
                .child(div().text_size(px(13.)).child(attempt.label.clone()))
                .child(
                    Button::new(format!("{}-{}", config.ack_row_prefix, attempt.id))
                        .label(config.ack_row_label.clone())
                        .disabled(config.disabled)
                        .on_click(move |_, _, cx| on_ack(ack_id.clone(), cx)),
                ),
        );
    }
    let show_all = config.show_ack_all && attempts.len() > 1;
    let ack_all_label = if japanese(cx) {
        format!("{} 件の利用明細を確認した", attempts.len())
    } else {
        format!("Acknowledge all {}", attempts.len())
    };
    if show_all || config.extra_action.is_some() {
        let mut actions = row().flex_wrap().gap_2();
        if show_all && let Some(on_ack_all) = on_ack_all {
            actions = actions.child(
                unknown_ack_all_button(
                    config.ack_all_id,
                    ack_all_label,
                    config.disabled,
                    true,
                    move |_, cx| on_ack_all(cx),
                )
                .self_start(),
            );
        }
        if let Some(extra) = config.extra_action {
            actions = actions.child(extra);
        }
        panel = panel.child(actions);
    }
    panel
}

pub(super) fn render_unknown_attempt_card(
    id: &str,
    state_text: String,
    frozen: bool,
    on_open: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
    on_ack: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
    cx: &gpui_kit::App,
) -> gpui_kit::Div {
    let surface = surfaces(cx);
    column()
        .border_1()
        .border_color(surface.card_border)
        .bg(surface.card)
        .rounded(px(RADIUS_SM))
        .p_3()
        .gap_2()
        .child(readable_text(format!("unknown-state-{id}"), state_text))
        .child(ui_text(
            cx,
            "サービスの利用履歴で送信結果を確認してください。",
            "Check the request in the provider’s usage history.",
        ))
        .child(
            row()
                .gap_2()
                .child(
                    Button::new(format!("unknown-open-{id}"))
                        .label(ui_text(cx, "詳細", "Details"))
                        .on_click(move |_, window, cx| on_open(window, cx)),
                )
                .child(
                    Button::new(format!("unknown-ack-{id}"))
                        .accessibility_id(format!("unknown-ack-{id}"))
                        .label(ui_text(cx, "利用履歴を確認した", "Acknowledge outcome"))
                        .disabled(frozen)
                        .on_click(move |_, window, cx| on_ack(window, cx)),
                ),
        )
}

struct ActivityProjection {
    snapshot: Option<Arc<AppSnapshot>>,
    rows: Rc<[ActivityRowEntry]>,
}

enum ActivityRowEntry {
    Operation { index: usize, children: Vec<usize> },
    UnknownAttempt(usize),
    Job(usize),
    UnboundEstimate(usize),
    Continuation(usize),
}

fn render_activity_row(
    entry: &ActivityRowEntry,
    view: &Entity<AiView>,
    cx: &gpui_kit::App,
) -> gpui_kit::AnyElement {
    let theme = cx.theme();
    let surface = surfaces(cx);
    let ai = view.read(cx);
    let model = ai.session.read(cx);
    let frozen = ai.frozen(cx);
    match entry {
        ActivityRowEntry::Operation { index, children } => {
            let Some(operation) = model.operations.get(*index) else {
                return div().into_any_element();
            };
            let mut card = render_operation_row(
                operation,
                false,
                frozen,
                ai.expanded_operation_error.as_ref() == Some(&operation.id),
                ai.cancelling_operations.contains(&operation.id),
                view,
                cx,
            );
            for index in children {
                if let Some(child) = model.operations.get(*index) {
                    card = card.child(
                        render_operation_row(
                            child,
                            true,
                            frozen,
                            ai.expanded_operation_error.as_ref() == Some(&child.id),
                            ai.cancelling_operations.contains(&child.id),
                            view,
                            cx,
                        )
                        .test_support(),
                    );
                }
            }
            card.test_support().into_any_element()
        }
        ActivityRowEntry::UnknownAttempt(index) => {
            let Some(snapshot) = model.snapshot.as_ref() else {
                return div().into_any_element();
            };
            let Some(attempt) = snapshot.usage.unknown_attempts.get(*index) else {
                return div().into_any_element();
            };
            let attempt_job = snapshot.jobs.iter().find(|job| job.id == attempt.job_id);
            let attempt_media = attempt_job
                .and_then(|job| job.media_id.as_ref())
                .and_then(|id| snapshot.media.iter().find(|media| &media.id == id))
                .map_or_else(
                    || model.text("元の教材が見つかりません", "Source media is unavailable"),
                    |media| media.title.as_str(),
                );
            let attempt_purpose = attempt_job.map_or_else(
                || ui_text(cx, "AI処理", "AI job").to_owned(),
                |job| job_kind_label(&job.kind, cx),
            );
            let state_text = locale_format!(
                cx,
                "結果不明 · {} · {} · 要求 {} · {}",
                "Unknown outcome · {} · {} · request {} · {}",
                attempt_media,
                attempt_purpose,
                attempt.ordinal + 1,
                attempt.created_at
            );
            let open_view = view.clone();
            let open_job_id = attempt.job_id.clone();
            let ack_view = view.clone();
            let ack_id = attempt.id.clone();
            render_unknown_attempt_card(
                &attempt.id,
                state_text,
                frozen,
                move |window, cx| {
                    let job_id = open_job_id.clone();
                    open_view.update(cx, |this, cx| this.open_job(job_id, window, cx));
                },
                move |_, cx| {
                    let id = ack_id.clone();
                    ack_view.update(cx, |this, cx| this.resolve_unknown(id, cx));
                },
                cx,
            )
            .into_any_element()
        }
        ActivityRowEntry::Job(index) => {
            let Some(snapshot) = model.snapshot.as_ref() else {
                return div().into_any_element();
            };
            let Some(job) = snapshot.jobs.get(*index) else {
                return div().into_any_element();
            };
            let id = job.id.clone();
            let del_id = job.id.clone();
            let can_delete = can_remove_job(job);
            let confirming_delete = ai.delete_job_confirmation.as_deref() == Some(job.id.as_str());
            let delete_label = ui_text(cx, "削除", "Delete").to_owned();
            let confirm_delete_label = ui_text(cx, "削除を確定", "Confirm delete").to_owned();
            let requests = &job.request_counts;
            let media_title = job
                .media_id
                .as_ref()
                .and_then(|id| snapshot.media.iter().find(|media| &media.id == id))
                .map(|media| media.title.as_str());
            let purpose = job_kind_label(&job.kind, cx);
            let status = job_status_label(&job.status, cx);
            let open_view = view.clone();
            let mut actions = row().flex_wrap().gap_2().flex_shrink_0().child(
                Button::new(("job-open", *index))
                    .label(ui_text(cx, "結果・詳細", "Details"))
                    .disabled(frozen)
                    .on_click(move |_, window, cx| {
                        let id = id.clone();
                        open_view.update(cx, |this, cx| this.open_job(id, window, cx));
                    }),
            );
            if can_delete {
                let current_del = if confirming_delete {
                    &confirm_delete_label
                } else {
                    &delete_label
                };
                let del_view = view.clone();
                actions = actions.child(
                    Button::new(format!("delete-job-{}", job.id))
                        .accessibility_label(current_del.clone())
                        .child(state_label(
                            current_del.clone(),
                            &[&delete_label, &confirm_delete_label],
                        ))
                        .disabled(frozen)
                        .on_click(move |_, _, cx| {
                            let del_id = del_id.clone();
                            del_view.update(cx, |this, cx| this.delete_job(del_id, cx));
                        }),
                );
            }
            let mut card = column()
                .p_4()
                .rounded(px(RADIUS_SM))
                .border_1()
                .border_color(surface.card_border)
                .bg(surface.card)
                .child(
                    column()
                        .gap_2()
                        .child(
                            div()
                                .id(format!("job-summary-{}", job.id))
                                .flex_1()
                                .min_w_0()
                                .text_size(px(16.))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(format!(
                                    "{} · {}",
                                    media_title.unwrap_or(model.text(
                                        "元の教材が見つかりません",
                                        "Source media is unavailable",
                                    )),
                                    purpose,
                                )),
                        )
                        .child(actions),
                )
                .child(
                    row()
                        .gap_2()
                        .child(status_tag(status, job_status_tone(&job.status), cx))
                        .child(
                            div()
                                .text_color(theme.muted_foreground)
                                .child("Vertex AI"),
                        ),
                )
                .when(requests.total > 0 && job.progress > 0., |card| {
                    card.child(
                        Progress::new(format!("activity-job-progress-{}", job.id))
                            .value((job.progress * 100.).clamp(0., 100.) as f32)
                            .xsmall()
                            .accessibility_label(ui_text(cx, "処理の進捗", "Job progress")),
                    )
                })
                .child(
                    column()
                        .id(format!("job-progress-{}", job.id))
                        .gap_1()
                        .font_features(tabular_numbers())
                        .when(requests.total > 0, |body| {
                            body.child(div().flex_shrink_0().child(if japanese(cx) {
                                format!(
                                    "{:.0}% · {} / {} ブロック完了 · {} 送信中 · {} 拒否 · {} 残り",
                                    job.progress * 100.,
                                    requests.succeeded,
                                    requests.total,
                                    requests.in_flight,
                                    requests.rejected,
                                    requests.pending
                                )
                            } else {
                                format!(
                                    "{:.0}% · {} / {} blocks done · {} in flight · {} rejected · {} pending",
                                    job.progress * 100.,
                                    requests.succeeded,
                                    requests.total,
                                    requests.in_flight,
                                    requests.rejected,
                                    requests.pending
                                )
                            }))
                        })
                        .child(div().flex_shrink_0().child(if japanese(cx) {
                            format!(
                                "{} · 反映 {} · 結果 {}",
                                job.created_at,
                                result_state_label(job.result_state, cx),
                                execution_outcome_label(job.execution_outcome.as_deref(), cx)
                            )
                        } else {
                            format!(
                                "{} · apply {} · outcome {}",
                                job.created_at,
                                result_state_label(job.result_state, cx),
                                execution_outcome_label(job.execution_outcome.as_deref(), cx)
                            )
                        })),
                );
            if job.message.is_some()
                || job.issue.is_some()
                || job.retry.is_some()
                || job.pacing.is_some()
            {
                let mut details = column()
                    .id(format!("job-details-{}", job.id))
                    .test_support()
                    .gap_1()
                    .font_features(tabular_numbers());
                if let Some(message) = &job.message {
                    details = details.child(div().flex_shrink_0().child(
                        gpui_kit::base::SelectableText::new(
                            format!("job-message-{}", job.id),
                            message.clone(),
                        ),
                    ));
                }
                if let Some(issue) = &job.issue {
                    details = details.child(
                        div()
                            .flex_shrink_0()
                            .text_color(theme.danger)
                            .child(job_issue_summary(issue, cx)),
                    );
                }
                if let Some(retry) = &job.retry {
                    let retry_state = match retry.state.as_str() {
                        "scheduled" | "waiting" => ui_text(
                            cx,
                            "待機中",
                            if retry.state == "scheduled" {
                                "Scheduled"
                            } else {
                                "Waiting"
                            },
                        ),
                        "running" => ui_text(cx, "実行中", "Running"),
                        "exhausted" => ui_text(cx, "上限到達", "Exhausted"),
                        other => other,
                    };
                    details = details.child(div().flex_shrink_0().child(if japanese(cx) {
                        format!(
                            "再試行 {} / {} · {} · 次回 {}",
                            retry.retry_number,
                            retry.max_retries,
                            retry_state,
                            retry.next_retry_at.as_deref().unwrap_or("—")
                        )
                    } else {
                        format!(
                            "Retry {} / {} · {} · next {}",
                            retry.retry_number,
                            retry.max_retries,
                            retry_state,
                            retry.next_retry_at.as_deref().unwrap_or("—")
                        )
                    }));
                }
                if let Some(pacing) = &job.pacing {
                    let next_send = pacing
                        .next_send_at
                        .as_deref()
                        .map(short_clock)
                        .unwrap_or(model.text("準備完了", "ready"));
                    let reason = if pacing.slowed {
                        model.text("混雑により延長中", "slowed by 429")
                    } else {
                        model.text("設定間隔", "configured")
                    };
                    details = details.child(div().flex_shrink_0().child(if japanese(cx) {
                        format!(
                            "次の送信 {next_send} · 送信間隔 {:.0}秒 · {reason}",
                            pacing.interval_ms as f64 / 1000.0,
                        )
                    } else {
                        format!(
                            "Next send {next_send} · interval {:.0}s · {reason}",
                            pacing.interval_ms as f64 / 1000.0,
                        )
                    }));
                }
                card = card.child(details);
            }
            if let Some(runtime) = model.ai_runtime(&job.id) {
                if let Some(live) = format_live_runtime_status(runtime, cx) {
                    card = card.child(
                        div()
                            .id(format!("job-live-status-{}", job.id))
                            .test_support()
                            .px_3()
                            .py_2()
                            .rounded(px(RADIUS_SM))
                            .bg(theme.secondary)
                            .text_size(px(13.))
                            .font_features(tabular_numbers())
                            .child(live),
                    );
                }
                if let Some(preview) = &runtime.preview {
                    let shown = runtime_preview_text(preview);
                    if !shown.is_empty() {
                        card = card.child(
                            div()
                                .id(format!("job-live-preview-{}", job.id))
                                .test_support()
                                .max_h(px(120.))
                                .overflow_y_scroll()
                                .p_2()
                                .rounded(px(RADIUS_SM))
                                .border_1()
                                .border_color(surface.card_border)
                                .text_size(px(12.))
                                .text_color(theme.muted_foreground)
                                .child(shown.to_owned()),
                        );
                    }
                }
                if !runtime.events.is_empty() {
                    let mut log_body = column().gap_1().font_features(tabular_numbers());
                    for event in runtime.events.iter().rev().take(12).rev() {
                        log_body = log_body.child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.muted_foreground)
                                .child(format_runtime_event(event, cx)),
                        );
                    }
                    card = card.child(DisclosureBox {
                        id: format!("job-live-log-{}", job.id).into(),
                        label: if japanese(cx) {
                            format!("リアルタイムログ（{} 件）", runtime.events.len())
                        } else {
                            format!("Live log ({} events)", runtime.events.len())
                        },
                        content: log_body,
                    });
                }
            }
            card.into_any_element()
        }
        ActivityRowEntry::UnboundEstimate(index) => {
            let Some(estimate) = model
                .snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.prepared_requests.get(*index))
            else {
                return div().into_any_element();
            };
            let open_view = view.clone();
            let estimate_id = estimate.id.clone();
            row()
                .flex_wrap()
                .justify_between()
                .p_3()
                .rounded(px(RADIUS_SM))
                .border_1()
                .border_color(surface.card_border)
                .bg(surface.card)
                .child(format!("{} · {}", estimate.title, estimate.model))
                .child(
                    Button::new(format!("open-estimate-{}", estimate.id))
                        .label(ui_text(cx, "送信内容を開く", "Review request"))
                        .disabled(frozen)
                        .on_click(move |_, window, cx| {
                            let id = estimate_id.clone();
                            open_view.update(cx, |this, cx| this.open_job(id, window, cx));
                        }),
                )
                .into_any_element()
        }
        ActivityRowEntry::Continuation(index) => {
            let Some(value) = ai.continuations.get(*index) else {
                return div().into_any_element();
            };
            let id = value.id.clone();
            let discard_id = id.clone();
            let resume_id = id.clone();
            let confirming = ai.discard_confirmation.as_ref() == Some(&id);
            let (discard_label, confirmation_label) = if value.quote_id.is_some() {
                (
                    ui_text(cx, "送信内容を破棄", "Discard request").to_owned(),
                    ui_text(cx, "音声も破棄", "Discard unused audio").to_owned(),
                )
            } else {
                (
                    ui_text(cx, "入力を破棄", "Discard input").to_owned(),
                    ui_text(cx, "入力を完全に破棄", "Confirm discard input").to_owned(),
                )
            };
            let current_label = if confirming {
                &confirmation_label
            } else {
                &discard_label
            };
            let media_title = model
                .snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.media.iter().find(|m| m.id == value.media_id))
                .map(|media| media.title.as_str())
                .unwrap_or(value.media_id.as_str());
            let purpose = job_kind_label(&value.kind, cx);
            let resume_view = view.clone();
            let discard_view = view.clone();
            column()
                .w_full()
                .p_3()
                .border_1()
                .border_color(surface.card_border)
                .bg(surface.card)
                .rounded(px(RADIUS_SM))
                .justify_between()
                .items_center()
                .gap_3()
                .child(div().flex_1().min_w_0().child(format!(
                    "{purpose} · {media_title} · {}–{}",
                    value.start, value.end
                )))
                .child(
                    row()
                        .gap_2()
                        .flex_shrink_0()
                        .child(
                            Button::new(format!("resume-{id}"))
                                .label(ui_text(cx, "入力から再開", "Resume input"))
                                .disabled(frozen)
                                .on_click(move |_, window, cx| {
                                    let resume_id = resume_id.clone();
                                    resume_view.update(cx, |this, cx| {
                                        this.open_continuation(resume_id, window, cx)
                                    });
                                }),
                        )
                        .child(
                            Button::new(format!("discard-{id}"))
                                .accessibility_label(current_label.clone())
                                .child(state_label(
                                    current_label.clone(),
                                    &[&discard_label, &confirmation_label],
                                ))
                                .disabled(frozen)
                                .on_click(move |_, _, cx| {
                                    let discard_id = discard_id.clone();
                                    discard_view.update(cx, |this, cx| {
                                        this.discard_continuation(discard_id, cx)
                                    });
                                }),
                        ),
                )
                .into_any_element()
        }
    }
}

impl AiView {
    pub(super) fn job_deleted(&mut self, job_id: &str, cx: &mut Context<Self>) {
        self.reviews.remove(job_id);
        self.requests
            .retain(|_, view| view.read(cx).quote_id() != Some(job_id));
        self.continuations
            .retain(|input| input.quote_id.as_deref() != Some(job_id));
        for view in self.draft_study.values() {
            view.update(cx, |view, cx| view.forget_job(job_id, cx));
        }
        if matches!(&self.panel, Some(AiPanel::Result(id)) if id == job_id)
            || matches!(&self.panel, Some(AiPanel::Request(id)) if !self.requests.contains_key(id))
        {
            self.show_list(cx);
            self.session
                .update(cx, |_, cx| cx.emit(UiEvent::CloseStudyAi));
        }
        if self.delete_job_confirmation.as_deref() == Some(job_id) {
            self.delete_job_confirmation = None;
        }
        cx.notify();
    }
    fn delete_job(&mut self, job_id: String, cx: &mut Context<Self>) {
        if self.frozen(cx) {
            return;
        }
        if self.delete_job_confirmation.as_deref() != Some(job_id.as_str()) {
            self.delete_job_confirmation = Some(job_id);
            cx.notify();
            return;
        }
        let Ok(guard) = self.store.operation() else {
            return;
        };
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let removed = job_id.clone();
        let drain = self.store.drain_inputs();
        run(
            &backend,
            cx,
            async move {
                let _guard = guard;
                drain.await?;
                commands::ai::delete_ai_job(&state, job_id)
            },
            move |this, result, cx| {
                if result.is_ok() {
                    this.job_deleted(&removed, cx);
                }
                this.error = result.err();
                this.session.update(cx, |session, cx| session.refresh(cx));
            },
        );
    }
    fn discard_continuation(&mut self, id: String, cx: &mut Context<Self>) {
        if self.frozen(cx) {
            return;
        }
        if self.discard_confirmation.as_ref() != Some(&id) {
            self.discard_confirmation = Some(id);
            cx.notify();
            return;
        }
        let gate = self.store.flush(FlushPurpose::Export);
        let store = self.store.clone();
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let removed = id.clone();
        let quote = self
            .continuations
            .iter()
            .find(|v| v.id == id)
            .and_then(|v| v.quote_id.clone());
        run(
            &backend,
            cx,
            async move {
                gate.await?;
                if let Some(quote) = quote {
                    commands::ai::discard_ai_quote(&state, quote)?;
                }
                commands::continuations::discard_ai_continuation(&state, id.clone())?;
                store.retire_continuation(&id)?;
                Ok(())
            },
            move |this, result, cx| {
                if result.is_ok() {
                    this.requests.remove(&removed);
                    for view in this.draft_study.values() {
                        view.update(cx, |view, cx| view.retire_continuation(&removed, cx));
                    }
                    this.continuations.retain(|value| value.id != removed);
                    this.activity_projection = None;
                    this.discard_confirmation = None;
                }
                this.error = result.err();
                let _ = this.store.resume();
                this.refresh(cx);
                this.notify_forms(cx);
            },
        );
        self.notify_forms(cx);
    }
}
impl AiView {
    #[cfg(test)]
    pub(super) fn activity_projections_built(&self) -> usize {
        self.activity_projections_built
    }

    fn activity_rows(&mut self, cx: &Context<Self>) -> (ActivityGroup, Rc<[ActivityRowEntry]>) {
        let model = self.session.read(cx);
        if let Some(projection) = &self.activity_projection
            && let Some(group) = self.last_group
            && self.group.is_none_or(|selected| selected == group)
            && match (&projection.snapshot, &model.snapshot) {
                (Some(previous), Some(current)) => Arc::ptr_eq(previous, current),
                (None, None) => true,
                _ => false,
            }
        {
            return (group, projection.rows.clone());
        }
        let attention = model.snapshot.as_ref().is_some_and(|s| {
            !s.prepared_requests.is_empty()
                || s.jobs
                    .iter()
                    .any(|j| ActivityGroup::job(j) == ActivityGroup::Attention)
                || !s.usage.unknown_attempts.is_empty()
        }) || !self.continuations.is_empty()
            || model
                .operations
                .iter()
                .any(|op| ActivityGroup::operation(op) == ActivityGroup::Attention);
        let active = model
            .operations
            .iter()
            .any(|op| ActivityGroup::operation(op) == ActivityGroup::Running)
            || model.snapshot.as_ref().is_some_and(|s| {
                s.jobs
                    .iter()
                    .any(|j| ActivityGroup::job(j) == ActivityGroup::Running)
            });
        let group = self.group.unwrap_or(if attention {
            ActivityGroup::Attention
        } else if active {
            ActivityGroup::Running
        } else {
            ActivityGroup::History
        });
        let mut rows = Vec::new();
        let mut children = BTreeMap::<&str, Vec<usize>>::new();
        let operation_ids: std::collections::BTreeSet<_> = model
            .operations
            .iter()
            .enumerate()
            .map(|(index, operation)| {
                if let Some(parent) = operation.parent_id.as_deref() {
                    children.entry(parent).or_default().push(index);
                }
                operation.id.as_str()
            })
            .collect();
        for (index, operation) in model.operations.iter().enumerate() {
            if ActivityGroup::operation(operation) == group
                && operation
                    .parent_id
                    .as_deref()
                    .is_none_or(|parent| !operation_ids.contains(parent))
            {
                rows.push((
                    format!("op:{}", operation.id),
                    ActivityRowEntry::Operation {
                        index,
                        children: children.remove(operation.id.as_str()).unwrap_or_default(),
                    },
                ));
            }
        }
        if let Some(snapshot) = &model.snapshot {
            if group == ActivityGroup::Attention {
                for (index, attempt) in snapshot.usage.unknown_attempts.iter().enumerate() {
                    rows.push((
                        format!("unknown:{}", attempt.id),
                        ActivityRowEntry::UnknownAttempt(index),
                    ));
                }
            }
            for (index, job) in snapshot.jobs.iter().enumerate() {
                if ActivityGroup::job(job) == group {
                    rows.push((format!("job:{}", job.id), ActivityRowEntry::Job(index)));
                }
            }
            if group == ActivityGroup::Attention {
                let bound: std::collections::BTreeSet<_> = self
                    .continuations
                    .iter()
                    .filter_map(|input| input.quote_id.as_deref())
                    .collect();
                for (index, estimate) in snapshot.prepared_requests.iter().enumerate() {
                    if !bound.contains(estimate.id.as_str()) {
                        rows.push((
                            format!("estimate:{}", estimate.id),
                            ActivityRowEntry::UnboundEstimate(index),
                        ));
                    }
                }
            }
        }
        if group == ActivityGroup::Attention {
            for (index, value) in self.continuations.iter().enumerate() {
                rows.push((
                    format!("cont:{}", value.id),
                    ActivityRowEntry::Continuation(index),
                ));
            }
        }
        let (next_keys, rows): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let rows = Rc::from(rows);
        sync_virtual_list(
            &self.list,
            &mut self.row_keys,
            next_keys,
            self.last_group != Some(group),
        );
        self.last_group = Some(group);
        self.activity_projection = Some(ActivityProjection {
            snapshot: model.snapshot.clone(),
            rows: Rc::clone(&rows),
        });
        #[cfg(test)]
        {
            self.activity_projections_built += 1;
        }
        (group, rows)
    }
}
impl Render for AiView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let detail = self.panel.as_ref().and_then(|panel| match panel {
            AiPanel::Request(id) => self
                .requests
                .get(id)
                .map(|view| view.clone().into_any_element()),
            AiPanel::Result(id) => self
                .reviews
                .get(id)
                .map(|view| view.clone().into_any_element()),
            AiPanel::Drafts(id) => self
                .draft_study
                .get(id)
                .map(|view| view.clone().into_any_element()),
        });
        if let Some(detail) = detail {
            #[cfg(feature = "e2e-test")]
            let detail = if self
                .session
                .read(cx)
                .backend
                .state
                .mock_scenario()
                .is_some()
            {
                column()
                    .size_full()
                    .child(
                        readable_text(
                            "ai-mock-notice",
                            ui_text(
                                cx,
                                "テスト用AI・外部送信なし",
                                "Test AI · no external sends",
                            ),
                        )
                        .flex_shrink_0()
                        .px_4()
                        .py_1()
                        .text_color(cx.theme().muted_foreground),
                    )
                    .child(div().flex_1().min_h(px(0.)).child(detail))
                    .into_any_element()
            } else {
                detail
            };
            return div()
                .id("ai-work-detail")
                .size_full()
                .min_w(px(0.))
                .min_h(px(0.))
                .child(detail);
        }
        let (group, row_entries) = self.activity_rows(cx);
        let theme = cx.theme().clone();
        let model = self.session.read(cx);
        let frozen = self.frozen(cx);
        let mut notices = column().gap_1();
        let mut has_notices = false;
        if let Some(error) = self.error.as_ref().or(self.store.error().as_ref()) {
            has_notices = true;
            notices = notices.child(div().text_color(theme.danger).child(error.clone()));
        }
        if let Some(notice) = self.store.notice() {
            has_notices = true;
            notices = notices.child(notice);
        }
        if let Some(snapshot) = &model.snapshot {
            let usage = &snapshot.usage;
            if group == ActivityGroup::History {
                has_notices = true;
                let text = format!("Vertex AI · {}", usage_summary(&usage.totals, cx));
                notices = notices.child(
                    div()
                        .id("ai-usage-vertex")
                        .test_support()
                        .aria_label(text.clone())
                        .font_features(tabular_numbers())
                        .child(text),
                );
            }
            let unknown_count = usage.unknown_attempts.len();
            if group == ActivityGroup::Attention && unknown_count > 1 {
                has_notices = true;
                let view = cx.entity();
                let label = locale_format!(
                    cx,
                    "Vertex AI の結果不明 {} 件の利用明細を確認した",
                    "Acknowledge all {} unknown outcomes for Vertex AI",
                    unknown_count
                );
                notices = notices.child(
                    unknown_ack_all_button(
                        "unknown-ack-all-vertex",
                        label,
                        frozen,
                        false,
                        move |_, cx| {
                            view.update(cx, |this, cx| this.resolve_all_unknown(cx));
                        },
                    )
                    .self_start(),
                );
            }
        }
        let empty_text = model.text(
            match group {
                ActivityGroup::Attention => "確認が必要な処理はありません。",
                ActivityGroup::Running => "実行中の処理はありません。",
                ActivityGroup::History => "完了した処理はまだありません。",
            },
            match group {
                ActivityGroup::Attention => "Nothing needs your attention.",
                ActivityGroup::Running => "No work is running.",
                ActivityGroup::History => "No completed work yet.",
            },
        );
        let tabs = row().flex_wrap().gap_1().px_3().children(
            [
                (
                    ActivityGroup::Attention,
                    "activity-tab-attention",
                    model.text("要確認", "Needs attention"),
                ),
                (
                    ActivityGroup::Running,
                    "activity-tab-running",
                    model.text("実行中", "Running"),
                ),
                (
                    ActivityGroup::History,
                    "activity-tab-history",
                    model.text("履歴", "History"),
                ),
            ]
            .into_iter()
            .map(|(tab, id, label)| {
                Button::new(id)
                    .label(label.to_owned())
                    .toggled(group == tab)
                    .when(group == tab, |button| button.primary())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.group = Some(tab);
                        cx.notify();
                    }))
            }),
        );
        let view = cx.entity();
        div()
            .id("ai-activity")
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(tabs)
            .when(has_notices, |container| {
                container.child(column().flex_shrink_0().px_3().pt_1().child(notices))
            })
            .child(if row_entries.is_empty() {
                div()
                    .flex_1()
                    .px_3()
                    .py_3()
                    .child(empty_text)
                    .into_any_element()
            } else {
                keyboard_list(
                    "ai-activity-scroll",
                    localized(cx, "AI依頼と処理 / AI requests and operations"),
                    &self.list,
                    window,
                    cx,
                )
                .relative()
                .flex()
                .flex_col()
                .min_h_0()
                .flex_1()
                .child(
                    gpui_kit::list(self.list.clone(), move |index, _window, cx| {
                        let Some(entry) = row_entries.get(index) else {
                            return div().into_any_element();
                        };
                        div()
                            .w_full()
                            .px_3()
                            .when(index == 0, |row| row.pt_2())
                            .pb_3()
                            .child(render_activity_row(entry, &view, cx))
                            .into_any_element()
                    })
                    .size_full(),
                )
                .child(
                    Scrollbar::vertical_list("ai-activity-scrollbar", &self.list)
                        .view(cx.entity_id()),
                )
                .into_any_element()
            })
    }
}
struct DisclosureBox {
    id: gpui_kit::SharedString,
    label: String,
    content: gpui_kit::Div,
}
impl IntoElement for DisclosureBox {
    type Element = gpui_kit::ViewElement<Self>;
    fn into_element(self) -> Self::Element {
        gpui_kit::ViewElement::new(self)
    }
}
impl gpui_kit::RenderOnce for DisclosureBox {
    fn render(self, window: &mut Window, cx: &mut gpui_kit::App) -> impl IntoElement {
        let state = window.use_keyed_state(
            (gpui_kit::ElementId::from(self.id.clone()), "open"),
            cx,
            |_, _| false,
        );
        let open = *state.read(cx);
        gpui_kit::component::accordion::Accordion::new(self.id)
            .w_full()
            .h_auto()
            .flex_shrink_0()
            .item(|item| item.title(self.label).open(open).child(self.content))
            .on_toggle_click(move |indices, _, cx| {
                state.update(cx, |open, cx| {
                    *open = indices.contains(&0);
                    cx.notify();
                });
            })
    }
}
fn quote_blocks(
    subtitles: &QuoteSubtitles,
    count: usize,
    selection: std::ops::Range<u64>,
    japanese: bool,
) -> String {
    let blocks = if japanese {
        format!("{count} ブロック")
    } else if count == 1 {
        "1 block".into()
    } else {
        format!("{count} blocks")
    };
    if subtitles.targets.is_none() {
        return blocks;
    }
    let summary = |ja: &str, en: &str, span: Option<&SubtitleSpan>| {
        let n = span.map_or(0, |s| s.count);
        let mut line = if japanese {
            format!("{ja} {n} 件")
        } else {
            format!("{en} · {n}")
        };
        if let Some(span) = span {
            line.push_str(&format!(
                " · {}–{}",
                policy::timestamp(span.start_ms),
                policy::timestamp(span.end_ms)
            ));
            if span.start_ms < selection.start || span.end_ms > selection.end {
                line.push_str(if japanese {
                    "（選択時間外を含む）"
                } else {
                    " (includes time outside selection)"
                });
            }
        }
        line
    };
    let targets = summary("対象字幕", "Target subtitles", subtitles.targets.as_ref());
    let context = summary(
        "前後の字幕",
        "Surrounding subtitles",
        subtitles.surrounding.as_ref(),
    );
    let repeats = match (count > 1, japanese) {
        (true, true) => "（字幕は延べ件数）",
        (true, false) => " (counts include repeats across blocks)",
        _ => "",
    };
    format!("{blocks}{repeats}\n{targets}\n{context}")
}

fn subtitle_scope(
    id: &'static str,
    label: String,
    quote: &AiQuote,
    subtitles: &QuoteSubtitles,
    count: usize,
    cx: &gpui_kit::App,
) -> DescriptionItem {
    let summary = quote_blocks(subtitles, count, quote.start_ms..quote.end_ms, japanese(cx));
    let mut value = column().gap_1().child(readable_text(id, summary));
    if !subtitles.blocks.is_empty() {
        value = value.child(SubtitleDetails {
            id,
            title: label.clone(),
            quote_id: quote.id.clone(),
            blocks: subtitles.blocks.clone(),
        });
    }
    DescriptionItem::new(readable_text(format!("{id}-label"), label).into_any_element())
        .value(value.into_any_element())
}

#[derive(gpui_kit::IntoElement)]
struct SubtitleDetails {
    id: &'static str,
    title: String,
    quote_id: String,
    blocks: Arc<[Arc<SubtitleBlock>]>,
}

impl gpui_kit::RenderOnce for SubtitleDetails {
    fn render(self, window: &mut Window, cx: &mut gpui_kit::App) -> impl IntoElement {
        let Self {
            id,
            title,
            quote_id,
            blocks,
        } = self;
        let state =
            window.use_keyed_state(format!("{id}-{quote_id}-{}", blocks.len()), cx, |_, _| {
                false
            });
        let open = *state.read(cx);
        let toggle = format!("{id}-toggle");
        let content = column().gap_1().child(
            Button::new(toggle.clone())
                .accessibility_id(toggle)
                .self_start()
                .small()
                .icon(if open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .label(ui_text(cx, "字幕の詳細", "Subtitle details"))
                .accessibility_label(locale_format!(
                    cx,
                    "{title} · 字幕の詳細",
                    "{title} · Subtitle details"
                ))
                .aria_expanded(open)
                .on_click(move |_, _, cx| {
                    state.update(cx, |open, cx| {
                        *open = !*open;
                        cx.notify();
                    });
                }),
        );
        if !open {
            return content;
        }
        let list = window
            .use_keyed_state(
                format!("{id}-list-{quote_id}-{}", blocks.len()),
                cx,
                |_, _| {
                    gpui_kit::ListState::new(blocks.len(), gpui_kit::ListAlignment::Top, px(100.))
                },
            )
            .read(cx)
            .clone();
        content.child(
            keyboard_list(format!("{id}-list"), title, &list, window, cx)
                .relative()
                .w_full()
                .h(px(232.))
                .flex_shrink_0()
                .child(
                    gpui_kit::list(list.clone(), move |index, _, cx| {
                        let block = &blocks[index];
                        let number = block.ordinal + 1;
                        let mut lines = column().gap_2().p_2().pr_4().child(
                            readable_text(
                                format!("{id}-{number}"),
                                locale_format!(cx, "ブロック {number}", "Block {number}"),
                            )
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD),
                        );
                        for (key, label, cues) in [
                            (
                                "target",
                                ui_text(cx, "対象字幕", "Target subtitle"),
                                &block.targets,
                            ),
                            (
                                "context",
                                ui_text(cx, "前後の字幕", "Surrounding subtitle"),
                                &block.surrounding,
                            ),
                        ] {
                            for (index, cue) in cues.iter().enumerate() {
                                lines = lines.child(readable_text(
                                    format!("{id}-{number}-{key}-{}", index + 1),
                                    format!(
                                        "{label} · {}–{}\n{}",
                                        policy::timestamp(cue.start_ms),
                                        policy::timestamp(cue.end_ms),
                                        cue.text
                                    ),
                                ));
                            }
                        }
                        lines.into_any_element()
                    })
                    .size_full(),
                )
                .child(
                    Scrollbar::vertical_list(format!("{id}-scrollbar"), &list)
                        .view(window.current_view()),
                ),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkStage {
    Send,
    Running,
    Results,
}
impl WorkStage {
    const ALL: [(Self, &'static str, u8); 3] = [
        (Self::Send, "ai-stage-send", 1),
        (Self::Running, "ai-stage-running", 2),
        (Self::Results, "ai-stage-results", 3),
    ];
    fn navigation(
        self,
        available: impl Fn(Self) -> bool + 'static,
        completed: impl Fn(Self) -> bool + 'static,
        select: impl Fn(Self, &mut gpui_kit::App) + Clone + 'static,
    ) -> impl IntoElement {
        gpui_kit::container_query(move |size, _, cx| {
            let compact = size.width < px(320.);
            let theme = cx.theme();
            let surface = surfaces(cx);
            let mut items = row().size_full().items_center().gap_1();
            for (index, (stage, id, number)) in Self::ALL.into_iter().enumerate() {
                if index > 0 {
                    let prev_stage = Self::ALL[index - 1].0;
                    let connector_done = completed(prev_stage) || prev_stage == self;
                    items = items.child(
                        div()
                            .h(px(1.))
                            .w(px(if compact { 6. } else { 14. }))
                            .flex_shrink_0()
                            .bg(if connector_done {
                                theme.primary.opacity(0.5)
                            } else {
                                surface.control_edge
                            }),
                    );
                }
                let current = stage == self;
                let done = completed(stage);
                let name = stage.label(cx);
                let full = format!("{number} {name}");
                let select = select.clone();
                let badge = row()
                    .size(px(18.))
                    .flex_shrink_0()
                    .justify_center()
                    .items_center()
                    .rounded_full()
                    .font_features(tabular_numbers())
                    .text_size(px(11.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .when(current, |el| {
                        el.bg(theme.primary_foreground.opacity(0.22))
                            .text_color(theme.primary_foreground)
                            .child(number.to_string())
                    })
                    .when(!current && done, |el| {
                        el.bg(theme.accent)
                            .border_1()
                            .border_color(surface.accent_edge)
                            .text_color(theme.primary)
                            .child(Icon::new(IconName::Check).size(px(11.)))
                    })
                    .when(!current && !done, |el| {
                        el.bg(surface.control_face)
                            .border_1()
                            .border_color(surface.control_edge)
                            .text_color(theme.muted_foreground)
                            .child(number.to_string())
                    });
                items = items.child(
                    Button::new(id)
                        .accessibility_id(id)
                        .accessibility_label(full.clone())
                        .when(compact, |button| button.tooltip(full))
                        .child(
                            row()
                                .items_center()
                                .gap_1p5()
                                .child(badge)
                                .when(!compact || current, |r| r.child(name)),
                        )
                        .toggled(current)
                        .when(current, |button| button.primary())
                        .disabled(!available(stage))
                        .on_click(move |_, _, cx| select(stage, cx)),
                );
            }
            items
        })
        .h(px(32.))
        .flex_shrink_0()
    }
    fn label(self, cx: &gpui_kit::App) -> &'static str {
        match self {
            Self::Send => ui_text(cx, "送信内容", "Request"),
            Self::Running => ui_text(cx, "処理中", "Processing"),
            Self::Results => ui_text(cx, "結果", "Results"),
        }
    }
}
fn paid_action(kind: &str, focus: Option<&str>, cx: &gpui_kit::App) -> String {
    match kind {
        "transcribe" => ui_text(cx, "有料で字幕を作る", "Create subtitles (paid)"),
        "translate" => ui_text(cx, "有料で翻訳する", "Translate (paid)"),
        "recommend" => ui_text(cx, "有料で場面を探す", "Find scenes (paid)"),
        "examples" => ui_text(cx, "有料で用例を探す", "Find examples (paid)"),
        "study" => ui_text(cx, "有料で訳と使い方を生成", "Generate notes (paid)"),
        _ if focus.is_some_and(|term| !term.trim().is_empty()) => {
            ui_text(cx, "有料で解説する", "Explain phrase (paid)")
        }
        _ => ui_text(cx, "有料で表現を探す", "Find phrases (paid)"),
    }
    .to_owned()
}

fn close_detail(session: &mut Session, media_id: Option<&str>, cx: &mut Context<Session>) {
    if media_id.is_some_and(|id| {
        session
            .snapshot
            .as_ref()
            .is_some_and(|s| s.media.iter().any(|m| m.id == id))
    }) {
        cx.emit(UiEvent::CloseStudyAi);
    } else {
        session.navigate(Route::Activity, cx);
    }
}

fn usage_summary(usage: &surtitle_ai::UsageTotals, cx: &gpui_kit::App) -> String {
    let mut parts = vec![locale_format!(
        cx,
        "送信 {} 回",
        "{} sends",
        usage.started_sends
    )];
    if usage.token_reports > 0 {
        parts.push(locale_format!(
            cx,
            "報告済みトークン 入力 {}・出力 {}",
            "Reported tokens {} input, {} output",
            usage.input_tokens,
            usage.output_tokens
        ));
    }
    if usage.unreported_sends > 0 {
        parts.push(locale_format!(
            cx,
            "使用量の報告なし {} 件",
            "Usage not reported for {} responses",
            usage.unreported_sends
        ));
    }
    parts.join(" · ")
}

fn readable_text(
    id: impl Into<gpui_kit::SharedString>,
    value: impl Into<gpui_kit::SharedString>,
) -> impl IntoElement + gpui_kit::Styled {
    let id = id.into();
    let value = value.into();
    div()
        .id(id.clone())
        .test_support()
        .role(gpui_kit::accesskit::Role::Label)
        .accessibility_id(id)
        .aria_value(value.clone())
        .child(value)
}

fn heading(id: &'static str, title: String) -> impl IntoElement + gpui_kit::Styled {
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::accesskit::Role::Heading)
        .accessibility_id(id)
        .aria_level(2)
        .aria_label(title.clone())
        .child(title)
}

trait RequestFacts {
    fn fact(self, id: &'static str, label: String, value: String) -> Self;
}
impl RequestFacts for DescriptionList {
    fn fact(self, id: &'static str, label: String, value: String) -> Self {
        self.item(
            readable_text(format!("{id}-label"), label).into_any_element(),
            readable_text(id, value).into_any_element(),
            1,
        )
    }
}

pub(super) fn approved_quote_content(
    quote: &AiQuote,
    scope: &crate::application::ai::ApprovedQuoteScope,
    cx: &gpui_kit::App,
) -> gpui_kit::Div {
    let label = |ja: &str, en: &str| {
        if japanese(cx) {
            ja.to_owned()
        } else {
            en.to_owned()
        }
    };
    let mut details = DescriptionList::vertical()
        .columns(1)
        .label_width(px(190.))
        .small()
        .child(subtitle_scope(
            "ai-approved-scope",
            if scope.approval_recorded {
                label("承認した対象", "Approved scope")
            } else {
                label("当初の計画全体", "Original plan")
            },
            quote,
            &scope.subtitles,
            scope.request_count,
            cx,
        ))
        .child(subtitle_scope(
            "ai-approved-remaining",
            label("現在の未完了分", "Currently unfinished"),
            quote,
            &quote.subtitles,
            quote.request_count,
            cx,
        ))
        .fact(
            "ai-approved-destination",
            label("サービス・モデル・地域", "Provider, model and location"),
            format!("Vertex AI · {} · {}", quote.model, quote.location),
        )
        .fact(
            "ai-approved-range",
            label("選択した時間範囲", "Selected time range"),
            format!(
                "{}–{}",
                policy::timestamp(quote.start_ms),
                policy::timestamp(quote.end_ms)
            ),
        );
    if let Some(code) = quote.translation_target.as_deref() {
        details = details.fact(
            "ai-approved-target-language",
            label("翻訳先", "Translation language"),
            super::style::language_name(code, japanese(cx)),
        );
    }
    if scope.approval_recorded {
        details = details.fact(
            "ai-approved-retries",
            label(
                "各ブロックの429再試行上限",
                "Approved 429 retries per block",
            ),
            scope.max_retries.to_string(),
        );
    }
    if scope.plan_request_count != scope.request_count {
        details = details.child(subtitle_scope(
            "ai-approved-plan",
            label("当初の計画全体", "Original plan"),
            quote,
            &scope.plan_subtitles,
            scope.plan_request_count,
            cx,
        ));
    }
    if scope.send_duration_ms > 0 {
        details = details.fact(
            "ai-approved-audio",
            label("送信対象の音声", "Approved audio"),
            format!(
                "{:.2} {}",
                scope.send_duration_ms as f64 / 60_000.,
                label("分", "min")
            ),
        );
    }
    if quote.total_output_tokens > 0 {
        details = details.fact(
            "ai-approved-output",
            label("出力トークン上限", "Output token limit"),
            scope.total_output_tokens.to_string(),
        );
    }
    div().font_features(tabular_numbers()).child(details)
}

pub(super) fn quote_content(quote: &AiQuote, cx: &gpui_kit::App) -> gpui_kit::Div {
    let text = |ja: &str, en: &str| {
        if japanese(cx) {
            ja.to_string()
        } else {
            en.to_string()
        }
    };
    let media_title = cx
        .try_global::<AiSession>()
        .and_then(|session| session.0.read(cx).snapshot.as_ref())
        .and_then(|snapshot| {
            snapshot
                .media
                .iter()
                .find(|media| media.id == quote.media_id)
        })
        .map(|media| media.title.clone())
        .unwrap_or_else(|| text("元の教材が見つかりません", "Source media is unavailable"));
    let payload_label = match quote.kind.as_str() {
        "transcribe" => text("音声", "Audio"),
        "translate" | "vocabulary" | "explanation" | "recommend" | "study" => {
            text("字幕の本文", "Subtitle text")
        }
        "examples" => text("字幕とカードの内容", "Subtitles and card details"),
        other => other.into(),
    };
    let apply_label = match (quote.kind.as_str(), quote.apply_policy) {
        ("translate", _) => text(
            "元の字幕に翻訳を反映",
            "Apply translations to the matching subtitles",
        ),
        ("recommend", _) => text(
            "判定後に学ぶ場面を選択",
            "Choose scenes after classification",
        ),
        ("examples", _) => text(
            "確認した用例だけカードに追加",
            "Add only examples you confirm",
        ),
        ("study", _) => text(
            "訳と使い方を確認して学習ノートに保存",
            "Check the translation and usage, then save to your notebook",
        ),
        ("vocabulary" | "explanation", _) => text(
            "届いた提案を確認して候補に保存",
            "Review suggestions and save the ones you choose",
        ),
        (_, surtitle_ai::TranscriptApplyPolicy::Manual) => text(
            "受信した結果を手動で確認して反映",
            "Review received results before applying",
        ),
        (_, surtitle_ai::TranscriptApplyPolicy::Auto) => text(
            "受信した字幕を自動表示",
            "Apply received subtitles automatically",
        ),
    };
    let mut summary_list = DescriptionList::vertical()
        .columns(1)
        .small()
        .fact(
            "ai-request-destination",
            text("送信先・モデル", "Destination and model"),
            format!("Vertex AI · {} · {}", quote.model, quote.location),
        )
        .fact(
            "ai-request-material",
            if quote.subtitles.targets.is_some() {
                text("選択した時間範囲", "Selected time range")
            } else {
                text("送信する内容", "Material to send")
            },
            format!(
                "{} · {}–{}",
                payload_label,
                policy::timestamp(quote.start_ms),
                policy::timestamp(quote.end_ms)
            ),
        )
        .fact(
            "ai-request-media",
            text("対象の教材", "Source media"),
            media_title,
        );
    if let Some(term) = quote
        .focus_term
        .clone()
        .filter(|term| !term.trim().is_empty())
    {
        summary_list = summary_list.fact(
            "ai-request-phrase",
            text("解説する表現", "Phrase to explain"),
            term,
        );
    }
    if quote.subtitles.targets.is_some() {
        summary_list = summary_list.child(subtitle_scope(
            "ai-request-blocks",
            if matches!(quote.kind.as_str(), "recommend" | "examples" | "study") {
                text(
                    "送信する原文と出典の時刻",
                    "Text to send and source timestamps",
                )
            } else {
                text("今回送信する字幕と時刻", "Subtitle text and timing to send")
            },
            quote,
            &quote.subtitles,
            quote.request_count,
            cx,
        ));
    }
    summary_list = summary_list
        .fact(
            "ai-request-policy",
            text("反映方針", "Apply policy"),
            apply_label,
        )
        .fact(
            "ai-request-expires",
            text("送信内容の有効期限", "Confirmation expires"),
            quote.expires_at.clone(),
        );
    let summary = row()
        .flex_wrap()
        .gap_3()
        .when_some(quote.translation_target.as_deref(), |row, code| {
            let language = super::style::language_name(code, japanese(cx));
            row.child(readable_text(
                "ai-request-target-language",
                locale_format!(cx, "翻訳先 {language}", "Translate into {language}"),
            ))
        })
        .child(readable_text(
            "ai-request-limit",
            locale_format!(
                cx,
                "最大 {} 回送信（通常 {} 回・再試行込み）",
                "Up to {} sends including retries ({} planned)",
                quote.maximum_request_count,
                quote.request_count
            ),
        ));
    let mut content = column().gap_2().child(summary).child(summary_list);
    if quote.kind == "transcribe" {
        content = content.child(readable_text(
            "ai-request-audio",
            locale_format!(
                cx,
                "送信する音声 {}（再試行込み最大 {}）",
                "Audio to send {} (up to {} with retries)",
                policy::progress_time(quote.send_duration_ms),
                policy::progress_time(quote.maximum_send_duration_ms)
            ),
        ));
    }
    if quote.total_output_tokens > 0 {
        content = content.child(readable_text(
            "ai-request-output",
            locale_format!(
                cx,
                "出力トークン上限 {} / ブロック、合計 {}（再試行込み {}）",
                "Output tokens up to {} per block, {} total ({} including retries)",
                quote.max_output_tokens,
                quote.total_output_tokens,
                quote.maximum_total_output_tokens
            ),
        ));
    }
    if let Some(retry) = &quote.retry_policy {
        content = content.child(readable_text(
            "ai-request-retry",
            locale_format!(
                cx,
                "混雑時（429）の再試行は各ブロック最大 {} 回です。",
                "On rate limits (429), each block can retry up to {} times.",
                retry.max_retries
            ),
        ));
    }
    if quote.skipped_unusable_cues > 0 {
        content = content.child(readable_text(
            "ai-request-excluded",
            locale_format!(
                cx,
                "対象外の字幕 {} 件",
                "{} subtitles excluded",
                quote.skipped_unusable_cues
            ),
        ));
    }
    for (ix, warning) in quote.warnings.iter().enumerate() {
        content = content.child(Alert::warning(("quote-warning", ix), warning.clone()).small());
    }
    if let Some(reason) = quote.blocked_reason.as_ref().filter(|_| !quote.can_approve) {
        content =
            content.child(Alert::error("quote-blocked-reason", localized(cx, reason)).small());
    }
    if surtitle_core::datetime::parse_rfc3339(&quote.expires_at)
        .is_ok_and(|expiry| expiry <= time::OffsetDateTime::now_utc())
    {
        content = content.child(
            Alert::error(
                "quote-expired",
                text(
                    "送信内容の有効期限が切れました。更新してから承認してください。",
                    "This confirmation expired. Refresh the request before sending.",
                ),
            )
            .small(),
        );
    }
    content
}
#[cfg(test)]
mod navigation_tests {
    use super::*;
    use gpui_kit::{TestAppContext, base::Root, test::TestWindowExt};

    #[cfg(feature = "e2e-test")]
    #[gpui_kit::test]
    fn approval_discloses_surrounding_subtitles_before_sending(cx: &mut TestAppContext) {
        use crate::application::{
            Services,
            ai::{QuoteRequest, fixtures},
        };

        struct Confirmation(AiQuote);
        impl Render for Confirmation {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                quote_content(&self.0, cx)
            }
        }

        let directory = tempfile::tempdir().unwrap();
        let state = Services::open(directory.path().to_owned()).unwrap();
        fixtures::configure_offline_translation(&state).unwrap();
        fixtures::seed_saved_translation(&state).unwrap();
        let quote = crate::runtime::test_runtime()
            .block_on(commands::ai::create_quote(
                &state,
                QuoteRequest {
                    example_card_id: None,
                    source_cue_ids: vec!["e2e-ai-recovery-1".into()],
                    ai_configuration_generation: None,
                    media_id: "e2e-ai-recovery".into(),
                    kind: "translate".into(),
                    start_ms: 0,
                    end_ms: 1000,
                    focus_term: None,
                    model: None,
                },
            ))
            .unwrap();
        assert!(quote.can_approve);
        cx.update(|app| {
            gpui_kit::init(app);
            crate::ui::style::init(app);
        });
        let (_, visual) = cx.add_window_view(|window, cx| {
            let confirmation = cx.new(|_| Confirmation(quote));
            Root::new(confirmation, window, cx)
        });
        visual.update(|window, app| {
            window.render_frame(app);
            assert_eq!(
                window.find("ai-request-blocks").value(),
                Some("1 ブロック\n対象字幕 1 件 · 00:00:00.000–00:00:01.000\n前後の字幕 1 件 · 00:00:01.000–00:00:02.000（選択時間外を含む）")
            );
            let extra = "ai-request-blocks-1-context-1";
            assert!(window.try_find(extra).is_none());
            window.click("ai-request-blocks-toggle", app);
            window.render_frame(app);
            assert_eq!(
                window.find("ai-request-blocks-1-target-1").value(),
                Some("対象字幕 · 00:00:00.000–00:00:01.000\nHello.")
            );
            assert_eq!(
                window.find(extra).value(),
                Some("前後の字幕 · 00:00:01.000–00:00:02.000\nSee you tomorrow.")
            );
            window.click("ai-request-blocks-toggle", app);
            window.render_frame(app);
            assert!(window.try_find(extra).is_none());
        });
    }

    #[gpui_kit::test]
    fn subtitle_details_scroll_to_the_last_block_by_keyboard(cx: &mut TestAppContext) {
        struct Preview(Arc<[Arc<SubtitleBlock>]>);
        impl Render for Preview {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                SubtitleDetails {
                    id: "preview",
                    title: "Subtitles".into(),
                    quote_id: "large".into(),
                    blocks: self.0.clone(),
                }
            }
        }
        cx.update(|app| {
            gpui_kit::init(app);
            crate::ui::style::init(app);
        });
        let blocks = (0..5000)
            .map(|ordinal| {
                Arc::new(SubtitleBlock {
                    ordinal,
                    targets: vec![surtitle_ai::SourceCue {
                        id: ordinal.to_string(),
                        start_ms: u64::from(ordinal) * 1000,
                        end_ms: u64::from(ordinal + 1) * 1000,
                        text: format!("Line {ordinal}"),
                    }],
                    surrounding: Vec::new(),
                })
            })
            .collect();
        let (_, visual) = cx.add_window_view(|window, cx| {
            let preview = cx.new(|_| Preview(blocks));
            Root::new(preview, window, cx)
        });
        visual.update(|window, app| {
            window.render_frame(app);
            window.click("preview-toggle", app);
            window.render_frame(app);
            assert!(window.find("preview-1-target-1").visible());
            assert!(window.try_find("preview-5000-target-1").is_none());
            for _ in 0..3 {
                if window.find("preview-list").focused() == Some(true) {
                    break;
                }
                window.press("tab", app);
                window.render_frame(app);
            }
            assert_eq!(window.find("preview-list").focused(), Some(true));
            window.press("end", app);
            window.render_frame(app);
            assert!(window.find("preview-5000-target-1").visible());
            window.press("home", app);
            window.render_frame(app);
            assert!(window.find("preview-1-target-1").visible());
        });
    }

    struct Panel {
        width: f32,
        stage: WorkStage,
    }
    impl Render for Panel {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let view = cx.entity().downgrade();
            column().w(px(self.width)).child(self.stage.navigation(
                |_| true,
                |stage| stage == WorkStage::Send,
                move |target, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.stage = target;
                        cx.notify();
                    });
                },
            ))
        }
    }

    #[gpui_kit::test]
    fn narrow_panel_keeps_all_stages_named_and_directly_reachable(cx: &mut TestAppContext) {
        cx.update(|app| {
            gpui_kit::init(app);
            crate::ui::style::init(app);
        });
        let mut result_widths = Vec::new();
        for width in [480., 240.] {
            let (_, visual) = cx.add_window_view(|window, cx| {
                let panel = cx.new(|_| Panel {
                    width,
                    stage: WorkStage::Running,
                });
                Root::new(panel, window, cx)
            });
            visual.update(|window, app| {
                window.render_frame(app);
                let first = window.find("ai-stage-send");
                let second = window.find("ai-stage-running");
                let last = window.find("ai-stage-results");
                assert_eq!(first.label(), Some("1 送信内容"));
                assert_eq!(second.label(), Some("2 処理中"));
                assert_eq!(last.label(), Some("3 結果"));
                assert_eq!(second.checked(), Some(true));
                assert_eq!(first.bounds().top(), last.bounds().top());
                assert!(last.bounds().right() - first.bounds().left() <= px(width));
                result_widths.push(last.bounds().size.width);
                window.click("ai-stage-results", app);
                window.render_frame(app);
                assert_eq!(window.find("ai-stage-results").label(), Some("3 結果"));
                assert_eq!(window.find("ai-stage-results").checked(), Some(true));
            });
        }
        assert!(result_widths[1] < result_widths[0]);
    }
}

#[cfg(test)]
mod locale_tests {
    use super::*;
    #[test]
    fn approved_single_block_and_finished_work_have_distinct_labels() {
        let subtitles = QuoteSubtitles {
            targets: Some(SubtitleSpan {
                count: 2,
                start_ms: 0,
                end_ms: 2000,
            }),
            ..Default::default()
        };
        assert_eq!(
            quote_blocks(&subtitles, 1, 0..2000, false),
            "1 block\nTarget subtitles · 2 · 00:00:00.000–00:00:02.000\nSurrounding subtitles · 0"
        );
        assert_eq!(
            quote_blocks(&subtitles, 1, 0..2000, true),
            "1 ブロック\n対象字幕 2 件 · 00:00:00.000–00:00:02.000\n前後の字幕 0 件"
        );
        assert_eq!(
            quote_blocks(&QuoteSubtitles::default(), 0, 0..2000, false),
            "0 blocks"
        );
    }
    #[test]
    fn language_selection_preserves_units_english_slashes_and_checked_state() {
        assert_eq!(
            localized_label(true, "音声の長さ / 1区間 / Audio duration per range"),
            "音声の長さ / 1区間"
        );
        assert_eq!(
            localized_label(
                false,
                "出力の要求毎・合計・最大 / Output per request / total / maximum"
            ),
            "Output per request / total / maximum"
        );
        assert_eq!(
            localized_label(false, "✓ 対象を確認済み / Scope reviewed"),
            "✓ Scope reviewed"
        );
        assert_eq!(
            localized_label(true, "✓ 対象を確認済み / Scope reviewed"),
            "✓ 対象を確認済み"
        );
        assert_eq!(
            localized_label(false, "quote-id / digest"),
            "quote-id / digest"
        );
    }
}
