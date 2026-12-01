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
    session::{Route, Session, UiEvent, run},
    style::{column, job_status_tone, row, state_label, status_tag, tabular_numbers},
};
use crate::{
    application::{ai::AiQuote, continuations::AiContinuation, operations::OperationProgress},
    commands,
};
use gpui_kit::component::{
    ActiveTheme, Sizable, alert::Alert, button::ButtonVariants, description_list::DescriptionList,
    progress::Progress,
};
use gpui_kit::{
    AppContext, Context, Entity, IntoElement, Subscription, Window, div, prelude::*, px,
};
use persistence::Persistence;
use request::RequestDialog;
use review::ReviewDialog;
use std::collections::BTreeMap;
fn can_remove_job(job: &crate::application::ai::JobSummary) -> bool {
    job.request_counts.in_flight == 0
        && !matches!(job.status.as_str(), "running" | "queued" | "unknown")
}
struct AiSession(Entity<Session>);
impl gpui_kit::Global for AiSession {}
fn japanese(cx: &gpui_kit::App) -> bool {
    cx.try_global::<AiSession>().is_none_or(|session| {
        session
            .0
            .read(cx)
            .snapshot
            .as_ref()
            .is_none_or(|snapshot| snapshot.settings.locale == "ja")
    })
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
pub(super) fn provider_name(provider: surtitle_core::AiProvider) -> &'static str {
    match provider {
        surtitle_core::AiProvider::Vertex => "Vertex AI",
        surtitle_core::AiProvider::Openai => "OpenAI",
    }
}
pub(super) fn job_kind_label(kind: &str, cx: &gpui_kit::App) -> String {
    localized(
        cx,
        match kind {
            "transcribe" => "文字起こし / Transcription",
            "translate" => "翻訳 / Translation",
            "vocabulary" => "語彙・解説 / Vocabulary and explanation",
            other => other,
        },
    )
}
pub(super) fn job_status_label(status: &str, cx: &gpui_kit::App) -> String {
    localized(
        cx,
        match status {
            "queued" => "開始待ち / Queued",
            "running" => "実行中 / Running",
            "paused" => "一時停止 / Paused",
            "completed" => "完了 / Completed",
            "failed" => "失敗 / Failed",
            "cancelled" => "中止 / Cancelled",
            "unknown" => "結果不明 / Unknown outcome",
            other => other,
        },
    )
}
pub(super) fn result_state_label(
    state: crate::application::ai::JobResultState,
    cx: &gpui_kit::App,
) -> String {
    use crate::application::ai::JobResultState;
    localized(
        cx,
        match state {
            JobResultState::Applied => "反映済み / Applied",
            JobResultState::AppliedWithWarnings => "警告付きで反映済み / Applied with warnings",
            JobResultState::Ready => "確認待ち / Ready for review",
            JobResultState::Received => "受信済み / Received",
            JobResultState::None => "保存した結果なし / No saved results",
        },
    )
}
pub(super) fn execution_outcome_label(outcome: Option<&str>, cx: &gpui_kit::App) -> String {
    localized(
        cx,
        match outcome {
            None => "未確定 / Pending",
            Some("running") => "実行中 / Running",
            Some("complete" | "completed" | "succeeded") => "完了 / Completed",
            Some("partial") => "一部完了 / Partial",
            Some("stopped") => "停止 / Stopped",
            Some("failed") => "失敗 / Failed",
            Some("cancelled") => "中止 / Cancelled",
            Some("unknown") => "結果不明 / Unknown",
            Some(other) => other,
        },
    )
}
pub(super) fn timing_precision_label(precision: &str, cx: &gpui_kit::App) -> String {
    localized(
        cx,
        match precision {
            "word" => "単語時刻 / Word timing",
            "cue" => "字幕時刻 / Cue timing",
            "source_block" => "時刻未確定（送信音声の範囲） / Untimed (submitted audio range)",
            other => other,
        },
    )
}
pub(super) fn range_source_label(
    source: surtitle_ai::TranscriptRangeSource,
    cx: &gpui_kit::App,
) -> String {
    localized(
        cx,
        match source {
            surtitle_ai::TranscriptRangeSource::Provider => "AI応答 / Provider",
            surtitle_ai::TranscriptRangeSource::LocalReparse => "ローカル再解析 / Local reparse",
            surtitle_ai::TranscriptRangeSource::Manual => "手動修正 / Manual",
            surtitle_ai::TranscriptRangeSource::Unresolved => "未確定 / Unresolved",
        },
    )
}
pub(super) fn transcript_result_state_label(
    state: surtitle_ai::TranscriptResultState,
    cx: &gpui_kit::App,
) -> String {
    localized(
        cx,
        match state {
            surtitle_ai::TranscriptResultState::Pending => "待機中 / Pending",
            surtitle_ai::TranscriptResultState::Invalid => "形式不正 / Invalid",
            surtitle_ai::TranscriptResultState::Empty => "空の結果 / Empty",
            surtitle_ai::TranscriptResultState::Received => "受信済み / Received",
        },
    )
}
pub(super) fn transcript_result_reason_label(
    reason: surtitle_ai::TranscriptResultReason,
    cx: &gpui_kit::App,
) -> String {
    localized(
        cx,
        match reason {
            surtitle_ai::TranscriptResultReason::NotReceived => "未受信 / Not received",
            surtitle_ai::TranscriptResultReason::EvidenceUnavailable => {
                "応答データなし / Response unavailable"
            }
            surtitle_ai::TranscriptResultReason::EvidenceIncomplete => {
                "応答データ不完全 / Response incomplete"
            }
            surtitle_ai::TranscriptResultReason::CandidateMissing => "候補なし / Candidate missing",
            surtitle_ai::TranscriptResultReason::CandidateCount => {
                "候補数不一致 / Unexpected candidate count"
            }
            surtitle_ai::TranscriptResultReason::IncompleteResponse => {
                "応答が途中で終了 / Incomplete response"
            }
            surtitle_ai::TranscriptResultReason::ContentMissing => "本文なし / Content missing",
            surtitle_ai::TranscriptResultReason::InvalidStructure => "構造不正 / Invalid structure",
            surtitle_ai::TranscriptResultReason::InvalidWordTiming => {
                "単語時刻不正 / Invalid word timing"
            }
            surtitle_ai::TranscriptResultReason::ReversedTime => "時刻の逆転 / Reversed timestamps",
            surtitle_ai::TranscriptResultReason::TimeOutsideAudio => {
                "音声範囲外の時刻 / Timestamp outside audio"
            }
            surtitle_ai::TranscriptResultReason::UnalignedWords => {
                "単語時刻の不一致 / Unaligned words"
            }
            surtitle_ai::TranscriptResultReason::UsageUnknown => "利用量不明 / Usage unknown",
            surtitle_ai::TranscriptResultReason::SettlementPending => {
                "精算待ち / Settlement pending"
            }
        },
    )
}
pub(super) fn runtime_phase_label(phase: &str, cx: &gpui_kit::App) -> String {
    localized(
        cx,
        match phase {
            "preparing" => "準備中 / Preparing",
            "queued" => "順番待ち / Queued",
            "waiting" => "待機中（制限・間隔調整） / Waiting (rate limit / pacing)",
            "sending" => "送信中 / Sending",
            "thinking" => "思考中 / Thinking",
            "receiving" => "生成・受信中 / Streaming",
            "validating" => "形式検証中 / Validating",
            "settled" => "ブロック完了 / Block settled",
            "rejected" => "出力拒否 / Output rejected",
            "unknown" => "結果不明 / Unknown outcome",
            "completed" => "全ブロック完了 / Completed",
            "partial" => "一部完了 / Partial",
            "failed" => "失敗 / Failed",
            "stopped" => "停止 / Stopped",
            other => other,
        },
    )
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
        let label = localized(
            cx,
            match reason {
                "output_limit" => "出力トークン上限 / Output limit",
                "output_blocked" => "出力ブロック / Blocked",
                "output_incomplete" => "出力不完全 / Incomplete",
                "output_json" | "output_fields" => "形式不一致 / Format mismatch",
                "output_source" => "出典不一致 / Source mismatch",
                other => other,
            },
        );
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
    let cause = localized(
        cx,
        match issue.code.as_str() {
            "credentials" => "認証エラー / Credential issue",
            "budget" => "処理を停止 / Job stopped",
            "provider" if issue.http_status == Some(429) => {
                "利用制限 (HTTP 429) / Rate limited (HTTP 429)"
            }
            "provider" => "サービス応答エラー / Provider error",
            "unknown_outcome" => "結果不明 / Unknown outcome",
            "source_changed" => "元データの変更 / Source changed",
            "invalid_output" => "出力の検証失敗 / Invalid output",
            "output_limit" => "出力トークン上限 / Output limit reached",
            "output_blocked" => "出力ブロック / Output blocked",
            "output_incomplete" => "出力が不完全 / Incomplete output",
            "output_json" | "output_fields" => "出力形式エラー / Output format mismatch",
            "output_source" => "出典不一致 / Source mismatch",
            "local_apply" => "ローカル反映失敗 / Local apply failed",
            "local_io" => "ローカル保存失敗 / Local I/O error",
            "interrupted" => "中断 / Interrupted",
            "rate_limited" => "利用制限 / Rate limited",
            "execution" => "実行エラー / Execution error",
            other => other,
        },
    );
    let action = localized(
        cx,
        match issue.next_action.as_str() {
            "settings" => "AI設定を確認 / Check AI settings",
            "review_unknown" => "利用明細を確認 / Check provider usage",
            "prepare_again" => "送信内容を更新 / Refresh request",
            "review_result" => "受信結果を確認 / Review received results",
            "retry_local" => "ローカル反映を再試行 / Retry local apply",
            "resume" => "残りを確認して再開 / Review and resume",
            other => other,
        },
    );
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AiKind {
    Translation,
    Vocabulary,
    Explanation,
    Transcription,
}
impl AiKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Translation => "translate",
            Self::Vocabulary | Self::Explanation => "vocabulary",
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
    group_page: usize,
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
                self.error = Some(localized(
                    cx,
                    "未完了のAIリクエストが見つかりません。開き直してから字幕を選び直してください。 / The unfinished AI request is missing; reopen it before selecting its source.",
                ));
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
        let missing_msg = localized(
            cx,
            "未完了のAIリクエストが見つかりません。 / The unfinished AI request no longer exists.",
        );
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
        let missing_bookmark = localized(
            cx,
            "元のブックマークが見つかりません。保存されている未完了の入力はコピーや破棄ができます。 / The original bookmark is missing. This raw input remains available for copying or discarding.",
        );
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
            group_page: 0,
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
            self.error = Some(localized(
                cx,
                "選択した教材が見つかりません。 / The selected media is no longer available.",
            ));
            cx.notify();
            return;
        };
        let settings = &self.session.read(cx).snapshot.as_ref().unwrap().settings;
        let value = AiContinuation {
            provider: settings.active_provider,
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
            self.error = Some(localized(
                cx,
                "元の処理または教材が見つかりません。 / The source job or media is missing.",
            ));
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
        self.group_page = 0;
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
    fn resolve_all_unknown(&mut self, provider: surtitle_core::AiProvider, cx: &mut Context<Self>) {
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
                commands::ai::resolve_all_unknown_attempts(&state, provider).map(|_| ())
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

    fn operation_row(
        &self,
        operation: &OperationProgress,
        compact: bool,
        cx: &Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let theme = cx.theme();
        let frozen = self.frozen(cx);
        let status = localized(
            cx,
            match operation.status.as_str() {
                "running" => "実行中 / Running",
                "completed" => "完了 / Completed",
                "cancelled" => "中止 / Cancelled",
                _ => "失敗 / Failed",
            },
        );
        let phase = localized(
            cx,
            match operation.phase.as_str() {
                "preparing" => "準備中 / Preparing",
                "inspecting" => "確認中 / Inspecting",
                "downloading" => "ダウンロード中 / Downloading",
                "verifying" => "検証中 / Verifying",
                "extracting" => "抽出中 / Extracting",
                "fingerprinting" => "教材ファイルを確認中 / Checking source file",
                "detecting_speech" => "発話の区切りを解析中 / Analyzing speech pauses",
                "extracting_audio" => "音声ブロックを抽出中 / Extracting audio blocks",
                "saving" => "保存中 / Saving",
                "completed" => "完了 / Completed",
                other => other,
            },
        );
        let unit = localized(
            cx,
            match operation.unit.as_deref() {
                Some("bytes") => "バイト / bytes",
                Some("milliseconds") => "ミリ秒 / ms",
                Some("items") => "件 / items",
                Some(other) => other,
                None => "",
            },
        );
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
            .border_1()
            .border_color(theme.border)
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
                        let expanded =
                            self.expanded_operation_error.as_ref() == Some(&operation.id);
                        body.when(long_error, |body| {
                            let id = operation.id.clone();
                            let label = if expanded {
                                localized(cx, "エラー全文を閉じる / Hide full error")
                            } else {
                                localized(cx, "エラー全文を読む / Read full error")
                            };
                            body.child(
                                super::style::compact_button(format!("read-operation-error-{id}"))
                                    .self_start()
                                    .label(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.expanded_operation_error =
                                            (!expanded).then(|| id.clone());
                                        cx.notify();
                                    })),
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
                actions =
                    actions.child(
                        Button::new(format!("cancel-operation-{id}"))
                            .label(localized(cx, "中止 / Cancel"))
                            .disabled(
                                frozen
                                    || operation.status != "running"
                                    || self.cancelling_operations.contains(&id),
                            )
                            .when(operation.status != "running", |button| button.invisible())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cancel_operation(id.clone(), cx)
                            })),
                    );
            }
            let destination = if let Some(media) = &operation.media_id {
                Some((
                    Route::Study(media.clone()),
                    localized(cx, "教材を開く / Open media"),
                ))
            } else if ["tool", "tool_check", "models", "tool_scan", "tool_updates"]
                .contains(&operation.kind.as_str())
            {
                Some((Route::Settings, localized(cx, "設定を開く / Open settings")))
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
                    localized(cx, "ライブラリを開く / Open library"),
                ))
            } else {
                None
            };
            if let Some((route, label)) = destination {
                actions = actions.child(
                    Button::new(format!("open-operation-{}", operation.id))
                        .label(label)
                        .disabled(frozen)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.session
                                .update(cx, |session, cx| session.navigate(route.clone(), cx));
                        })),
                );
            }
            card = card.child(actions);
        }
        card
    }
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
impl Render for AiView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                            localized(cx, "テスト用AI・外部送信なし / Test AI · no external sends"),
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
        let theme = cx.theme().clone();
        let model = self.session.read(cx);
        let frozen = self.frozen(cx);
        let attention = model.snapshot.as_ref().is_some_and(|s| {
            !s.prepared_requests.is_empty()
                || s.jobs
                    .iter()
                    .any(|j| ActivityGroup::job(j) == ActivityGroup::Attention)
                || s.usage.values().any(|u| !u.unknown_attempts.is_empty())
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
        let mut notices = column().gap_1();
        let operation_ids = model
            .operations
            .iter()
            .map(|operation| operation.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        for operation in model.operations.iter().filter(|operation| {
            ActivityGroup::operation(operation) == group
                && operation
                    .parent_id
                    .as_deref()
                    .is_none_or(|parent| !operation_ids.contains(parent))
        }) {
            let mut card = self.operation_row(operation, false, cx);
            for child in model
                .operations
                .iter()
                .filter(|child| child.parent_id.as_deref() == Some(&operation.id))
            {
                card = card.child(self.operation_row(child, true, cx).test_support());
            }
            rows.push(card.test_support().into_any_element());
        }
        if let Some(error) = self.error.as_ref().or(self.store.error().as_ref()) {
            notices = notices.child(div().text_color(theme.danger).child(error.clone()));
        }
        if let Some(notice) = self.store.notice() {
            notices = notices.child(notice);
        }
        if let Some(snapshot) = &model.snapshot {
            for (provider, usage) in &snapshot.usage {
                if group == ActivityGroup::History {
                    let text = format!(
                        "{} · {}",
                        provider_name(*provider),
                        usage_summary(&usage.totals, cx)
                    );
                    notices = notices.child(
                        div()
                            .id(format!("ai-usage-{}", provider.as_str()))
                            .test_support()
                            .aria_label(text.clone())
                            .font_features(tabular_numbers())
                            .child(text),
                    );
                }
                if group != ActivityGroup::Attention {
                    continue;
                }
                if usage.unknown_attempts.len() > 1 {
                    let provider_id = *provider;
                    notices = notices.child(
                        Button::new(format!("unknown-ack-all-{}", provider.as_str()))
                            .self_start()
                            .label(locale_format!(
                                cx,
                                "{} の結果不明 {} 件の利用明細を確認した",
                                "Acknowledge all {} unknown outcomes for {}",
                                if japanese(cx) {
                                    provider_name(*provider).to_owned()
                                } else {
                                    usage.unknown_attempts.len().to_string()
                                },
                                if japanese(cx) {
                                    usage.unknown_attempts.len().to_string()
                                } else {
                                    provider_name(*provider).to_owned()
                                }
                            ))
                            .disabled(frozen)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.resolve_all_unknown(provider_id, cx)
                            })),
                    );
                }
                for attempt in &usage.unknown_attempts {
                    let id = attempt.id.clone();
                    let job_id = attempt.job_id.clone();
                    let attempt_job = snapshot.jobs.iter().find(|job| job.id == attempt.job_id);
                    let attempt_media = attempt_job
                        .and_then(|job| job.media_id.as_ref())
                        .and_then(|media_id| snapshot.media.iter().find(|m| &m.id == media_id))
                        .map(|media| media.title.as_str())
                        .unwrap_or_else(|| {
                            model.text("元の教材が見つかりません", "Source media is unavailable")
                        });
                    let attempt_purpose = attempt_job
                        .map(|job| job_kind_label(&job.kind, cx))
                        .unwrap_or_else(|| localized(cx, "AI処理 / AI job"));
                    rows.push(
                        column()
                            .border_1()
                            .border_color(theme.border)
                            .p_3()
                            .child(readable_text(format!("unknown-state-{id}"), locale_format!(
                                cx,
                                "結果不明 · {attempt_media} · {attempt_purpose} · 要求 {} · {}",
                                "Unknown outcome · {attempt_media} · {attempt_purpose} · request {} · {}",
                                attempt.ordinal + 1,
                                attempt.created_at
                            )))
                            .child(localized(
                                cx,
                                "サービスの利用履歴で送信結果を確認してください。 / Check the request in the provider’s usage history.",
                            ))
                            .child(
                                row()
                                    .child(
                                        Button::new(format!("unknown-open-{id}"))
                                            .label(localized(cx, "詳細 / Details"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_job(job_id.clone(), window, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new(format!("unknown-ack-{id}"))
                                            .accessibility_id(format!("unknown-ack-{id}"))
                                            .label(localized(
                                                cx,
                                                "利用履歴を確認した / Acknowledge outcome",
                                            ))
                                            .disabled(frozen)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.resolve_unknown(id.clone(), cx)
                                            })),
                                    ),
                            )
                    .into_any_element());
                }
            }
            for (index, job) in snapshot
                .jobs
                .iter()
                .enumerate()
                .filter(|(_, j)| ActivityGroup::job(j) == group)
            {
                let id = job.id.clone();
                let del_id = job.id.clone();
                let can_delete = can_remove_job(job);
                let confirming_delete =
                    self.delete_job_confirmation.as_deref() == Some(job.id.as_str());
                let delete_label = localized(cx, "削除 / Delete");
                let confirm_delete_label = localized(cx, "削除を確定 / Confirm delete");
                let requests = &job.request_counts;
                let media_title = job
                    .media_id
                    .as_ref()
                    .and_then(|id| snapshot.media.iter().find(|media| &media.id == id))
                    .map(|media| media.title.as_str());
                let purpose = job_kind_label(&job.kind, cx);
                let status = job_status_label(&job.status, cx);
                let mut actions = row().flex_wrap().gap_2().flex_shrink_0().child(
                    Button::new(("job-open", index))
                        .label(localized(cx, "結果・詳細 / Details"))
                        .disabled(frozen)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_job(id.clone(), window, cx)
                        })),
                );
                if can_delete {
                    let current_del = if confirming_delete {
                        &confirm_delete_label
                    } else {
                        &delete_label
                    };
                    actions = actions.child(
                        Button::new(format!("delete-job-{}", job.id))
                            .accessibility_label(current_del.clone())
                            .child(state_label(
                                current_del.clone(),
                                &[&delete_label, &confirm_delete_label],
                            ))
                            .disabled(frozen)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.delete_job(del_id.clone(), cx)
                            })),
                    );
                }
                let mut card = column()
                    .p_4()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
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
                                            "Source media is unavailable"
                                        )),
                                        purpose,
                                    )),
                            )
                            .child(actions),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(status_tag(status.clone(), job_status_tone(&job.status), cx))
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(provider_name(job.provider)),
                            ),
                    )
                    .when(requests.total > 0 && job.progress > 0., |card| card.child(
                        Progress::new(format!("activity-job-progress-{}", job.id))
                            .value((job.progress * 100.).clamp(0., 100.) as f32)
                            .xsmall()
                            .accessibility_label(localized(cx, "処理の進捗 / Job progress")),
                    ))
                    .child(
                        column()
                            .id(format!("job-progress-{}", job.id))
                            .gap_1()
                            .font_features(tabular_numbers())
                            .when(requests.total > 0, |body| body.child(div().flex_shrink_0().child(locale_format!(
                                cx,
                                "{:.0}% · {} / {} ブロック完了 · {} 送信中 · {} 拒否 · {} 残り",
                                "{:.0}% · {} / {} blocks done · {} in flight · {} rejected · {} pending",
                                job.progress * 100.,
                                requests.succeeded,
                                requests.total,
                                requests.in_flight,
                                requests.rejected,
                                requests.pending
                            ))))
                            .child(div().flex_shrink_0().child(locale_format!(
                                cx,
                                "{} · 反映 {} · 結果 {}",
                                "{} · apply {} · outcome {}",
                                job.created_at,
                                result_state_label(job.result_state, cx),
                                execution_outcome_label(job.execution_outcome.as_deref(), cx)
                            ))),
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
                        let retry_state = localized(
                            cx,
                            match retry.state.as_str() {
                                "scheduled" => "待機中 / Scheduled",
                                "waiting" => "待機中 / Waiting",
                                "running" => "実行中 / Running",
                                "exhausted" => "上限到達 / Exhausted",
                                other => other,
                            },
                        );
                        details = details.child(div().flex_shrink_0().child(locale_format!(
                            cx,
                            "再試行 {} / {} · {} · 次回 {}",
                            "Retry {} / {} · {} · next {}",
                            retry.retry_number,
                            retry.max_retries,
                            retry_state,
                            retry.next_retry_at.as_deref().unwrap_or("—")
                        )));
                    }
                    if let Some(pacing) = &job.pacing {
                        details = details.child(div().flex_shrink_0().child(locale_format!(
                            cx,
                            "次の送信 {} · 送信間隔 {:.0}秒 · {}",
                            "Next send {} · interval {:.0}s · {}",
                            pacing
                                .next_send_at
                                .as_deref()
                                .map(short_clock)
                                .unwrap_or(model.text("準備完了", "ready")),
                            pacing.interval_ms as f64 / 1000.0,
                            if pacing.slowed {
                                model.text("混雑により延長中", "slowed by 429")
                            } else {
                                model.text("設定間隔", "configured")
                            }
                        )));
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
                                .rounded(px(6.))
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
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(theme.border)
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
                            label: locale_format!(
                                cx,
                                "リアルタイムログ（{} 件）",
                                "Live log ({} events)",
                                runtime.events.len()
                            ),
                            content: log_body,
                        });
                    }
                }
                rows.push(card.into_any_element());
            }
        }
        if group == ActivityGroup::Attention
            && let Some(snapshot) = &model.snapshot
        {
            let unbound = snapshot.prepared_requests.iter().filter(|request| {
                !self
                    .continuations
                    .iter()
                    .any(|input| input.quote_id.as_ref() == Some(&request.id))
            });
            for estimate in unbound {
                let id = estimate.id.clone();
                rows.push(
                    row()
                        .flex_wrap()
                        .justify_between()
                        .child(format!("{} · {}", estimate.title, estimate.model))
                        .child(
                            Button::new(format!("open-estimate-{id}"))
                                .label(localized(cx, "送信内容を開く / Review request"))
                                .disabled(frozen)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_job(id.clone(), window, cx)
                                })),
                        )
                        .into_any_element(),
                );
            }
        }
        if group == ActivityGroup::Attention {
            for value in self.continuations.clone() {
                let id = value.id.clone();
                let discard_id = id.clone();
                let resume_id = id.clone();
                let confirming = self.discard_confirmation.as_ref() == Some(&id);
                let (discard_label, confirmation_label) = if value.quote_id.is_some() {
                    (
                        localized(cx, "送信内容を破棄 / Discard request"),
                        localized(cx, "音声も破棄 / Discard unused audio"),
                    )
                } else {
                    (
                        localized(cx, "入力を破棄 / Discard input"),
                        localized(cx, "入力を完全に破棄 / Confirm discard input"),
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
                let purpose = match value.kind.as_str() {
                    "transcribe" => localized(cx, "文字起こし / Transcription"),
                    "translate" => localized(cx, "翻訳 / Translation"),
                    "vocabulary" => localized(cx, "語彙・解説 / Vocabulary and explanation"),
                    other => other.to_owned(),
                };
                rows.push(
                    column()
                        .w_full()
                        .p_3()
                        .border_1()
                        .border_color(theme.border)
                        .rounded(px(8.))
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
                                        .label(localized(cx, "入力から再開 / Resume input"))
                                        .disabled(frozen)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_continuation(resume_id.clone(), window, cx)
                                        })),
                                )
                                .child(
                                    Button::new(format!("discard-{id}"))
                                        .accessibility_label(current_label.clone())
                                        .child(state_label(
                                            current_label.clone(),
                                            &[&discard_label, &confirmation_label],
                                        ))
                                        .disabled(frozen)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.discard_continuation(discard_id.clone(), cx)
                                        })),
                                ),
                        )
                        .into_any_element(),
                );
            }
        }
        const PER_PAGE: usize = 6;
        let page_count = rows.len().div_ceil(PER_PAGE).max(1);
        self.group_page = self.group_page.min(page_count - 1);
        let page = self.group_page;
        let mut body = column().gap_3().p_3().child(notices);
        if rows.is_empty() {
            body = body.child(model.text(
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
            ));
        }
        body = body.children(rows.into_iter().skip(page * PER_PAGE).take(PER_PAGE));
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
                        this.group_page = 0;
                        cx.notify();
                    }))
            }),
        );
        div()
            .id("ai-activity")
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap_2()
            .child(tabs)
            .child(
                div()
                    .id("ai-activity-scroll")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .child(body),
            )
            .when(page_count > 1, |view| {
                view.child(
                    row()
                        .flex_wrap()
                        .justify_center()
                        .gap_2()
                        .child(
                            Button::new("activity-prev-page")
                                .label(model.text("前へ", "Previous"))
                                .disabled(page == 0)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.group_page = this.group_page.saturating_sub(1);
                                    cx.notify();
                                })),
                        )
                        .child(format!("{} / {}", page + 1, page_count))
                        .child(
                            Button::new("activity-next-page")
                                .label(model.text("次へ", "Next"))
                                .disabled(page + 1 >= page_count)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.group_page += 1;
                                    cx.notify();
                                })),
                        ),
                )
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
fn quote_blocks(targets: usize, count: usize, japanese: bool) -> String {
    if japanese {
        if targets == 0 {
            format!("{count} ブロック")
        } else {
            format!("{targets} 件の字幕 → {count} ブロック")
        }
    } else {
        let block = if count == 1 { "block" } else { "blocks" };
        if targets == 0 {
            return format!("{count} {block}");
        }
        let subtitle = if targets == 1 {
            "subtitle"
        } else {
            "subtitles"
        };
        format!("{targets} {subtitle} → {count} context {block}")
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
            row()
                .size_full()
                .gap_1()
                .children(Self::ALL.into_iter().map(|(stage, id, number)| {
                    let current = stage == self;
                    let done = completed(stage);
                    let name = stage.label(cx);
                    let marker = if current {
                        " ●"
                    } else if done {
                        " ✓"
                    } else {
                        ""
                    };
                    let full = format!("{number} {name}{marker}");
                    let select = select.clone();
                    Button::new(id)
                        .accessibility_id(id)
                        .label(full.clone())
                        .when(compact, |button| {
                            let short = if current {
                                format!("{number}/3 {name}")
                            } else if done {
                                format!("{number} ✓")
                            } else {
                                format!("{number} ○")
                            };
                            button
                                .label(short)
                                .accessibility_label(full.clone())
                                .tooltip(full)
                        })
                        .toggled(current)
                        .when(current, |button| button.primary())
                        .disabled(!available(stage))
                        .on_click(move |_, _, cx| select(stage, cx))
                }))
        })
        .h(px(30.))
        .flex_shrink_0()
    }
    fn label(self, cx: &gpui_kit::App) -> String {
        localized(
            cx,
            match self {
                Self::Send => "送信内容 / Request",
                Self::Running => "処理中 / Processing",
                Self::Results => "結果 / Results",
            },
        )
    }
}
fn paid_action(kind: &str, focus: Option<&str>, cx: &gpui_kit::App) -> String {
    localized(
        cx,
        match kind {
            "transcribe" => "有料で字幕を作る / Create subtitles (paid)",
            "translate" => "有料で翻訳する / Translate (paid)",
            _ if focus.is_some_and(|term| !term.trim().is_empty()) => {
                "有料で解説する / Explain phrase (paid)"
            }
            _ => "有料で表現を探す / Find phrases (paid)",
        },
    )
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
    if usage.duration_reports > 0 {
        parts.push(locale_format!(
            cx,
            "報告済み音声 {}",
            "Reported audio {}",
            policy::progress_time(usage.audio_duration_ms)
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
    let blocks = |targets, count| quote_blocks(targets, count, japanese(cx));
    let mut details = DescriptionList::vertical()
        .columns(1)
        .label_width(px(190.))
        .small()
        .fact(
            "ai-approved-scope",
            if scope.approval_recorded {
                label("承認した対象", "Approved scope")
            } else {
                label("当初の計画全体", "Original plan")
            },
            blocks(scope.target_cue_count, scope.request_count),
        )
        .fact(
            "ai-approved-remaining",
            label("現在の未完了分", "Currently unfinished"),
            blocks(quote.target_cue_count, quote.request_count),
        )
        .fact(
            "ai-approved-destination",
            label("サービス・モデル・地域", "Provider, model and location"),
            format!(
                "{} · {} · {}",
                provider_name(quote.provider),
                quote.model,
                quote.location
            ),
        )
        .fact(
            "ai-approved-range",
            label("対象区間", "Source range"),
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
        details = details.fact(
            "ai-approved-plan",
            label("当初の計画全体", "Original plan"),
            blocks(scope.plan_target_cue_count, scope.plan_request_count),
        );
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
    if quote.total_output_tokens > 0
        && !(quote.provider == surtitle_core::AiProvider::Openai && quote.kind == "transcribe")
    {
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
        "translate" | "vocabulary" | "explanation" => text("字幕の本文", "Subtitle text"),
        other => other.into(),
    };
    let apply_label = match (quote.kind.as_str(), quote.apply_policy) {
        ("translate", _) => text(
            "元の字幕に翻訳を反映",
            "Apply translations to the matching subtitles",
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
            format!(
                "{} · {} · {}",
                provider_name(quote.provider),
                quote.model,
                quote.location
            ),
        )
        .fact(
            "ai-request-material",
            text("送信する内容", "Material to send"),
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
    if quote.target_cue_count > 0 {
        summary_list = summary_list.fact(
            "ai-request-blocks",
            text("処理ブロック", "Processing blocks"),
            quote_blocks(quote.target_cue_count, quote.request_count, japanese(cx)),
        );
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
    if quote.total_output_tokens > 0
        && !(quote.provider == surtitle_core::AiProvider::Openai && quote.kind == "transcribe")
    {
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
                assert_eq!(first.label(), Some("1 送信内容 ✓"));
                assert_eq!(second.label(), Some("2 処理中 ●"));
                assert_eq!(last.label(), Some("3 結果"));
                assert_eq!(first.bounds().top(), last.bounds().top());
                assert!(last.bounds().right() - first.bounds().left() <= px(width));
                result_widths.push(last.bounds().size.width);
                window.click("ai-stage-results", app);
                window.render_frame(app);
                assert_eq!(window.find("ai-stage-results").label(), Some("3 結果 ●"));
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
        assert_eq!(quote_blocks(2, 1, false), "2 subtitles → 1 context block");
        assert_eq!(quote_blocks(2, 1, true), "2 件の字幕 → 1 ブロック");
        assert_eq!(quote_blocks(0, 0, false), "0 blocks");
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
