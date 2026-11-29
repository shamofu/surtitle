use super::super::session::Backend;
use crate::{
    application::{AppState, continuations::AiContinuation},
    commands,
};
use std::sync::atomic::Ordering;
use surtitle_core::{EditorDraftVersion, EditorDraftView, workspace::UiDraft};

#[derive(Clone, Debug)]
pub(crate) enum RecoveryItem {
    Ui(UiDraft),
    Source(EditorDraftView),
    Ai(AiContinuation),
}
impl RecoveryItem {
    pub fn id(&self) -> String {
        match self {
            Self::Ui(draft) => draft
                .archive_id
                .as_ref()
                .map(|id| format!("archive-{id}"))
                .unwrap_or_else(|| format!("ui-{}-{}", draft.kind, draft.entity_id)),
            Self::Source(draft) => format!("source-{}", draft.draft.id),
            Self::Ai(value) => format!("ai-{}", value.id),
        }
    }
    pub fn label(&self, ja: bool) -> String {
        let t = |ja_text, en_text| if ja { ja_text } else { en_text };
        let (kind, fields, time) = match self {
            Self::Ui(draft) => (
                draft.kind.as_str(),
                Some(&draft.fields),
                draft.updated_at.clone(),
            ),
            Self::Source(draft) => (
                draft.draft.kind.as_str(),
                Some(&draft.draft.fields),
                draft.draft.updated_at.clone(),
            ),
            Self::Ai(value) => (
                value.kind.as_str(),
                None,
                chrono::DateTime::from_timestamp_millis(value.updated_at_ms)
                    .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
                    .unwrap_or_default(),
            ),
        };
        let title = fields
            .and_then(|fields| fields.get("term").or_else(|| fields.get("text")))
            .filter(|text| !text.trim().is_empty())
            .map(|text| text.chars().take(38).collect::<String>())
            .unwrap_or_else(|| {
                match kind {
                    "settings" => t("設定", "Settings"),
                    "import" => t("取り込み", "Imports"),
                    "card" | "draft_card" | "phrase" => t("フレーズ", "Phrase"),
                    "subtitle" => t("字幕", "Subtitle"),
                    "transcript_review" => t("字幕の確認", "Transcript review"),
                    _ => t("AI の依頼", "AI request"),
                }
                .into()
            });
        format!("{title} · {time}")
    }
    pub fn text(&self, ja: bool) -> String {
        let t = |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        match self {
            Self::Ui(draft) => {
                let mut fields = draft.fields.clone();
                fields.remove("baseRevision");
                let recovery = fields.remove("recovery");
                let mut sections = Vec::new();
                if !fields.is_empty() {
                    sections.push(format_field_map(&fields, draft.kind.as_str(), ja));
                }
                if let Some(recovery) = recovery {
                    let formatted = serde_json::from_str::<
                        std::collections::BTreeMap<String, String>,
                    >(&recovery)
                    .map(|mut map| {
                        map.remove("baseRevision");
                        format_field_map(&map, draft.kind.as_str(), ja)
                    })
                    .unwrap_or(recovery);
                    sections.push(format!(
                        "{}:\n{}",
                        t("以前の入力（バックアップ）", "Previous input (backup)"),
                        formatted
                    ));
                }
                sections.join("\n\n")
            }
            Self::Source(draft) => {
                format_field_map(&draft.draft.fields, draft.draft.kind.as_str(), ja)
            }
            Self::Ai(value) => format_ai_continuation(value, ja),
        }
    }
    pub fn status(&self, ja: bool) -> &'static str {
        let t = |ja_text, en_text| if ja { ja_text } else { en_text };
        match self {
            Self::Ui(draft) if draft.archive_id.is_some() => t(
                "競合時に保存した記録です。内容をコピーできます。",
                "Archived conflicting input; copy the text you need.",
            ),
            Self::Ui(draft) if draft.stale || draft.fields.contains_key("recovery") => t(
                "以前の状態に対する入力です。現在の内容を確認してから続けてください。",
                "Earlier input; review the current content before recovering.",
            ),
            Self::Source(draft) if draft.stale => t(
                "出典が変更されています。再開後に現在の字幕を確認し、明示的に関連付け直してください。",
                "Source changed; review and explicitly rebind before saving.",
            ),
            Self::Ai(_) => t(
                "再開しても AI は自動実行されません。",
                "Resuming does not run AI automatically.",
            ),
            _ => t("保存済みの未完了入力です。", "Saved unfinished input."),
        }
    }
    pub fn can_open(&self) -> bool {
        !matches!(self,Self::Ui(draft) if draft.archive_id.is_some())
    }
    pub fn can_recover(&self) -> bool {
        matches!(self,Self::Ui(draft) if draft.archive_id.is_none() && matches!(draft.kind.as_str(),"settings"|"card"|"draft_card") && (draft.stale || draft.fields.contains_key("recovery")))
    }
    pub fn can_discard(&self) -> bool {
        matches!(self,Self::Ui(draft) if draft.archive_id.is_none())
            || matches!(self, Self::Source(_))
    }
}
pub(super) fn load(state: &AppState) -> Result<Vec<RecoveryItem>, String> {
    let mut rows: Vec<_> = commands::ui_drafts::list_ui_drafts(state)?
        .into_iter()
        .filter(|draft| draft.fields.keys().any(|key| key != "baseRevision"))
        .map(RecoveryItem::Ui)
        .collect();
    for media in commands::ai::get_app_snapshot(state)?.media {
        rows.extend(
            commands::editor_drafts::list_editor_drafts(state, media.id)?
                .into_iter()
                .map(RecoveryItem::Source),
        );
    }
    rows.extend(
        commands::continuations::list_ai_continuations(state)?
            .into_iter()
            .map(RecoveryItem::Ai),
    );
    Ok(rows)
}
/// Root retains its full flush/freeze gate through this future, then retires the
/// matching UI/source writer before resuming edits. The captured revision is CAS.
pub(crate) async fn discard(backend: Backend, item: RecoveryItem) -> Result<(), String> {
    let ja = backend
        .state
        .settings()
        .map(|settings| settings.locale == "ja")
        .unwrap_or(false);
    let t = move |ja_text: &'static str, en_text: &'static str| {
        if ja { ja_text } else { en_text }.to_owned()
    };
    if !backend.exclusive.load(Ordering::Acquire) {
        return Err(t(
            "下書きを破棄する前に、入力を保存して一時停止してください。",
            "Save and freeze input before discarding a draft",
        ));
    }
    let generation = backend.generation.load(Ordering::Acquire);
    let runtime = backend.host.runtime().clone();
    runtime
        .spawn_blocking(move || {
            if !backend.exclusive.load(Ordering::Acquire)
                || backend.generation.load(Ordering::Acquire) != generation
            {
                return Err(t(
                    "破棄する前にワークスペースが変更されました。",
                    "The workspace changed before discarding",
                ));
            }
            match item {
                RecoveryItem::Ui(draft) if draft.archive_id.is_none() => {
                    commands::ui_drafts::delete_ui_draft(
                        &backend.state,
                        draft.kind,
                        draft.entity_id,
                        draft.revision,
                    )
                }
                RecoveryItem::Source(draft) => commands::editor_drafts::delete_editor_draft(
                    &backend.state,
                    EditorDraftVersion {
                        id: draft.draft.id,
                        version: draft.draft.version,
                    },
                ),
                _ => Err(t(
                    "保存済みの記録はコピーのみ可能です。AI 依頼は専用のエディターで管理してください。",
                    "Archived input is copy-only; manage AI requests in their own editor",
                )),
            }
        })
        .await
        .map_err(|error| error.to_string())?
}

