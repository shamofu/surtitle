// SPDX-License-Identifier: GPL-3.0-or-later
//! Readable local unfinished input. Reopening never grants source or AI authority.
use super::{
    editors::EditorRegistry,
    scrollbar::Scrollbar,
    session::{Session, UiEvent, run},
    source_editors::SourceEditors,
    source_form,
    style::*,
    toasts::ToastKind,
};
use gpui_kit::base::{Disableable, Selectable, SelectableText, TestSupportExt};
use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    AppContext, ClipboardItem, Context, Entity, EventEmitter, FontFallbacks, ScrollHandle,
    SharedString, Subscription, Window, div, font, prelude::*, px,
};
use std::sync::atomic::Ordering;
use surtitle_core::workspace::UiDraft;

mod data;
pub(crate) use data::{RecoveryItem, discard};

#[derive(Clone, Debug)]
pub(crate) enum RecoveryAction {
    OpenUi { draft: UiDraft, recover: bool },
    ResumeAiRequest { id: String },
    Discard(Box<RecoveryItem>),
}

pub(crate) struct RecoveryView {
    session: Entity<Session>,
    editors: Entity<EditorRegistry>,
    sources: Entity<SourceEditors>,
    rows: Vec<RecoveryItem>,
    selected: Option<String>,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    loading: bool,
    refresh_again: bool,
    busy: bool,
    generation: u64,
    error: Option<String>,
    result: Option<(ToastKind, &'static str)>,
    _subscriptions: Vec<Subscription>,
}
impl EventEmitter<RecoveryAction> for RecoveryView {}

pub(crate) fn open(
    session: Entity<Session>,
    editors: Entity<EditorRegistry>,
    sources: Entity<SourceEditors>,
    cx: &mut gpui_kit::App,
) -> anyhow::Result<Entity<RecoveryView>> {
    let ja = session.read(cx).text("ja", "en") == "ja";
    let t = move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
    anyhow::ensure!(
        !editors.read(cx).frozen() && !sources.read(cx).frozen(),
        "{}",
        t(
            "保存処理の完了を待っています。",
            "Saving is still in progress.",
        )
    );
    Ok(cx.new(|cx| RecoveryView::new(session, editors, sources, cx)))
}

impl RecoveryView {
    fn new(
        session: Entity<Session>,
        editors: Entity<EditorRegistry>,
        sources: Entity<SourceEditors>,
        cx: &mut Context<Self>,
    ) -> Self {
        let generation = session.read(cx).backend.generation.load(Ordering::Acquire);
        let changes = cx.subscribe(&session, |this, _, event: &UiEvent, cx| {
            let generation = this.session.read(cx).backend.generation.load(Ordering::Acquire);
            if generation != this.generation {
                this.generation = generation;
                this.loading = false;
                this.rows.clear();
                this.selected = None;
                this.refresh(cx);
            } else if matches!(event, UiEvent::Changed(change) if change.domain == crate::application::changes::ChangeDomain::Drafts) {
                this.refresh(cx);
            }
            cx.notify();
        });
        let editing = cx.observe(&editors, |_, _, cx| cx.notify());
        let source_changes = cx.observe(&sources, |this, _, cx| this.refresh(cx));
        let mut this = Self {
            session,
            editors,
            sources,
            rows: vec![],
            selected: None,
            list_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            loading: false,
            refresh_again: false,
            busy: false,
            generation,
            error: None,
            result: None,
            _subscriptions: vec![changes, editing, source_changes],
        };
        this.refresh(cx);
        this
    }
    pub(in crate::ui) fn can_close(&self) -> bool {
        !self.busy
    }
    fn frozen(&self, cx: &gpui_kit::App) -> bool {
        self.busy
            || self.editors.read(cx).frozen()
            || self.sources.read(cx).frozen()
            || self.generation
                != self
                    .session
                    .read(cx)
                    .backend
                    .generation
                    .load(Ordering::Acquire)
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.frozen(cx) {
            return;
        }
        if self.loading {
            self.refresh_again = true;
            return;
        }
        self.loading = true;
        self.refresh_again = false;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let runtime = backend.host.runtime().clone();
        run(
            &backend,
            cx,
            async move {
                runtime
                    .spawn_blocking(move || data::load(&state))
                    .await
                    .map_err(|error| error.to_string())?
            },
            |this, result, cx| {
                this.loading = false;
                match result {
                    Ok(rows) => {
                        if this
                            .selected
                            .as_ref()
                            .is_none_or(|id| !rows.iter().any(|row| row.id() == *id))
                        {
                            this.selected = rows.first().map(RecoveryItem::id);
                        }
                        this.rows = rows;
                    }
                    Err(error) => this.error = Some(error),
                }
                if this.refresh_again {
                    this.refresh(cx);
                }
            },
        );
        cx.notify();
    }
    /// Root calls this only after collecting the mutation and releasing its gate.
    pub fn finish(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.busy = false;
        match result {
            Ok(()) => {
                self.error = None;
                let message = self
                    .session
                    .read(cx)
                    .text("下書きを破棄しました", "Draft discarded");
                self.result = Some((ToastKind::Success, message));
                self.session.update(cx, |session, cx| {
                    session.toast(ToastKind::Success, None, message, cx);
                });
            }
            Err(error) => self.error = Some(error),
        }
        self.refresh(cx);
    }
    fn confirm_discard(&mut self, item: RecoveryItem, cx: &mut Context<Self>) {
        if self.frozen(cx) || self.loading {
            return;
        }
        let session = self.session.read(cx);
        let view = cx.weak_entity();
        let generation = self.generation;
        let modal = super::modals::ConfirmModal {
            id: "discard-draft-modal",
            title: session.text("下書きを破棄しますか？", "Discard draft?").into(),
            body: session.text("この下書きだけを破棄します。保存済みの教材・字幕・フレーズは残ります。", "Only this draft will be discarded. Your saved media, subtitles and phrases will be kept.").into(),
            confirm_id: "confirm-discard-draft",
            confirm_label: session.text("破棄", "Discard").into(),
            cancel_id: "cancel-discard-draft",
            cancel_label: session.text("キャンセル", "Cancel").into(),
            destructive: true,
            on_confirm: std::rc::Rc::new(move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    if !this.frozen(cx) && !this.loading && this.generation == generation && this.selected.as_ref() == Some(&item.id()) {
                        this.busy = true;
                        this.result = None;
                        cx.emit(RecoveryAction::Discard(Box::new(item.clone())));
                        cx.notify();
                    }
                });
            }),
        };
        self.session
            .update(cx, |session, cx| session.open_confirm(modal, cx));
    }
    fn reopen(
        &mut self,
        item: RecoveryItem,
        recover: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.frozen(cx) {
            return;
        }
        match item {
            RecoveryItem::Ui(draft) if draft.archive_id.is_none() => {
                let entity = cx.entity();
                crate::ui::modals::close_then(window, cx, move |cx| {
                    entity.update(cx, |_, cx| {
                        cx.emit(RecoveryAction::OpenUi { draft, recover })
                    });
                });
            }
            RecoveryItem::Source(draft) => {
                if let Err(error) =
                    source_form::open_saved(self.session.clone(), self.sources.clone(), draft, cx)
                {
                    self.error = Some(error.to_string());
                }
            }
            RecoveryItem::Ai(value) => {
                let entity = cx.entity();
                crate::ui::modals::close_then(window, cx, move |cx| {
                    entity.update(cx, |_, cx| {
                        cx.emit(RecoveryAction::ResumeAiRequest { id: value.id })
                    });
                });
            }
            _ => {}
        }
        cx.notify();
    }
}
impl Render for RecoveryView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let selected = self
            .selected
            .as_ref()
            .and_then(|id| self.rows.iter().find(|row| row.id() == *id))
            .cloned();
        let raw = selected
            .as_ref()
            .map(|item| item.text(ja))
            .unwrap_or_default();
        let tokens = surfaces(cx);
        let mut mono = font(cx.theme().mono_font_family.clone());
        mono.fallbacks = Some(FontFallbacks::from_fonts(vec![
            "Cascadia Code".to_owned(),
            "Consolas".to_owned(),
        ]));
        let frozen = self.frozen(cx);
        let header_title = t("未完了の入力", "Unfinished input");
        super::keyboard::form_tab_navigation(column()).id("recovery-dialog").size_full().min_h(px(0.)).min_w(px(0.)).p_5().gap_3().bg(tokens.flyout).text_color(cx.theme().foreground)
            .child(row().justify_between().child(dialog_title(header_title).id("recovery-title").role(gpui_kit::accesskit::Role::Heading).aria_level(1).aria_label(header_title))
                .child(button("recovery-refresh").accessibility_id("recovery-refresh").label(t("更新", "Refresh")).disabled(frozen || self.loading).on_click(cx.listener(|this,_,_,cx| this.refresh(cx)))))
            .child(muted(t("以前の入力を確認して再開できます。出典が変わった内容や保存済みの記録は自動適用されません。", "Review input before continuing; changed sources and archived text are never applied automatically.")))
            .child(row().items_start().flex_1().min_h(px(0.)).min_w(px(0.))
                .child(div().relative().w(px(300.)).h_full().min_h(px(0.))
                    .child(column().id("recovery-list").size_full().overflow_y_scroll().track_scroll(&self.list_scroll).gap_2()
                    .child(state_message(if self.loading {t("読み込み中…", "Loading…")} else {t("未完了の入力はありません", "No unfinished input")}, &[t("読み込み中…", "Loading…"),t("未完了の入力はありません", "No unfinished input")]).text_size(px(TEXT_CAPTION)).text_color(cx.theme().muted_foreground).when(!self.loading && !self.rows.is_empty(), |status| status.invisible()))
                    .children(self.rows.iter().map(|item| {
                        let id = item.id(); let selected = self.selected.as_deref() == Some(&id);
                        let label = item.label(ja);
                        button(SharedString::from(id.clone()))
                            .w_full()
                            .justify_start()
                            .accessibility_id(format!("recovery-item-{id}"))
                            .accessibility_label(label.clone())
                            .selected(selected)
                            .child(div().truncate().w_full().text_left().child(label))
                            .on_click(cx.listener(move |this,_,_,cx| {this.selected=Some(id.clone());this.result=None;cx.notify();}))
                    })))
                    .child(Scrollbar::vertical("recovery-list-scrollbar", &self.list_scroll)))
                .child(column().flex_1().h_full().min_h(px(0.)).min_w(px(0.)).gap_2()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .rounded(px(RADIUS_SM))
                            .border_1()
                            .border_color(tokens.card_border)
                            .bg(tokens.card)
                            .child(
                                div()
                                    .id("recovery-content")
                                    .test_support()
                                    .accessibility_id("recovery-content")
                                    .role(gpui_kit::accesskit::Role::Document)
                                    .aria_label(t("保存済み入力", "Saved input"))
                                    .aria_value(raw.clone())
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.detail_scroll)
                                    .p_3()
                                    .font(mono)
                                    .text_size(px(TEXT_CAPTION))
                                    .line_height(reading_line_height())
                                    .child(SelectableText::new(
                                        SharedString::from(format!(
                                            "recovery-content-{}",
                                            self.selected.as_deref().unwrap_or("empty")
                                        )),
                                        raw,
                                    )),
                            )
                            .child(Scrollbar::vertical("recovery-content-scrollbar", &self.detail_scroll)),
                    )
                    .when_some(selected, |body, item| {
                        let copying = item.clone(); let opening = item.clone(); let recovering = item.clone(); let deleting = item.clone();
                        body.child(muted(item.status(ja)))
                            .child(row().flex_wrap()
                                .child(button("recovery-copy").accessibility_id("recovery-copy").label(t("内容をコピー", "Copy text")).on_click(cx.listener(move|this,_,window,cx|{
                                    let (kind, message) = if crate::desktop::clipboard_ready(window, cx) {
                                        cx.write_to_clipboard(ClipboardItem::new_string(copying.text(ja)));
                                        (ToastKind::Info, t("コピーしました", "Copied"))
                                    } else {
                                        (ToastKind::Warning, t("クリップボードを使用できません。もう一度お試しください。", "Clipboard busy. Try again."))
                                    };
                                    this.result = Some((kind, message));
                                    this.session.update(cx, |session, cx| session.toast(kind, None, message, cx));
                                    cx.notify();
                                })))
                                .when(item.can_open(), |buttons| buttons.child(button("recovery-open").accessibility_id("recovery-open").label(t("入力を開く", "Open input")).disabled(frozen).on_click(cx.listener(move|this,_,window,cx|this.reopen(opening.clone(),false,window,cx)))))
                                .when(item.can_recover(), |buttons| buttons.child(button("recovery-recover").accessibility_id("recovery-recover").label(t("以前の入力から続ける", "Recover input")).disabled(frozen).on_click(cx.listener(move|this,_,window,cx|this.reopen(recovering.clone(),true,window,cx)))))
                                .when(item.can_discard(), |buttons| buttons.child(button("recovery-discard").accessibility_id("recovery-discard").label(t("下書きを破棄", "Discard draft")).disabled(frozen || self.loading).on_click(cx.listener(move |this, _, _, cx| this.confirm_discard(deleting.clone(), cx)))))
                            )
                    })))
            .child(column().id("recovery-status").h(px(42.)).flex_shrink_0().overflow_y_scroll().gap_1()
                .when_some(self.result.filter(|_| self.error.is_none()), |body, (kind, message)| body.child(kind.status("recovery-result", message, cx)))
                .when_some(self.error.clone(), |body,error| body.child(div().id("recovery-error").role(gpui_kit::accesskit::Role::Alert).aria_label(error.clone()).text_color(cx.theme().danger).child(error))))
            .child(row().justify_end().child(button("recovery-close").accessibility_id("recovery-close").label(t("閉じる", "Close")).disabled(self.busy).on_click(|_,window,cx| { crate::ui::modals::request_close(window,cx); })))
    }
}
