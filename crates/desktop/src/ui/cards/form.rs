// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use gpui_kit::component::input::{InputEditsEvent, InputEvent, Textarea, TextareaState};

pub(in crate::ui) struct CardForm {
    card_id: String,
    session: Entity<Session>,
    pub(super) editors: Entity<EditorRegistry>,
    pub(super) window: Option<gpui_kit::AnyWindowHandle>,
    pub(super) key: Option<EditorKey>,
    fields: BTreeMap<&'static str, Entity<TextareaState>>,
    delivered: BTreeMap<&'static str, String>,
    pub(super) error: Option<String>,
    pub(super) busy: bool,
    generation: u64,
    deleted: bool,
    scroll: gpui_kit::ScrollHandle,
    _subscriptions: Vec<Subscription>,
}
impl CardForm {
    pub(in crate::ui) fn new(
        card_id: String,
        session: Entity<Session>,
        editors: Entity<EditorRegistry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let result = editors.update(cx, |registry, cx| registry.ensure("card", &card_id, cx));
        let (key, error) = match result {
            Ok(key) => (Some(key), None),
            Err(error) => (None, Some(error)),
        };
        let mut fields = BTreeMap::new();
        let mut subscriptions = vec![];
        for name in ["term", "meaning", "example", "translation", "explanation"] {
            let input = cx.new(|cx| TextareaState::new(window, cx));
            subscriptions.push(cx.subscribe(
                &input,
                move |this, _, event: &InputEditsEvent, cx| {
                    if let Some((_, text)) = event.edits().last() {
                        let raw = text.to_string();
                        this.delivered.insert(name, raw.clone());
                        if let Some(key) = this.key.clone() {
                            this.editors.update(cx, |registry, cx| {
                                registry.change(&key, [(name.to_owned(), raw)].into(), cx)
                            });
                        }
                    }
                },
            ));
            subscriptions.push(
                cx.subscribe(&input, move |this, _, event: &InputEvent, cx| {
                    let Some(key) = this.key.clone() else {
                        return;
                    };
                    if let InputEvent::Blur = event {
                        this.editors
                            .update(cx, |registry, cx| registry.blur(&key, cx));
                    }
                }),
            );
            fields.insert(name, input);
        }
        subscriptions.push(cx.observe(&editors, |_, _, cx| cx.notify()));
        let generation = session
            .read(cx)
            .backend
            .generation
            .load(std::sync::atomic::Ordering::Acquire);
        let mut this = Self {
            card_id,
            session,
            editors,
            window: Some(window.window_handle()),
            key,
            fields,
            delivered: BTreeMap::new(),
            error,
            busy: false,
            generation,
            deleted: false,
            scroll: gpui_kit::ScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        this.sync(window, cx);
        this
    }
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self
            .session
            .read(cx)
            .backend
            .generation
            .load(std::sync::atomic::Ordering::Acquire);
        if self.generation != generation {
            self.generation = generation;
            self.deleted = false;
            self.key = None;
            self.error = None;
        }
        if !self.editors.read(cx).frozen()
            && !self.deleted
            && self
                .key
                .as_ref()
                .is_none_or(|key| self.editors.read(cx).view(key).is_none())
            && self
                .session
                .read(cx)
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.cards.iter().any(|card| card.id == self.card_id))
        {
            self.key = self
                .editors
                .update(cx, |editors, cx| editors.ensure("card", &self.card_id, cx))
                .ok();
        }
        let Some(view) = self
            .key
            .as_ref()
            .and_then(|key| self.editors.read(cx).view(key))
        else {
            return;
        };
        let fields = view.fields.clone();
        for (name, input) in &self.fields {
            let value = fields.get(*name).cloned().unwrap_or_default();
            let current = input.read(cx).value().to_string();
            if current == self.delivered.get(name).cloned().unwrap_or_default() && current != value
            {
                input.update(cx, |input, cx| input.set_value(value.clone(), window, cx));
                self.delivered.insert(name, value);
            }
        }
    }
    pub(in crate::ui) fn can_close(&mut self, cx: &mut gpui_kit::App) -> bool {
        if self.busy || self.editors.read(cx).frozen() {
            return false;
        }
        if let Some(key) = &self.key {
            self.editors.update(cx, |editors, cx| editors.blur(key, cx));
        }
        true
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::ui::modals::request_close(window, cx);
    }
    pub(super) fn suspend(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.editors.read(cx).frozen() {
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let id = self.card_id.clone();
        let suspended = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.cards.iter().find(|card| card.id == id))
            .is_some_and(|card| card.suspended);
        run(
            &backend,
            cx,
            async move { commands::cards::suspend_card(&state, id, !suspended) },
            |this, result, _| this.error = result.err(),
        );
    }
    pub(super) fn delete(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.editors.read(cx).frozen() {
            return;
        }
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let form = cx.entity().downgrade();
        let modal = crate::ui::modals::ConfirmModal {
            id: "confirm-delete-card-modal",
            title: t("フレーズを削除しますか？", "Delete phrase?").into(),
            body: t(
                "このフレーズと復習記録を削除しますか？",
                "Delete this phrase and its review history?",
            )
            .into(),
            confirm_id: "confirm-delete-card",
            confirm_label: t("削除", "Delete").into(),
            cancel_id: "cancel-delete-card",
            cancel_label: t("キャンセル", "Cancel").into(),
            destructive: true,
            on_confirm: std::rc::Rc::new(move |_, cx| {
                let _ = form.update(cx, |this, cx| this.delete_with(async { true }, cx));
            }),
        };
        self.session
            .update(cx, |session, cx| session.open_confirm(modal, cx));
    }
    pub(in crate::ui) fn delete_with(
        &mut self,
        confirm: impl std::future::Future<Output = bool> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.editors.read(cx).frozen() {
            return;
        }
        self.busy = true;
        self.error = None;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let id = self.card_id.clone();
        let flush = self.editors.update(cx, |editors, cx| {
            editors.flush_all(FlushPurpose::Export, cx)
        });
        run(
            &backend,
            cx,
            async move {
                flush.await?;
                if confirm.await {
                    commands::cards::delete_card(&state, id)?;
                    Ok(true)
                } else {
                    Ok(false)
                }
            },
            |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(true) => {
                        this.deleted = true;
                        this.error = None;
                        if let Some(key) = this.key.as_ref()
                            && let Err(error) = this
                                .editors
                                .update(cx, |editors, cx| editors.retire(key, cx))
                        {
                            this.error = Some(error);
                        }
                        this.key = None;
                        this.session.update(cx, |session, cx| {
                            session.refresh(cx);
                            session.toast(
                                crate::ui::toasts::ToastKind::Success,
                                None,
                                session.text("フレーズを削除しました", "Phrase deleted"),
                                cx,
                            );
                        });
                        if this.error.is_none()
                            && let Some(window) = this.window
                        {
                            crate::ui::modals::request_close_for_entity(
                                window,
                                cx.entity().entity_id(),
                                cx,
                            );
                        }
                    }
                    Ok(false) => {}
                    Err(error) => this.error = Some(error),
                }
                if let Err(error) = this.editors.update(cx, |editors, cx| editors.resume(cx)) {
                    this.error = Some(error);
                }
            },
        );
    }
}
impl Render for CardForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let disabled = self.busy
            || self.editors.read(cx).frozen()
            || self.key.as_ref().is_none_or(|key| {
                self.editors
                    .read(cx)
                    .view(key)
                    .is_none_or(|view| !view.ready)
            });
        let saving = self
            .key
            .as_ref()
            .and_then(|key| self.editors.read(cx).view(key))
            .is_some_and(|view| view.saving);
        let error = self.error.clone().or_else(|| {
            self.key
                .as_ref()
                .and_then(|key| self.editors.read(cx).view(key))
                .and_then(|view| view.error.clone())
        });
        let close_disabled = self.busy || self.editors.read(cx).frozen();
        let card = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.cards.iter().find(|card| card.id == self.card_id));
        let audio_key = card.and_then(|card| {
            let snapshot = self.session.read(cx).snapshot.as_ref()?;
            card.examples
                .iter()
                .find(|example| snapshot.available_card_audio.contains(&example.id))
                .map(|example| ExampleKey::new(card, example, &snapshot.learning_generation))
        });
        let suspended = card.is_some_and(|card| card.suspended);
        let suspend_labels = [
            t("復習を休止する", "Suspend review"),
            t("復習を再開する", "Resume review"),
        ];
        let suspend_label = suspend_labels[usize::from(suspended)];
        let tokens = surfaces(cx);
        crate::ui::keyboard::form_tab_navigation(column())
            .id("card-form")
            .test_support()
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .gap_0()
            .bg(tokens.flyout)
            .child(
                row()
                    .px_6()
                    .py_5()
                    .justify_between()
                    .border_b_1()
                    .border_color(tokens.flyout_border)
                    .child(
                        column()
                            .gap_1()
                            .child(
                                row()
                                    .gap_2()
                                    .child(dialog_title(t("フレーズを編集", "Edit phrase")))
                                    .when(suspended, |header| {
                                        header.child(phrase_badge(
                                            t("休止中", "Suspended"),
                                            false,
                                            cx,
                                        ))
                                    }),
                            )
                            .child(
                                state_message(
                                    if saving {
                                        t("保存中…", "Saving…")
                                    } else {
                                        t("変更は自動保存されます。", "Changes save automatically.")
                                    },
                                    &[
                                        t("保存中…", "Saving…"),
                                        t(
                                            "変更は自動保存されます。",
                                            "Changes save automatically.",
                                        ),
                                    ],
                                )
                                .text_size(px(TEXT_CAPTION))
                                .text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .child(
                        icon_button("close-card", IconName::X, t("閉じる", "Close"))
                            .disabled(close_disabled)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .child(
                        column()
                            .id("card-form-fields")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .p_6()
                            .gap_5()
                            .children(
                                [
                                    ("term", t("フレーズ", "Phrase")),
                                    ("meaning", t("意味", "Meaning")),
                                    ("example", t("例文", "Example")),
                                    ("translation", t("例文の訳", "Example translation")),
                                    ("explanation", t("解説・メモ", "Explanation and notes")),
                                ]
                                .into_iter()
                                .map(|(name, label)| {
                                    column()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_size(px(14.))
                                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                                .child(label),
                                        )
                                        .child(
                                            Textarea::new(&self.fields[name])
                                                .accessibility_id(format!("card-{name}"))
                                                .aria_label(label)
                                                .disabled(disabled)
                                                .h(px(if name == "term" { 52. } else { 86. })),
                                        )
                                }),
                            )
                            .when_some(error, |body, error| {
                                body.child(div().text_color(cx.theme().danger).child(error))
                            }),
                    )
                    .child(crate::ui::scrollbar::Scrollbar::vertical(
                        "card-form-scrollbar",
                        &self.scroll,
                    )),
            )
            .child(
                row()
                    .px_6()
                    .py_4()
                    .gap_2()
                    .border_t_1()
                    .border_color(tokens.flyout_border)
                    .child(
                        button("card-form-audio")
                            .ghost()
                            .icon(IconName::Volume2)
                            .accessibility_id("card-form-audio")
                            .label(t("原音を聴く", "Listen"))
                            .disabled(disabled || audio_key.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let Some(key) = audio_key.clone() else { return };
                                let backend = this.session.read(cx).backend.clone();
                                let state = backend.state.clone();
                                let host = backend.host.clone();
                                run(
                                    &backend,
                                    cx,
                                    commands::playback::play_card_audio(
                                        host,
                                        &state,
                                        key.card,
                                        key.example,
                                        key.generation,
                                    ),
                                    |this, result, _| this.error = result.err(),
                                );
                            })),
                    )
                    .child(
                        button("suspend-card")
                            .ghost()
                            .accessibility_id("suspend-card")
                            .accessibility_label(suspend_label)
                            .child(state_label(suspend_label, &suspend_labels))
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, _, cx| this.suspend(cx))),
                    )
                    .child(
                        button("delete-card")
                            .ghost()
                            .text_color(cx.theme().danger)
                            .accessibility_id("delete-card")
                            .label(t("削除", "Delete"))
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, _, cx| this.delete(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        button("card-close-footer")
                            .label(t("閉じる", "Close"))
                            .disabled(close_disabled)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
    }
}