fn field_label(key: &str, ja: bool) -> &str {
    let t = |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
    match key {
        "learningLanguage" => t("学習する言語", "Learning language"),
        "explanationLanguage" => t("説明・翻訳の言語", "Explanation language"),
        "locale" => t("表示言語", "Display language"),
        "theme" => t("テーマ", "Theme"),
        "targetRetention" | "retentionInput" => t("目標記憶率", "Target retention"),
        "newPerDay" | "newCardsPerDay" => t("1日の新規カード数", "New cards per day"),
        "activeProvider" => t("AI サービス", "AI provider"),
        "aiMonthlyLimitUsd" => t("Vertex 月間上限 (USD)", "Vertex monthly limit (USD)"),
        "openaiMonthlyLimitUsd" => t("OpenAI 月間上限 (USD)", "OpenAI monthly limit (USD)"),
        "vertexProjectId" => t("Vertex プロジェクト ID", "Vertex project ID"),
        "vertexLocation" => t("Vertex リージョン", "Vertex location"),
        "term" => t("フレーズ", "Phrase"),
        "meaning" => t("意味", "Meaning"),
        "example" => t("例文", "Example"),
        "translation" => t("翻訳", "Translation"),
        "explanation" => t("解説・メモ", "Explanation"),
        "text" => t("テキスト", "Text"),
        "start" => t("開始時刻", "Start"),
        "end" => t("終了時刻", "End"),
        "rows" => t("ファイル一覧", "Files"),
        "paths" => t("ファイルパス", "File paths"),
        _ => key,
    }
}

