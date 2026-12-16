// SPDX-License-Identifier: GPL-3.0-or-later
use super::{
    session::{Session, run},
    source_editors::{DraftAction, DraftOutcome, SourceEditors, SourceKey, SourceOptions},
    style::*,
};
use gpui_kit::assets::IconName;
use gpui_kit::base::{Disableable, TestSupportExt};
use gpui_kit::component::{
    ActiveTheme,
    button::ButtonVariants,
    input::{InputEditsEvent, InputEvent, InputState, Textarea, TextareaState},
};
use gpui_kit::{
    AppContext, Context, Entity, EntityInputHandler, Focusable, ScrollHandle, Subscription, Window,
    canvas, div, prelude::*, px,
};
use std::collections::BTreeMap;
use surtitle_core::{SaveCard, SubtitleSegment};

pub(crate) fn open_with_term(
    session: Entity<Session>,
    editors: Entity<SourceEditors>,
    kind: &str,
    cues: Vec<SubtitleSegment>,
    term: Option<String>,
    cx: &mut gpui_kit::App,
) -> anyhow::Result<()> {
    let ja = session.read(cx).text("ja", "en") == "ja";
    let t = move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
    anyhow::ensure!(
        !cues.is_empty(),
        t("先に字幕を選んでください", "Select subtitles first")
    );
    anyhow::ensure!(
        cues.len() <= 64,
        t(
            "一度に選べる字幕は64行までです",
            "Select at most 64 subtitles"
        )
    );
    anyhow::ensure!(
        kind != "subtitle" || cues.len() == 1,
        t(
            "編集する字幕を1つ選んでください",
            "Select one subtitle to edit"
        )
    );
    let first = &cues[0];
    let initial = if kind == "subtitle" {
        super::source_editors::subtitle_fields(first)
    } else {
        let mut fields: BTreeMap<String, String> = [
            ("term".into(), term.unwrap_or_default()),
            ("meaning".into(), String::new()),
            (
                "example".into(),
                cues.iter()
                    .map(|cue| cue.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            ("explanation".into(), String::new()),
        ]
        .into();
        if cues.len() == 1 && first.timing_precision == "source_block" {
            let [start, end] = first.listen_range();
            fields.insert("audioStart".into(), precise(start));
            fields.insert(
                "audioEnd".into(),
                precise(end.min(start.saturating_add(180_000))),
            );
        }
        fields
    };
    let options = SourceOptions {
        media_id: first.media_id.clone(),
        kind: kind.into(),
        source_key: serde_json::to_string(&cues.iter().map(|cue| &cue.id).collect::<Vec<_>>())?,
        source_cues: cues,
        initial,
        resume: None,
    };
    let key = editors
        .update(cx, |editors, cx| editors.ensure(options, cx))
        .map_err(anyhow::Error::msg)?;
    open_key(session, editors, key, kind, cx)
}

pub(crate) fn open_saved(
    session: Entity<Session>,
    editors: Entity<SourceEditors>,
    draft: surtitle_core::EditorDraftView,
    cx: &mut gpui_kit::App,
) -> anyhow::Result<()> {
    let saved = draft.draft;
    let kind = saved.kind.clone();
    let options = saved_options(saved);
    let key = editors
        .update(cx, |editors, cx| editors.ensure(options, cx))
        .map_err(anyhow::Error::msg)?;
    open_key(session, editors, key, &kind, cx)
}

fn saved_options(saved: surtitle_core::EditorDraft) -> SourceOptions {
    SourceOptions {
        media_id: saved.media_id,
        kind: saved.kind,
        source_key: saved.source_key,
        source_cues: saved.source_cues,
        initial: saved.fields,
        resume: Some(surtitle_core::EditorDraftVersion {
            id: saved.id,
            version: saved.version,
        }),
    }
}

pub(super) fn notebook_form(
    session: Entity<Session>,
    editors: Entity<SourceEditors>,
    draft: surtitle_core::EditorDraft,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> Result<Entity<SourceForm>, String> {
    let key = editors.update(cx, |editors, cx| editors.ensure(saved_options(draft), cx))?;
    Ok(cx.new(|cx| SourceForm::new(session, editors, key, true, window, cx)))
}

pub(in crate::ui) fn open_modal(
    session: Entity<Session>,
    editors: Entity<SourceEditors>,
    key: SourceKey,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> Entity<SourceForm> {
    cx.new(|cx| SourceForm::new(session, editors, key, false, window, cx))
}

fn open_key(
    session: Entity<Session>,
    _editors: Entity<SourceEditors>,
    key: SourceKey,
    kind: &str,
    cx: &mut gpui_kit::App,
) -> anyhow::Result<()> {
    session.update(cx, |session, cx| {
        session.open_source_editor(key, kind, cx);
    });
    Ok(())
}

pub(super) struct SourceForm {
    inline: bool,
    edit_context: bool,
    choosing_card: bool,
    card_search: Entity<InputState>,
    session: Entity<Session>,
    editors: Entity<SourceEditors>,
    window: gpui_kit::AnyWindowHandle,
    close_focus: gpui_kit::FocusHandle,
    save_focus: gpui_kit::FocusHandle,
    key: SourceKey,
    inputs: BTreeMap<String, Entity<TextareaState>>,
    delivered: BTreeMap<String, String>,
    busy: bool,
    done: bool,
    focused_initial: bool,
    previewing: bool,
    retained_selection: Option<String>,
    clear_retained_after_up: bool,
    error: Option<String>,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
    rebind_preview: Option<Vec<SubtitleSegment>>,
}
impl SourceForm {
    fn new(
        session: Entity<Session>,
        editors: Entity<SourceEditors>,
        key: SourceKey,
        inline: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fields = editors
            .read(cx)
            .view(&key)
            .map(|view| view.fields.clone())
            .unwrap_or_default();
        let mut inputs = BTreeMap::new();
        let delivered = fields.clone();
        let card_search = cx.new(|cx| InputState::new(window, cx));
        let mut subscriptions =
            vec![cx.subscribe(&card_search, |_, _, _: &InputEditsEvent, cx| cx.notify())];
        for (name, value) in fields {
            let input = cx.new(|cx| {
                let input = TextareaState::new(window, cx);
                let input = if inline {
                    input.auto_grow(1, usize::MAX)
                } else {
                    input
                };
                input.default_value(value)
            });
            let field = name.clone();
            subscriptions.push(cx.subscribe(
                &input,
                move |this, _, event: &InputEditsEvent, cx| {
                    let Some((_, text)) = event.edits().last() else {
                        return;
                    };
                    let value = text.to_string();
                    this.delivered.insert(field.clone(), value.clone());
                    if this.busy || this.done {
                        return;
                    }
                    if let Some(view) = this.editors.read(cx).view(&this.key) {
                        if view.fields.get(&field) == Some(&value) {
                            return;
                        }
                        let mut fields = view.fields.clone();
                        fields.insert(field.clone(), value);
                        this.editors
                            .update(cx, |editors, cx| editors.change(&this.key, fields, cx));
                    }
                },
            ));
            subscriptions.push(cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Blur) {
                    let _future = this
                        .editors
                        .update(cx, |editors, _| editors.flush(&this.key));
                }
            }));
            inputs.insert(name, input);
        }
        subscriptions.push(cx.observe_in(&editors, window, |this, _, window, cx| {
            if let Some(view) = this.editors.read(cx).view(&this.key) {
                let fields = view.fields.clone();
                for (name, value) in fields {
                    if let Some(input) = this.inputs.get(&name) {
                        let current = input.read(cx).value().to_string();
                        if this.delivered.get(&name) == Some(&current) && current != value {
                            input
                                .update(cx, |input, cx| input.set_value(value.clone(), window, cx));
                            this.delivered.insert(name, value);
                        }
                    }
                }
            }
            cx.notify();
        }));
        let release_editors = editors.clone();
        let release_key = key.clone();
        cx.on_release(move |_, cx| {
            let _future = release_editors.update(cx, |editors, _| editors.flush(&release_key));
        })
        .detach();
        Self {
            inline,
            edit_context: false,
            choosing_card: false,
            card_search,
            session,
            editors,
            window: window.window_handle(),
            close_focus: cx.focus_handle(),
            save_focus: cx.focus_handle(),
            key,
            inputs,
            delivered,
            busy: false,
            done: false,
            focused_initial: false,
            previewing: false,
            retained_selection: None,
            clear_retained_after_up: false,
            error: None,
            scroll: ScrollHandle::new(),
            rebind_preview: None,
            _subscriptions: subscriptions,
        }
    }
    pub(in crate::ui) fn can_close(&mut self, cx: &mut gpui_kit::App) -> bool {
        if self.busy {
            return false;
        }
        let _future = self
            .editors
            .update(cx, |editors, _| editors.flush(&self.key));
        true
    }
    fn use_alternative(
        &mut self,
        alternative: &surtitle_core::SubtitleReviewAlternative,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.done || self.editors.read(cx).frozen() {
            return;
        }
        let Some(view) = self.editors.read(cx).view(&self.key) else {
            return;
        };
        if !view.ready || view.draft.as_ref().is_some_and(|draft| draft.stale) {
            return;
        }
        let mut fields = view.fields.clone();
        fields.insert("text".into(), alternative.text.clone());
        fields.insert("start".into(), precise(alternative.start_ms));
        fields.insert("end".into(), precise(alternative.end_ms));
        self.editors
            .update(cx, |editors, cx| editors.change(&self.key, fields, cx));
    }
    fn retranscribe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.done || self.editors.read(cx).frozen() {
            return;
        }
        let Some(options) = self.editors.read(cx).options(&self.key).cloned() else {
            return;
        };
        let cues = options.source_cues;
        let Some(first) = cues.first() else {
            return;
        };
        let intent = super::ai::AiIntent {
            media_id: options.media_id,
            kind: super::ai::AiKind::Transcription,
            start_ms: first.start_ms,
            end_ms: cues.last().unwrap().end_ms,
            focus_term: None,
        };
        let backend = self.session.read(cx).backend.clone();
        let flush = self
            .editors
            .update(cx, |editors, _| editors.flush(&self.key));
        let handle = window.window_handle();
        self.busy = true;
        run(&backend, cx, flush, move |this, result, cx| {
            this.busy = false;
            match result {
                Ok(()) => {
                    let session = this.session.clone();
                    let _ = handle.update(cx, |_, window, cx| {
                        crate::ui::modals::close_then(window, cx, move |cx| {
                            session.update(cx, |session, cx| session.request_ai(intent, cues, cx));
                        });
                    });
                }
                Err(error) => this.error = Some(error),
            }
        });
    }
    fn submission(
        &self,
        destination: surtitle_core::CardDestination,
        cx: &gpui_kit::App,
    ) -> Result<DraftAction, String> {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let registry = self.editors.read(cx);
        let view = registry
            .view(&self.key)
            .ok_or_else(|| t("編集画面を開き直してください", "Reopen the editor").to_owned())?;
        if view.draft.as_ref().is_some_and(|draft| draft.stale) {
            return Err(t(
                "出典が変わっています。現在の字幕を確認して関連付け直してください。",
                "Source changed; review and rebind first.",
            )
            .into());
        }
        let options = registry
            .options(&self.key)
            .ok_or_else(|| t("編集画面を開き直してください", "Reopen the editor").to_owned())?;
        let source = view
            .draft
            .as_ref()
            .map(|draft| &draft.draft.source_cues)
            .unwrap_or(&options.source_cues);
        let fields = &view.fields;
        let get = |key: &str| fields.get(key).cloned().unwrap_or_default();
        let first = source.first().ok_or_else(|| {
            t("元の字幕が見つかりません", "Subtitle source is missing").to_owned()
        })?;
        if options.kind == "subtitle" {
            let mut cue = first.clone();
            let start = get("start");
            let end = get("end");
            let untimed = first.timing_precision == "source_block";
            // Older editor drafts prefilled the submitted interval without user timing.
            let inherited_bounds = view.draft.is_some()
                && untimed
                && parse_time(&start) == Some(first.start_ms)
                && parse_time(&end) == Some(first.end_ms)
                && !fields.contains_key("authorTimes");
            if !(untimed && start.trim().is_empty() && end.trim().is_empty() || inherited_bounds) {
                let start_ms = parse_time(&start)
                    .ok_or(t("開始時刻を確認してください", "Check start time"))?;
                let end_ms =
                    parse_time(&end).ok_or(t("終了時刻を確認してください", "Check end time"))?;
                if end_ms <= start_ms
                    || untimed && (start_ms < first.start_ms || end_ms > first.end_ms)
                {
                    return Err(t(
                        "元音声の範囲内で開始より後の終了時刻を入力してください",
                        "Enter an end after the start, within the source audio",
                    )
                    .into());
                }
                cue.start_ms = start_ms;
                cue.end_ms = end_ms;
                cue.timing_precision = "cue".into();
                if let Some(reading) = &mut cue.reading {
                    reading.listen_range_ms = None;
                    if !reading.valid_for(start_ms, end_ms, "cue") {
                        cue.reading = None;
                    }
                }
            }
            cue.text = get("text").trim().into();
            if cue.text.is_empty() {
                return Err(t("字幕を入力してください", "Enter subtitle text").into());
            }
            cue.translation = nonempty(get("translation"));
            cue.status = "confirmed".into();
            cue.review_issues.clear();
            Ok(DraftAction::Subtitle(cue))
        } else {
            let term = get("term").trim().to_owned();
            if term.is_empty() && destination == surtitle_core::CardDestination::New {
                return Err(t("フレーズを入力してください", "Enter a phrase").into());
            }
            let source_range = if fields.contains_key("audioStart") {
                let start_ms = parse_time(&get("audioStart"))
                    .ok_or(t("音声の開始時刻を確認してください", "Check audio start"))?;
                let end_ms = parse_time(&get("audioEnd"))
                    .ok_or(t("音声の終了時刻を確認してください", "Check audio end"))?;
                Some(surtitle_core::AudioClipRange { start_ms, end_ms })
            } else {
                None
            };
            Ok(DraftAction::Phrase(
                SaveCard {
                    media_id: options.media_id.clone(),
                    segment_id: first.id.clone(),
                    source_cue_ids: source.iter().map(|cue| cue.id.clone()).collect(),
                    source_range,
                    term,
                    meaning: get("meaning"),
                    example: get("example"),
                    explanation: nonempty(get("explanation")),
                    translation: nonempty(get("translation")),
                },
                destination,
            ))
        }
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        self.save_to(surtitle_core::CardDestination::New, cx);
    }

    fn save_to(&mut self, destination: surtitle_core::CardDestination, cx: &mut Context<Self>) {
        if self.busy || self.done || self.editors.read(cx).frozen() {
            return;
        }
        let action = match self.submission(destination, cx) {
            Ok(action) => action,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        self.dispatch(action, cx);
    }
    fn preview_audio(&mut self, cx: &mut Context<Self>) {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        if self.busy || self.previewing || self.editors.read(cx).frozen() {
            return;
        }
        let registry = self.editors.read(cx);
        let Some(view) = registry.view(&self.key) else {
            return;
        };
        let Some(options) = registry.options(&self.key) else {
            return;
        };
        let source = view
            .draft
            .as_ref()
            .map(|draft| &draft.draft.source_cues)
            .unwrap_or(&options.source_cues);
        let range = if options.kind == "subtitle" {
            let start = view
                .fields
                .get("start")
                .and_then(|v| parse_time(v))
                .ok_or_else(|| t("開始時刻を確認してください", "Check start time").to_owned());
            let end = view
                .fields
                .get("end")
                .and_then(|v| parse_time(v))
                .ok_or_else(|| t("終了時刻を確認してください", "Check end time").to_owned());
            start.and_then(|s| {
                end.and_then(|e| {
                    if e > s {
                        Ok((s, e))
                    } else {
                        Err(t("終了は開始より後にしてください", "End must follow start").into())
                    }
                })
            })
        } else if view.fields.contains_key("audioStart") {
            let start = view
                .fields
                .get("audioStart")
                .and_then(|v| parse_time(v))
                .ok_or_else(|| {
                    t("音声の開始時刻を確認してください", "Check audio start").to_owned()
                });
            let end = view
                .fields
                .get("audioEnd")
                .and_then(|v| parse_time(v))
                .ok_or_else(|| t("音声の終了時刻を確認してください", "Check audio end").to_owned());
            start.and_then(|s| {
                end.and_then(|e| {
                    if e <= s {
                        Err(t(
                            "音声の終了は開始より後にしてください",
                            "Audio end must follow start",
                        )
                        .into())
                    } else if e - s > 180_000 {
                        Err(t(
                            "保存できる音声は3分以内です",
                            "Audio range must be at most 3 minutes",
                        )
                        .into())
                    } else {
                        Ok((s, e))
                    }
                })
            })
        } else if let (Some(first), Some(last)) = (source.first(), source.last()) {
            Ok((first.start_ms, last.end_ms))
        } else {
            Err(t("元の字幕が見つかりません", "Subtitle source is missing").into())
        };
        let (start_ms, end_ms) = match range {
            Ok(range) => range,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let media_id = options.media_id.clone();
        let backend = self.session.read(cx).backend.clone();
        let preview = crate::commands::playback::preview_media_range(
            backend.host.clone(),
            &backend.state,
            media_id,
            start_ms,
            end_ms,
        );
        self.previewing = true;
        self.error = None;
        run(&backend, cx, preview, |this, result, _| {
            this.previewing = false;
            if let Err(error) = result {
                this.error = Some(error);
            }
        });
    }
    fn set_term_from_text(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.done || self.editors.read(cx).frozen() {
            return;
        }
        let value = value.trim().to_owned();
        if value.is_empty() {
            return;
        }
        if value.len() >= 4096 {
            let ja = self.session.read(cx).text("ja", "en") == "ja";
            self.error = Some(
                if ja {
                    "語句が長すぎます（4096バイト未満にしてください）"
                } else {
                    "Phrase is too long (must be under 4096 bytes)"
                }
                .into(),
            );
            cx.notify();
            return;
        }
        let Some(view) = self.editors.read(cx).view(&self.key) else {
            return;
        };
        let mut fields = view.fields.clone();
        fields.insert("term".into(), value.clone());
        self.delivered.insert("term".into(), value.clone());
        if let Some(input) = self.inputs.get("term") {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.editors
            .update(cx, |editors, cx| editors.change(&self.key, fields, cx));
        self.error = None;
        cx.notify();
    }
    fn dispatch(&mut self, action: DraftAction, cx: &mut Context<Self>) {
        self.busy = true;
        let backend = self.session.read(cx).backend.clone();
        let task = self
            .editors
            .update(cx, |editors, _| editors.action(&self.key, action));
        run(&backend, cx, task, |this, result, cx| {
            this.busy = false;
            match result {
                Ok(DraftOutcome::Saved(None)) => {
                    this.done = true;
                    this.error = None;
                    this.session.update(cx, |session, cx| {
                        session.refresh(cx);
                        session.toast(
                            super::toasts::ToastKind::Success,
                            None,
                            session.text("変更を保存しました", "Changes saved"),
                            cx,
                        );
                    });
                    if this.inline {
                        return;
                    }
                    let handle = this.window;
                    let _ = handle.update(cx, |_, window, cx| {
                        crate::ui::modals::request_close(window, cx);
                    });
                }
                Ok(DraftOutcome::Saved(Some(warning))) => {
                    this.done = true;
                    this.error = Some(warning);
                    this.session.update(cx, |session, cx| session.refresh(cx));
                    let close_focus = this.close_focus.clone();
                    let handle = this.window;
                    let _ = handle.update(cx, |_, window, cx| {
                        close_focus.focus(window, cx);
                    });
                }
                Ok(DraftOutcome::Rebound) => {
                    this.error = None;
                    this.rebind_preview = None;
                }
                Err(error) => this.error = Some(error),
            }
        });
    }
    fn focus_composing(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.inputs.values().any(|input| {
            input.read(cx).focus_handle(cx).is_focused(window)
                && input.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                })
        })
    }
    fn try_shortcut_save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.choosing_card {
            return false;
        }
        if self.focus_composing(window, cx) {
            return true;
        }
        let view = self.editors.read(cx).view(&self.key);
        let stale = view.is_some_and(|v| v.draft.as_ref().is_some_and(|d| d.stale));
        let ready = view.is_some_and(|v| v.ready);
        if ready && !stale && !self.busy && !self.done && !self.editors.read(cx).frozen() {
            self.save(cx);
            return true;
        }
        false
    }
    fn preview_audio_button(&self, ready: bool, cx: &mut Context<Self>) -> Button {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let label = if ja {
            "原音を試聴"
        } else {
            "Preview audio"
        };
        compact_button("source-preview-audio")
            .ghost()
            .icon(IconName::Volume2)
            .accessibility_id("source-preview-audio")
            .label(label)
            .disabled(self.busy || self.previewing || !ready || self.editors.read(cx).frozen())
            .on_click(cx.listener(|this, _, _, cx| this.preview_audio(cx)))
    }
    fn rebind(&mut self, cx: &mut Context<Self>) {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        if self.busy || self.editors.read(cx).frozen() {
            return;
        }
        let Some(options) = self.editors.read(cx).options(&self.key).cloned() else {
            return;
        };
        self.busy = true;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        run(
            &backend,
            cx,
            async move {
                let all = crate::commands::subtitles::list_segments(&state, options.media_id)?;
                options
                    .source_cues
                    .iter()
                    .map(|source| {
                        all.iter()
                            .find(|cue| cue.id == source.id)
                            .cloned()
                            .ok_or_else(|| {
                                t(
                                    "元の字幕が見つかりません。字幕を選び直してください",
                                    "Select the new subtitle source",
                                )
                                .to_owned()
                            })
                    })
                    .collect::<Result<Vec<_>, _>>()
            },
            |this, result, _| {
                this.busy = false;
                match result {
                    Ok(cues) => this.rebind_preview = Some(cues),
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
}
impl Render for SourceForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let (ready, stale, saving, view_error, draft_cues, term_empty, example_nonempty) = {
            let view = self.editors.read(cx).view(&self.key);
            (
                view.is_some_and(|view| view.ready),
                view.is_some_and(|view| view.draft.as_ref().is_some_and(|draft| draft.stale)),
                view.is_some_and(|view| view.saving),
                view.and_then(|view| view.error.clone()),
                view.and_then(|view| {
                    view.draft
                        .as_ref()
                        .map(|view| view.draft.source_cues.clone())
                }),
                view.and_then(|view| view.fields.get("term"))
                    .is_none_or(|term| term.trim().is_empty()),
                view.and_then(|view| view.fields.get("example"))
                    .is_some_and(|example| !example.trim().is_empty()),
            )
        };
        let disabled = self.busy || self.done || !ready || self.editors.read(cx).frozen();
        let error = self.error.clone().or(view_error);
        let source = draft_cues
            .or_else(|| {
                self.editors
                    .read(cx)
                    .options(&self.key)
                    .map(|options| options.source_cues.clone())
            })
            .unwrap_or_default();
        let source_title = source.first().and_then(|cue| {
            let snapshot = self.session.read(cx).snapshot.as_ref()?;
            snapshot
                .media
                .iter()
                .find(|m| m.id == cue.media_id)
                .map(|m| m.title.clone())
        });
        let picker = if self.choosing_card && !self.done {
            self.session
                .read(cx)
                .snapshot
                .as_ref()
                .and_then(|snapshot| {
                    let cue = source.first()?;
                    let media = snapshot
                        .media
                        .iter()
                        .find(|media| media.id == cue.media_id)?;
                    let form = cx.entity().downgrade();
                    Some(super::cards::destination_picker(
                        &self.card_search,
                        &snapshot.cards,
                        &media.learning_language,
                        None,
                        disabled || stale,
                        ja,
                        cx,
                        move |id, _, cx| {
                            let _ = form.update(cx, |this, cx| {
                                this.save_to(surtitle_core::CardDestination::Existing(id), cx);
                            });
                        },
                    ))
                })
        } else {
            None
        };
        let saved_silence = self
            .editors
            .read(cx)
            .view(&self.key)
            .and_then(|view| view.fields.get("confirmedNoSpeech"))
            .is_some_and(|value| value == "true");
        let is_subtitle = self
            .editors
            .read(cx)
            .options(&self.key)
            .is_some_and(|options| options.kind == "subtitle");
        if self.inline && ready && !disabled && !self.focused_initial {
            self.focused_initial = true;
            self.save_focus.focus(window, cx);
        }
        if !self.inline && ready && !disabled && !self.focused_initial {
            self.focused_initial = true;
            let any_focused = self
                .inputs
                .values()
                .any(|input| input.read(cx).focus_handle(cx).is_focused(window));
            if !any_focused {
                let target = if is_subtitle {
                    "text"
                } else if term_empty {
                    "term"
                } else {
                    "meaning"
                };
                if let Some(input) = self.inputs.get(target) {
                    input.read(cx).focus_handle(cx).focus(window, cx);
                }
            }
        }
        let live_selected = gpui_kit::base::TextSelection::selected_text(window, cx)
            .trim()
            .to_owned();
        if !live_selected.is_empty() {
            self.retained_selection = Some(live_selected.clone());
            self.clear_retained_after_up = false;
        }
        let has_selected_text = !live_selected.is_empty() || self.retained_selection.is_some();
        let field = |name: &str, label: &'static str, height: f32| {
            column()
                .gap_1()
                .flex_shrink_0()
                .min_w_0()
                .child(div().text_size(px(14.)).child(label))
                .children(self.inputs.get(name).map(|input| {
                    Textarea::new(input)
                        .accessibility_id(format!("source-{name}"))
                        .aria_label(label)
                        .disabled(disabled)
                        .when(self.inline, |input| input.min_h(px(height)))
                        .when(!self.inline, |input| input.h(px(height)))
                }))
        };
        let statuses = [
            t("保存しました", "Saved"),
            t("下書きを読み込み中…", "Loading draft…"),
            t("下書きを保存中…", "Saving draft…"),
            t(
                "入力は自動保存されます。あとで続けることもできます。",
                "Your input is saved automatically. You can continue later.",
            ),
        ];
        let status = statuses[if self.done {
            0
        } else if !ready {
            1
        } else if saving {
            2
        } else {
            3
        }];
        let close_labels = [t("閉じる", "Close"), t("あとで続ける", "Continue later")];
        let close_label = close_labels[usize::from(!self.done)];
        let tokens = surfaces(cx);
        let root_bg = if self.inline {
            cx.theme().background
        } else {
            tokens.flyout
        };
        super::keyboard::form_tab_navigation(column())
            .id("source-editor")
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .gap_0()
            .bg(root_bg)
            .text_color(cx.theme().foreground)
            .capture_key_down(cx.listener(|this, _, window, cx| {
                if this.clear_retained_after_up
                    && gpui_kit::base::TextSelection::selected_text(window, cx)
                        .trim()
                        .is_empty()
                {
                    this.clear_retained_after_up = false;
                    this.retained_selection = None;
                }
            }))
            .capture_action(cx.listener(|this, action: &gpui_kit::base::input::Enter, window, cx| {
                if !action.secondary || action.shift {
                    cx.propagate();
                    return;
                }
                if this.try_shortcut_save(window, cx) {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                if !event.is_held
                    && !event.prefer_character_input
                    && event.keystroke.key == "enter"
                    && (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
                    && !event.keystroke.modifiers.alt
                    && !event.keystroke.modifiers.shift
                    && this.try_shortcut_save(window, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .child({
                let entity = cx.entity().downgrade();
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        let down_entity = entity.clone();
                        window.on_mouse_event(
                            move |event: &gpui_kit::MouseDownEvent, phase, window, cx| {
                                if phase.capture() && event.button == gpui_kit::MouseButton::Left {
                                    let live =
                                        gpui_kit::base::TextSelection::selected_text(window, cx)
                                            .trim()
                                            .to_owned();
                                    let _ = down_entity.update(cx, |this, _| {
                                        if !live.is_empty() {
                                            this.retained_selection = Some(live);
                                            this.clear_retained_after_up = false;
                                        } else if this.clear_retained_after_up {
                                            this.clear_retained_after_up = false;
                                            this.retained_selection = None;
                                        }
                                    });
                                }
                            },
                        );
                        let move_entity = entity.clone();
                        window.on_mouse_event(
                            move |_: &gpui_kit::MouseMoveEvent, phase, window, cx| {
                                if phase.capture() {
                                    let live =
                                        gpui_kit::base::TextSelection::selected_text(window, cx)
                                            .trim()
                                            .to_owned();
                                    if !live.is_empty() {
                                        let _ = move_entity.update(cx, |this, cx| {
                                            let changed = this.retained_selection.as_deref()
                                                != Some(live.as_str());
                                            this.retained_selection = Some(live);
                                            this.clear_retained_after_up = false;
                                            if changed {
                                                cx.notify();
                                            }
                                        });
                                    }
                                }
                            },
                        );
                        let up_entity = entity;
                        window.on_mouse_event(
                            move |event: &gpui_kit::MouseUpEvent, phase, window, cx| {
                                if event.button != gpui_kit::MouseButton::Left {
                                    return;
                                }
                                let live = gpui_kit::base::TextSelection::selected_text(window, cx)
                                    .trim()
                                    .to_owned();
                                if phase.capture() {
                                    let _ = up_entity.update(cx, |this, cx| {
                                        if !live.is_empty() {
                                            this.retained_selection = Some(live);
                                            this.clear_retained_after_up = false;
                                            cx.notify();
                                        } else if this.retained_selection.is_some() {
                                            this.clear_retained_after_up = true;
                                        }
                                    });
                                } else {
                                    let _ = up_entity.update(cx, |this, cx| {
                                        if !live.is_empty() {
                                            this.retained_selection = Some(live);
                                            this.clear_retained_after_up = false;
                                            cx.notify();
                                        } else if this.clear_retained_after_up {
                                            this.clear_retained_after_up = false;
                                            if this.retained_selection.take().is_some() {
                                                cx.notify();
                                            }
                                        }
                                    });
                                }
                            },
                        );
                    },
                )
                .absolute()
                .size_0()
            })
            .when(!self.inline, |page|page.child(column().flex_shrink_0().px_5().py_4().gap_1()
                .border_b_1().border_color(cx.theme().border)
                .child(dialog_title(if is_subtitle { t("字幕を編集", "Edit subtitle") } else { t("フレーズを保存", "Save phrase") }))
                .child(muted(if is_subtitle {
                    t("原音と照らして字幕と翻訳を確認します。", "Check the subtitle and translation against the source audio.")
                } else {
                    t("音声と元の文脈を残して、覚えておきたい表現を復習します。", "Keep audio and original context with a phrase worth remembering.")
                })))
            )
            .child(div().relative().flex_1().min_h(px(0.)).min_w(px(0.))
                .child(column().id("source-editor-scroll").test_support().size_full().overflow_y_scroll().track_scroll(&self.scroll).p_5().gap_4()
            .when(is_subtitle, |body| body.child(column().gap_2().p_3().rounded(px(8.)).border_1().border_color(cx.theme().border)
                .child(row().justify_between().gap_2()
                    .child(muted(t("元の字幕・出典", "Original subtitle and source")))
                    .child(self.preview_audio_button(ready, cx)))
                .children(source.iter().map(|cue|div().child(format!("{}–{}  {}", precise(cue.start_ms), precise(cue.end_ms), cue.text))))
                .when(source.iter().any(|cue|cue.timing_precision=="source_block"), |body|body.child(muted(t("開始と終了を両方入力して保存すると同期字幕になります。本文だけを修正するときは時刻を空欄にしてください。", "Enter and save both times to synchronize this subtitle. Leave them blank to edit only the text."))))))
            .when(is_subtitle, |body|body
                .children(source.iter().flat_map(|cue|cue.review_issues.iter()).enumerate().map(|(issue_index, issue)| {
                    column().p_3().border_1().border_color(cx.theme().border)
                        .child(muted(format!("{}–{} · {}", precise(issue.start_ms), precise(issue.end_ms), match issue.kind.as_str() { "boundary_conflict" => t("境界で候補が一致していません", "Conflicting boundary alternatives"), "forced_chunk_boundary" => t("休止のない位置で分割しました。欠落・重複を原音で確認してください", "Split without a pause; check missing or repeated words"), _ => t("生成結果を確認してください", "Check the generated result") })))
                        .children(issue.alternatives.iter().enumerate().map(|(index, alternative)| {
                            let alternative = alternative.clone();
                            column().child(div().child(format!("{}–{}  {}", precise(alternative.start_ms), precise(alternative.end_ms), alternative.text)))
                                .child(compact_button(format!("source-alternative-{issue_index}-{index}")).self_start().ghost().accessibility_id(format!("source-alternative-{issue_index}-{index}")).label(t("この候補を使う", "Use this alternative")).disabled(disabled||stale).on_click(cx.listener(move |this,_,_,cx|this.use_alternative(&alternative,cx))))
                        }))
                }))
                .child(compact_button("source-retranscribe").self_start().ghost().accessibility_id("source-retranscribe").label(t("この区間を再文字起こし", "Transcribe this range again")).disabled(disabled||stale).on_click(cx.listener(|this,_,window,cx|this.retranscribe(window,cx)))))
            .when(is_subtitle, |body| body
                .child(row().items_start().flex_shrink_0()
                    .child(field("start", t("開始", "From"), 40.).flex_1())
                    .child(field("end", t("終了", "To"), 40.).flex_1()))
                .child(field("text", t("字幕", "Subtitle"), 112.))
                .child(field("translation", t("翻訳", "Translation"), 88.)))
            .when(!is_subtitle, |body| body
                .when(self.inline, |body| body
                    .child(row().justify_between().gap_2()
                        .child(section_title(t("候補を編集", "Edit candidate")))
                        .child(self.preview_audio_button(ready, cx)))
                    .child(field("term", t("語彙・フレーズ", "Word or phrase"), 40.))
                    .child(field("meaning", t("意味", "Meaning"), 72.)))
                .child(column().gap_2().p_3().rounded(px(8.)).border_1().border_color(cx.theme().border)
                    .child(row().justify_between().gap_2()
                        .child(muted(t("復習に残す音声と出典", "Audio and source for review")))
                        .when(!self.inline, |row| row.child(self.preview_audio_button(ready, cx))))
                    .when_some(source_title.filter(|_| self.inline), |body, title| {
                        body.child(section_title(title.clone()).id("notebook-source-title")
                            .role(gpui_kit::accesskit::Role::Label).aria_label(title.clone()).aria_value(title)
                            .w_full().min_w_0().whitespace_normal().test_support())
                    })
                    .children(source.iter().enumerate().map(|(cue_index, cue)| {
                        row().items_start().gap_2()
                            .child(div().text_size(px(TEXT_CAPTION)).text_color(cx.theme().muted_foreground).font_features(tabular_numbers()).child(format!("{}–{}", precise(cue.start_ms), precise(cue.end_ms))))
                            .child(
                                div()
                                    .id(("source-cue-accessible", cue_index))
                                    .test_support()
                                    .flex_1()
                                    .min_w_0()
                                    .child(gpui_kit::base::SelectableText::new(
                                        ("source-cue-text", cue_index),
                                        cue.text.clone(),
                                    )),
                            )
                    }))
                    .when(!self.inline, |body|body.child(row().flex_wrap().gap_2()
                        .child(compact_button("source-use-selection").ghost().accessibility_id("source-use-selection").label(t("選択箇所を語句に入れる", "Use selection as phrase")).disabled(disabled || !has_selected_text).on_click(cx.listener(|this, _, window, cx| {
                            let live = gpui_kit::base::TextSelection::selected_text(window, cx)
                                .trim()
                                .to_owned();
                            this.clear_retained_after_up = false;
                            let selected = if !live.is_empty() {
                                this.retained_selection = None;
                                live
                            } else {
                                this.retained_selection.take().unwrap_or_default()
                            };
                            this.set_term_from_text(selected, window, cx);
                        })))
                        .child(compact_button("source-use-example").ghost().accessibility_id("source-use-example").label(t("例文全体を語句に入れる", "Use example as phrase")).disabled(disabled || !example_nonempty).on_click(cx.listener(|this, _, window, cx| {
                            let example = this.editors.read(cx).view(&this.key).and_then(|v| v.fields.get("example").cloned()).unwrap_or_default();
                            this.set_term_from_text(example, window, cx);
                        })))))
                    .when(self.inputs.contains_key("audioStart"), |body| body
                        .child(muted(t("発話の正確な時刻は未確定です。取得元の範囲内で、保存する音声を選んでください（3分以内）。", "Exact speech timing is unavailable. Select up to 3 minutes within the source audio range to save.")))
                        .child(row().items_start().flex_shrink_0()
                            .child(field("audioStart", t("音声の開始", "Audio from"), 40.).flex_1())
                            .child(field("audioEnd", t("音声の終了", "Audio to"), 40.).flex_1()))))
                .when(!self.inline, |body| body
                    .child(field("term", t("語彙・フレーズ", "Word or phrase"), 40.))
                    .child(field("meaning", t("意味", "Meaning"), 72.)))
                .when(self.inline, |body|body.child(compact_button("candidate-edit-context").ghost().self_start()
                    .label(if self.edit_context { t("例文とメモを閉じる", "Hide example and notes") } else { t("例文とメモを編集", "Edit example and notes") })
                    .on_click(cx.listener(|this,_,_,cx|{this.edit_context = !this.edit_context; cx.notify();}))))
                .when(!self.inline || self.edit_context, |body|body.child(field("example", t("説明用の例文", "Example sentence"), 96.))
                .when(self.inputs.contains_key("translation"), |form| form
                    .child(field("translation", t("場面の訳", "Scene translation"), 72.)))
                .child(field("explanation", t("使い方・メモ（任意）", "Usage or notes (optional)"), 72.))))
            .when_some(picker, |body, picker| body.child(picker))
            .when(saved_silence, |body| body.child(muted(t("発話なしと記録", "Marked as no speech"))))
            .when(stale && source.is_empty(), |body| body.child(muted(t("この下書きは教材に保存されています。本文と時刻を引き続き編集できます。", "This draft is saved with the media. You can keep editing its text and times."))))
            .when(stale && !source.is_empty(), |body| {
                body.child(
                    div().child(t("出典が変わっています。関連付け前に現在の字幕を確認してください。", "The source changed. Review the current subtitles before rebinding.")),
                )
            })
            .when(!self.done && !source.is_empty() && (stale || self.rebind_preview.is_some()), |body| {
                body.child(
                    compact_button("inspect-source").self_start().ghost().accessibility_id("inspect-source")
                        .label(t("現在の出典を確認", "Review current source"))
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, _, cx| this.rebind(cx))),
                )
            })
            .when_some(self.rebind_preview.clone(), |body, cues| {
                body.child(
                    column()
                        .p_3()
                        .border_1()
                        .border_color(cx.theme().border)
                        .children(cues.iter().map(|cue| {
                            div().child(format!(
                                "{}–{}  {}",
                                precise(cue.start_ms),
                                precise(cue.end_ms),
                                cue.text
                            ))
                        }))
                        .child(
                            compact_button("rebind-source").self_start().accessibility_id("rebind-source")
                                .label(t("この出典に関連付ける", "Use this source"))
                                .disabled(disabled)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.dispatch(DraftAction::Rebind(cues.clone()), cx)
                                })),
                        ),
                )
            })
            .when_some(error, |body, error| {
                body.child(div().id("source-error").test_support().role(gpui_kit::accesskit::Role::Alert)
                    .accessibility_id("source-error").aria_label(error.clone()).aria_value(error.clone())
                    .text_color(cx.theme().danger).child(error))
            }))
                .when(!self.inline, |container| {
                    container.child(super::scrollbar::Scrollbar::vertical(
                        "source-editor-scrollbar",
                        &self.scroll,
                    ))
                }))
            .child(
                column().flex_shrink_0().px_5().py_4().gap_3().border_t_1().border_color(cx.theme().border)
                    .when(self.inline && window.viewport_size().height < px(600.), |footer| footer.flex_row().items_center().justify_between().flex_wrap().py_2())
                    .child(state_message(status, &statuses).text_size(px(13.)).text_color(cx.theme().muted_foreground))
                    .child(row().justify_end().flex_wrap()
                    .when(!self.inline, |row|row.child(
                        button("close-source")
                            .track_focus(&self.close_focus)
                            .accessibility_id("close-source")
                            .child(state_label(close_label, &close_labels))
                            .accessibility_label(close_label)
                            .disabled(self.busy)
                            .on_click(|_, window, cx| { crate::ui::modals::request_close(window, cx); }),
                    ))
                    .when(!is_subtitle, |row| row.child(compact_button("choose-example-card").ghost()
                        .accessibility_id("choose-example-card")
                        .label(t("既存カードに用例を追加", "Add example to existing card"))
                        .disabled(disabled || stale)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.choosing_card = !this.choosing_card;
                            if this.choosing_card { this.card_search.read(cx).focus_handle(cx).focus(window, cx); }
                            cx.notify();
                        }))))
                    .child({
                        let save_label = if is_subtitle {
                            t("内容を確認して保存", "Confirm and save")
                        } else {
                            t("新しいカードにする", "Create new card")
                        };
                        let shortcut = if cfg!(target_os = "macos") {
                            "⌘Enter"
                        } else {
                            "Ctrl+Enter"
                        };
                        button("save-source").track_focus(&self.save_focus)
                            .accessibility_id("save-source")
                            .primary()
                            .accessibility_label(save_label)
                            .tooltip(format!("{save_label} ({shortcut})"))
                            .child(
                                row()
                                    .gap_2()
                                    .child(save_label)
                                    .child(div().text_size(px(TEXT_CAPTION)).child(shortcut)),
                            )
                            .disabled(disabled || stale)
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                    })),
            )
    }
}
fn nonempty(value: String) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}
fn precise(ms: u64) -> String {
    format!("{}.{:03}", super::library::timestamp(ms), ms % 1000)
}
fn parse_time(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    let (whole, fraction) = raw.split_once('.').unwrap_or((raw, ""));
    if raw.ends_with('.')
        || fraction.len() > 3
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let parts: Vec<_> = whole.split(':').collect();
    if !(1..=3).contains(&parts.len()) {
        return None;
    }
    let mut seconds = 0u64;
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let value = part.parse::<u64>().ok()?;
        if index > 0 && (part.len() > 2 || value >= 60) {
            return None;
        }
        seconds = seconds.checked_mul(60)?.checked_add(value)?;
    }
    let milliseconds = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u64>().ok()? * 10u64.pow(3 - fraction.len() as u32)
    };
    seconds.checked_mul(1000)?.checked_add(milliseconds)
}