fn format_field_map(
    fields: &std::collections::BTreeMap<String, String>,
    kind: &str,
    ja: bool,
) -> String {
    let t = |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
    fields
        .iter()
        .map(|(key, value)| {
            if kind == "import"
                && key == "rows"
                && let Ok(rows) = serde_json::from_str::<Vec<serde_json::Value>>(value)
            {
                let formatted_rows = rows
                    .iter()
                    .enumerate()
                    .map(|(index, row)| {
                        let path = row.get("inputPath").and_then(|v| v.as_str()).unwrap_or("");
                        let title = row
                            .get("title")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.trim().is_empty());
                        let error = row
                            .get("error")
                            .and_then(|v| v.as_str())
                            .map(|err| crate::ui::import::error_text(err, ja));
                        let mut parts = vec![format!("  {}. {}", index + 1, path)];
                        if let Some(title) = title {
                            parts.push(format!("     {}: {}", t("タイトル", "Title"), title));
                        }
                        if let Some(error) = error {
                            parts.push(format!("     {}: {}", t("状態", "Status"), error));
                        }
                        parts.join("\n")
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                return if formatted_rows.is_empty() {
                    format!("{}: {}", field_label(key, ja), t("なし", "None"))
                } else {
                    format!("{}:\n{}", field_label(key, ja), formatted_rows)
                };
            }
            format!("{}: {}", field_label(key, ja), value)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_ai_continuation(value: &AiContinuation, ja: bool) -> String {
    let t = |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
    let purpose = match value.kind.as_str() {
        "transcribe" => t("文字起こし", "Transcription"),
        "translate" => t("翻訳", "Translation"),
        "vocabulary" => t("語彙・解説", "Vocabulary & explanation"),
        other => other,
    };
    let provider = match value.provider {
        surtitle_core::AiProvider::Vertex => "Vertex AI",
        surtitle_core::AiProvider::Openai => "OpenAI",
    };
    let mut lines = vec![
        format!("{}: {}", t("処理内容", "Task"), purpose),
        format!("{}: {}", t("AI サービス", "AI provider"), provider),
        if value.whole_media {
            format!("{}: {}", t("範囲", "Range"), t("全編", "Whole media"))
        } else {
            format!("{}: {} – {}", t("範囲", "Range"), value.start, value.end)
        },
    ];
    if !value.focus_term.is_empty() {
        lines.push(format!(
            "{}: {}",
            t("対象の言葉", "Focus phrase"),
            value.focus_term
        ));
    }
    if !value.source_cue_ids.is_empty() {
        lines.push(format!(
            "{}: {}",
            t("対象の字幕行数", "Selected subtitles"),
            value.source_cue_ids.len()
        ));
    }
    if let Some(time) = chrono::DateTime::from_timestamp_millis(value.updated_at_ms) {
        lines.push(format!(
            "{}: {}",
            t("更新日時", "Updated"),
            time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests;
