// SPDX-License-Identifier: GPL-3.0-or-later
use super::{
    editors::{EditorKey, EditorRegistry, FlushPurpose},
    session::{Route, Session, UiEvent, run},
    style::*,
};
use crate::commands;
use gpui_kit::assets::IconName;
use gpui_kit::base::{Disableable, TestSupportExt};
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable,
    alert::Alert,
    button::ButtonVariants,
    empty::{
        Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant,
        EmptyTitle,
    },
    input::{Input, InputEditsEvent, InputEvent, InputState, Textarea, TextareaState},
    menu::{DropdownMenu, PopupMenuItem},
};
use gpui_kit::{
    AppContext, Context, Entity, Focusable, Subscription, Window, div, prelude::*, px, relative,
};
use std::collections::{BTreeMap, BTreeSet};
use surtitle_core::StudyCard;

#[derive(Clone)]
enum ReviewVisual {
    Card(Box<StudyCard>, bool),
    Complete {
        reviewed_empty: bool,
        filtered_scope: bool,
    },
    Wipe {
        current: Box<ReviewVisual>,
        outgoing: Box<ReviewVisual>,
        progress: f32,
        reverse: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum CardStatusFilter {
    #[default]
    All,
    Due,
    Suspended,
}

pub(crate) struct CardsView {
    session: Entity<Session>,
    editors: Entity<EditorRegistry>,
    search: Entity<InputState>,
    search_ja: bool,
    review: bool,
    revealed: bool,
    forms: BTreeMap<String, Entity<CardForm>>,
    form_windows: BTreeMap<String, gpui_kit::AnyWindowHandle>,
    busy: bool,
    reviewed: BTreeMap<String, String>,
    error: Option<String>,
    focus: gpui_kit::FocusHandle,
    prompt_focus: gpui_kit::FocusHandle,
    answer_focus: gpui_kit::FocusHandle,
    rating_focus: [gpui_kit::FocusHandle; 4],
    focus_after_rating: Option<gpui_kit::FocusHandle>,
    review_current: Option<String>,
    review_last: Option<ReviewVisual>,
    review_outgoing: Option<ReviewVisual>,
    review_started: Option<std::time::Instant>,
    review_wipe: f32,
    review_wipe_reverse: bool,
    language: Option<String>,
    media_filter: Option<String>,
    status_filter: CardStatusFilter,
    last_undo: Option<surtitle_core::ReviewReceipt>,
    autoplay_card_id: Option<String>,
    last_generation: u64,
    review_active: bool,
    due_timer: Option<gpui_kit::Task<()>>,
    next_due: Option<String>,
    expanded: Option<String>,
    list: gpui_kit::ListState,
    list_key: String,
    list_filter: String,
    row_motion: super::list_motion::ListMotion,
    list_ids: Vec<String>,
    _subscriptions: Vec<Subscription>,
}
impl CardsView {
    pub fn new(
        session: Entity<Session>,
        editors: Entity<EditorRegistry>,
        review: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let ja = session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(
                "表現・訳・解説を検索",
                "Search phrases, translations, notes",
            ))
        });
        let input = cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify());
        let changes = cx.subscribe(&session, |this, _, event: &UiEvent, cx| match event {
            UiEvent::Snapshot => cx.notify(),
            UiEvent::ClearReviewScope if this.review => {
                this.language = None;
                this.media_filter = None;
                this.review_wipe_reverse = false;
                cx.notify();
            }
            _ => {}
        });
        let editing = cx.observe(&editors, |_, _, cx| cx.notify());
        let last_generation = session
            .read(cx)
            .backend
            .generation
            .load(std::sync::atomic::Ordering::Acquire);
        Self {
            session,
            editors,
            search,
            search_ja: ja,
            review,
            revealed: false,
            forms: BTreeMap::new(),
            form_windows: BTreeMap::new(),
            busy: false,
            reviewed: BTreeMap::new(),
            error: None,
            focus: cx.focus_handle(),
            prompt_focus: cx.focus_handle(),
            answer_focus: cx.focus_handle(),
            rating_focus: std::array::from_fn(|_| cx.focus_handle()),
            focus_after_rating: None,
            review_current: None,
            review_last: None,
            review_outgoing: None,
            review_started: None,
            review_wipe: 1.,
            review_wipe_reverse: false,
            language: None,
            media_filter: None,
            status_filter: CardStatusFilter::All,
            last_undo: None,
            autoplay_card_id: None,
            last_generation,
            review_active: false,
            due_timer: None,
            next_due: None,
            expanded: None,
            list: gpui_kit::ListState::new(0, gpui_kit::ListAlignment::Top, px(600.)),
            list_key: String::new(),
            list_filter: String::new(),
            row_motion: Default::default(),
            list_ids: Vec::new(),
            _subscriptions: vec![input, changes, editing],
        }
    }
    pub fn set_scope(
        &mut self,
        language: Option<String>,
        media_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.language = language;
        self.media_filter = media_id;
        self.review_wipe_reverse = false;
        cx.notify();
    }
    pub fn set_active(&mut self, active: bool) {
        self.review_active = active;
        if !active {
            self.autoplay_card_id = None;
            self.review_last = None;
            self.review_outgoing = None;
            self.review_started = None;
            self.review_wipe = 1.;
            self.review_wipe_reverse = false;
        }
    }
    #[cfg(test)]
    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    #[cfg(test)]
    pub(super) fn form(&self, id: &str) -> Option<Entity<CardForm>> {
        self.forms.get(id).cloned()
    }
    pub fn focus(&self, window: &mut Window, cx: &mut gpui_kit::App) {
        if self.review {
            &self.prompt_focus
        } else {
            &self.focus
        }
        .focus(window, cx);
    }
    fn review_card(
        &self,
        card: &StudyCard,
        revealed: bool,
        disabled: bool,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t = move |j: &'static str, e: &'static str| if ja { j } else { e };
        let theme = cx.theme().clone();
        let snapshot = self.session.read(cx).snapshot.clone();
        let source = self.session.clone();
        let media_id = card.media_id.clone();
        let media = snapshot
            .as_ref()
            .and_then(|s| s.media.iter().find(|m| m.id == media_id));
        let source_available = media.is_some();
        let source_title = media.map_or_else(|| card.source_title.clone(), |m| m.title.clone());
        let audio_id = card.id.clone();
        let short = window.viewport_size().height < px(760.);
        let mut prompt = column()
            .gap_3()
            .px_6()
            .py(px(if short { 10. } else { 20. }))
            .child(
                div()
                    .id(if active {
                        "review-prompt"
                    } else {
                        "review-outgoing-prompt"
                    })
                    .test_support()
                    .track_focus(&self.prompt_focus)
                    .role(gpui_kit::accesskit::Role::Heading)
                    .aria_level(2)
                    .aria_label(card.term.clone())
                    .when(
                        !revealed && !self.prompt_focus.is_focused(window),
                        |prompt| prompt.aria_active_descendant(),
                    )
                    .text_size(px(if short { 26. } else { 34. }))
                    .line_height(relative(1.4))
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .whitespace_normal()
                    .child(card.term.clone()),
            )
            .child(
                div()
                    .text_size(px(if short { 16. } else { 18. }))
                    .line_height(relative(1.8))
                    .whitespace_normal()
                    .child(card.example.clone()),
            );
        if card.audio_path.is_some() {
            let audio_label = t("文脈を聴く", "Listen in context");
            prompt = prompt.child(
                div().child(
                    button(if active {
                        "review-audio"
                    } else {
                        "review-outgoing-audio"
                    })
                    .ghost()
                    .icon(IconName::AudioLines)
                    .accessibility_id(if active {
                        "review-audio"
                    } else {
                        "review-outgoing-audio"
                    })
                    .accessibility_label(audio_label)
                    .tooltip(t("文脈を聴く (R)", "Listen in context (R)"))
                    .child(row().gap_2().child(audio_label).child(keycap_hint("r", cx)))
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, _, cx| this.audio(audio_id.clone(), cx))),
                ),
            );
        }
        let answer_progress = super::motion::reveal(
            (format!("review-answer-{}", card.id), "reveal"),
            revealed,
            if revealed {
                super::motion::DISCLOSE_ENTER
            } else {
                // A newly concealed/requeued card must never expose its old
                // answer or run a hidden collapse before the next reveal.
                std::time::Duration::ZERO
            },
            super::motion::entering_easing(),
            window,
            cx,
        );
        let answer_content = column()
            // Preserve intrinsic content height inside the scroll viewport;
            // otherwise only this shrunken wrapper contributes to its extent.
            .flex_shrink_0()
            .gap_2()
            .px_6()
            .py_5()
            .min_h(px(88.))
            .bg(theme.secondary)
            .border_t_1()
            .border_color(theme.border)
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child(t("意味", "Meaning")),
            )
            .child(
                div()
                    .id(if active {
                        "review-meaning"
                    } else {
                        "review-outgoing-meaning"
                    })
                    .test_support()
                    .track_focus(&self.answer_focus)
                    .role(gpui_kit::accesskit::Role::Label)
                    .aria_value(card.meaning.clone())
                    .text_size(px(18.))
                    .line_height(relative(1.8))
                    .child(card.meaning.clone())
                    .test_support(),
            )
            .when_some(card.translation.clone(), |body, text| {
                body.child(
                    column()
                        .gap_1()
                        .mt_2()
                        .child(muted(t("例文の訳", "Example translation")))
                        .child(
                            div()
                                .id(if active {
                                    "review-translation"
                                } else {
                                    "review-outgoing-translation"
                                })
                                .role(gpui_kit::accesskit::Role::Label)
                                .aria_value(text.clone())
                                .text_size(px(15.))
                                .line_height(relative(1.8))
                                .child(text)
                                .test_support(),
                        ),
                )
            })
            .when_some(card.explanation.clone(), |body, text| {
                body.child(
                    column()
                        .gap_1()
                        .mt_4()
                        .pt_4()
                        .border_t_1()
                        .border_color(theme.border)
                        .child(muted(t("解説・メモ", "Explanation and notes")))
                        .child(
                            div()
                                .id(if active {
                                    "review-explanation"
                                } else {
                                    "review-outgoing-explanation"
                                })
                                .role(gpui_kit::accesskit::Role::Label)
                                .aria_value(text.clone())
                                .text_size(px(15.))
                                .line_height(relative(1.8))
                                .child(text)
                                .test_support(),
                        ),
                )
            });
        let answer = column()
            .relative()
            .gap_0()
            .child(super::motion_controls::reveal_vertical(
                super::motion::interactive(answer_content, revealed),
                answer_progress,
            ));
        let study_target = super::session::StudyTarget {
            media_id: media_id.clone(),
            cue_id: (!card.segment_id.is_empty()).then(|| card.segment_id.clone()),
            position_ms: card
                .audio_clip_range
                .as_ref()
                .map(|r| r.start_ms)
                .or(Some(card.start_ms)),
        };
        let footer = row()
            .px_6()
            .py_4()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .child(
                button(if active {
                    "review-source"
                } else {
                    "review-outgoing-source"
                })
                .ghost()
                .icon(IconName::BookOpen)
                .accessibility_id(if active {
                    "review-source"
                } else {
                    "review-outgoing-source"
                })
                .label(source_title)
                .disabled(disabled || !source_available)
                .on_click(move |_, _, cx| {
                    let target = study_target.clone();
                    source.update(cx, |s, cx| s.open_study_at(target, cx))
                }),
            )
            .child(div().flex_1())
            .child({
                let edit_id = card.id.clone();
                let edit_control_id = if active {
                    "review-edit"
                } else {
                    "review-outgoing-edit"
                };
                let edit_label = t("編集", "Edit");
                button(edit_control_id)
                    .ghost()
                    .icon(IconName::Pencil)
                    .accessibility_id(edit_control_id)
                    .accessibility_label(edit_label)
                    .tooltip(t("編集 (E)", "Edit (E)"))
                    .child(row().gap_2().child(edit_label).child(keycap_hint("e", cx)))
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open(edit_id.clone(), window, cx);
                    }))
            })
            .child(muted(if ja {
                format!("{} 回の復習", card.review_count)
            } else {
                format!("{} reviews", card.review_count)
            }));
        let body = column()
            .id(gpui_kit::SharedString::from(format!(
                "review-card-{}",
                card.id
            )))
            .flex_1()
            .min_h(px(360.))
            .gap_0()
            .rounded(px(12.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .overflow_hidden()
            .child(
                row()
                    .justify_between()
                    .px_6()
                    .pt_4()
                    .child(phrase_badge(language_name(&card.language, ja), false, cx))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.muted_foreground)
                            .child(t(
                                "この表現の意味を思い出す",
                                "Recall the meaning of this phrase",
                            )),
                    ),
            )
            .child(prompt)
            .child(
                answer
                    .flex_1()
                    .id(if active {
                        "review-answer-scroll"
                    } else {
                        "review-outgoing-answer-scroll"
                    })
                    .min_h(px(64.))
                    .overflow_y_scroll()
                    .test_support(),
            )
            .child(footer);
        body.into_any_element()
    }
    fn review_complete(
        &self,
        reviewed_empty: bool,
        filtered_scope: bool,
        disabled: bool,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let theme = cx.theme();
        let library = self.session.clone();
        let phrases = self.session.clone();
        let heading = if reviewed_empty {
            t(
                "いま復習する表現はありません",
                "No phrases are due right now",
            )
        } else {
            t("今回の復習が終わりました", "Review complete")
        };
        let title = div()
            .id(if active {
                "review-complete"
            } else {
                "review-outgoing-complete"
            })
            .role(gpui_kit::accesskit::Role::Heading)
            .aria_level(2)
            .aria_label(heading)
            .text_size(px(24.))
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .child(heading);
        let title = if active {
            title
                .test_support()
                .track_focus(&self.prompt_focus)
                .when(!self.prompt_focus.is_focused(window), |heading| {
                    heading.aria_active_descendant()
                })
                .into_any_element()
        } else {
            title.into_any_element()
        };
        Empty::new()
            .min_h(px(360.))
            .py_9()
            .header(
                EmptyHeader::new()
                    .media(
                        EmptyMedia::new()
                            .with_variant(EmptyMediaVariant::Icon)
                            .child(Icon::new(IconName::Check).text_color(theme.primary)),
                    )
                    .title(EmptyTitle::new().child(title))
                    .description(EmptyDescription::new().child(t(
                        "作品の続きを観るか、フレーズ帳で保存した表現を確認できます。",
                        "Continue watching or browse the phrases you have saved.",
                    ))),
            )
            .content(
                EmptyContent::new().child(
                    row()
                        .flex_wrap()
                        .justify_center()
                        .gap_2()
                        .when(filtered_scope, |actions| {
                            actions.child(
                                button(if active {
                                    "review-clear-scope"
                                } else {
                                    "review-outgoing-clear-scope"
                                })
                                .label(t("すべての表現を復習", "Review all phrases"))
                                .disabled(disabled)
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.set_scope(None, None, cx);
                                    },
                                )),
                            )
                        })
                        .child(
                            button(if active {
                                "review-library"
                            } else {
                                "review-outgoing-library"
                            })
                            .primary()
                            .label(t("作品に戻る", "Back to watching"))
                            .disabled(disabled)
                            .on_click(move |_, _, cx| {
                                library.update(cx, |s, cx| s.navigate(Route::Library, cx))
                            }),
                        )
                        .child(
                            button(if active {
                                "review-phrases"
                            } else {
                                "review-outgoing-phrases"
                            })
                            .label(t("フレーズ帳を開く", "Open phrases"))
                            .disabled(disabled)
                            .on_click(move |_, _, cx| {
                                phrases.update(cx, |s, cx| s.navigate(Route::Cards, cx))
                            }),
                        ),
                ),
            )
            .into_any_element()
    }
    fn review_visual(
        &self,
        visual: &ReviewVisual,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        match visual {
            ReviewVisual::Card(card, revealed) => {
                self.review_card(card, *revealed, true, false, window, cx)
            }
            ReviewVisual::Complete {
                reviewed_empty,
                filtered_scope,
            } => self.review_complete(*reviewed_empty, *filtered_scope, true, false, window, cx),
            ReviewVisual::Wipe {
                current,
                outgoing,
                progress,
                reverse,
            } => {
                let current = self.review_visual(current, window, cx);
                let outgoing = self.review_visual(outgoing, window, cx);
                super::motion_controls::wipe_direction(current, Some(outgoing), *progress, *reverse)
                    .into_any_element()
            }
        }
    }
    fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revealed = true;
        self.answer_focus.focus(window, cx);
        cx.notify();
    }
    fn arm_due_timer(&mut self, cx: &mut Context<Self>) {
        if !self.review {
            return;
        }
        let now = self.session.read(cx).utc_now();
        let next = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .into_iter()
            .flat_map(|snapshot| &snapshot.cards)
            .filter(|card| !card.suspended)
            .filter_map(|card| {
                chrono::DateTime::parse_from_rfc3339(&card.due_at)
                    .ok()
                    .filter(|due| *due > now)
                    .map(|due| (due, card.due_at.clone()))
            })
            .min_by_key(|(due, _)| *due);
        if next.as_ref().map(|(_, raw)| raw) == self.next_due.as_ref() {
            return;
        }
        self.due_timer.take();
        self.next_due = next.as_ref().map(|(_, raw)| raw.clone());
        if let Some((due, _)) = next {
            let delay = due
                .signed_duration_since(now)
                .to_std()
                .unwrap_or_default()
                .min(std::time::Duration::from_secs(60));
            self.due_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |this, cx| {
                    this.due_timer = None;
                    this.next_due = None;
                    cx.notify();
                });
            }));
        }
    }
    pub fn open(&mut self, card: String, window: &mut Window, cx: &mut Context<Self>) {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        if self.editors.read(cx).frozen() {
            return;
        }
        if !self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.cards.iter().any(|item| item.id == card))
        {
            self.error = Some(
                t(
                    "このフレーズは見つかりません。未完了の入力から内容をコピーできます。",
                    "Phrase not found; copy its unfinished input from recovery.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        if let Some(handle) = self.form_windows.get(&card)
            && handle
                .update(cx, |_, window, cx| {
                    crate::desktop::dialog::activate(window, cx)
                })
                .is_ok()
        {
            return;
        }
        let entity = self.form_for(card.clone(), window, cx);
        let size = gpui_kit::size(px(660.), px(720.));
        match crate::desktop::dialog::open_window(
            gpui_kit::WindowOptions {
                titlebar: Some(gpui_kit::TitlebarOptions {
                    title: Some(t("フレーズを編集", "Edit phrase").into()),
                    ..Default::default()
                }),
                ..crate::desktop::dialog::options(size, None, cx)
            },
            cx,
            move |window, cx| {
                let handle = window.window_handle();
                entity.update(cx, |form, _| form.window = Some(handle));
                let on_close = entity.downgrade();
                crate::desktop::dialog::on_closed(window, cx, move |cx| {
                    let _ = on_close.update(cx, |form, _| {
                        if form.window == Some(handle) {
                            form.window = None;
                        }
                    });
                });
                let closing = entity.downgrade();
                crate::desktop::dialog::set_close_guard(window, cx, move |_, cx| {
                    closing
                        .update(cx, |form, cx| {
                            if form.busy || form.editors.read(cx).frozen() {
                                return false;
                            }
                            if let Some(key) = &form.key {
                                form.editors.update(cx, |editors, cx| {
                                    editors.blur(key, cx);
                                });
                            }
                            true
                        })
                        .unwrap_or(true)
                });
                entity
            },
        ) {
            Ok((handle, _)) => {
                self.form_windows.insert(card, handle);
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
    }
    fn audio(&mut self, id: String, cx: &mut Context<Self>) {
        if self.editors.read(cx).frozen() {
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let host = backend.host.clone();
        run(
            &backend,
            cx,
            async move { commands::playback::play_card_audio(host, &state, id).await },
            |this, result, _| this.error = result.err(),
        );
    }
    fn form_for(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<CardForm> {
        if let Some(form) = self.forms.get(&id) {
            return form.clone();
        }
        let form = cx.new(|cx| {
            CardForm::new(
                id.clone(),
                self.session.clone(),
                self.editors.clone(),
                window,
                cx,
            )
        });
        self._subscriptions
            .push(cx.observe(&form, |this, form, cx| {
                if let Some(error) = form.read(cx).error.clone() {
                    this.error = Some(error);
                }
                cx.notify();
            }));
        self.forms.insert(id, form.clone());
        form
    }
    fn card_action(
        &mut self,
        id: String,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editors.read(cx).frozen() {
            return;
        }
        let form = self.form_for(id, window, cx);
        form.update(cx, |form, cx| {
            if delete {
                form.delete(cx)
            } else {
                form.suspend(cx)
            }
        });
    }
    fn rate(&mut self, id: String, rating: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.editors.read(cx).frozen() {
            return;
        }
        self.busy = true;
        // Mouse activation can leave focus on navigation. Only the review's
        // own question, answer, or rating control may hand focus to the next card.
        let return_focus = [&self.focus, &self.prompt_focus, &self.answer_focus]
            .into_iter()
            .chain(self.rating_focus.iter())
            .find(|focus| focus.is_focused(window))
            .cloned();
        let rating = rating.to_owned();
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let reviewed_id = id.clone();
        let previous_due = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.cards.iter().find(|card| card.id == id))
            .map(|card| card.due_at.clone())
            .unwrap_or_default();
        run(
            &backend,
            cx,
            async move { commands::cards::rate_card_with_receipt(&state, id, rating) },
            move |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(receipt) => {
                        this.reviewed.insert(reviewed_id, previous_due);
                        this.last_undo = Some(receipt);
                        this.revealed = false;
                        this.review_wipe_reverse = false;
                        this.focus_after_rating = return_focus;
                        this.session.update(cx, |session, cx| session.refresh(cx));
                    }
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
    fn undo_last_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.editors.read(cx).frozen() {
            return;
        }
        let Some(receipt) = self.last_undo.clone() else {
            return;
        };
        let return_focus = [&self.focus, &self.prompt_focus, &self.answer_focus]
            .into_iter()
            .chain(self.rating_focus.iter())
            .find(|focus| focus.is_focused(window))
            .cloned();
        self.busy = true;
        self.error = None;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let card_id = receipt.card.id.clone();
        run(
            &backend,
            cx,
            async move { commands::cards::undo_review(&state, receipt) },
            move |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(_) => {
                        this.last_undo = None;
                        this.reviewed.remove(&card_id);
                        this.revealed = false;
                        this.review_wipe_reverse = true;
                        this.autoplay_card_id = Some(card_id);
                        this.focus_after_rating = return_focus;
                        this.session.update(cx, |session, cx| session.refresh(cx));
                    }
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
    fn language_dropdown(
        &self,
        id: &'static str,
        languages: &BTreeSet<String>,
        ja: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let selected_language = self.language.clone();
        let language_view = cx.entity().downgrade();
        let language_label = self.language.as_ref().map_or_else(
            || t("すべての言語", "All languages").to_owned(),
            |code| language_name(code, ja),
        );
        let language_labels = std::iter::once(t("すべての言語", "All languages").to_owned())
            .chain(languages.iter().map(|code| language_name(code, ja)))
            .collect::<Vec<_>>();
        let owned_languages = languages.iter().cloned().collect::<Vec<_>>();
        button(id)
            .accessibility_label(language_label.clone())
            .child(state_label(
                language_label,
                &language_labels
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            ))
            .icon(IconName::ChevronDown)
            .accessibility_id(id)
            .dropdown_menu(move |mut menu, _, _| {
                let view = language_view.clone();
                menu = menu.item(
                    PopupMenuItem::new(t("すべての言語", "All languages"))
                        .checked(selected_language.is_none())
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.language = None;
                                this.review_wipe_reverse = false;
                                cx.notify();
                            });
                        }),
                );
                for language in &owned_languages {
                    let view = language_view.clone();
                    let code = language.clone();
                    menu = menu.item(
                        PopupMenuItem::new(language_name(language, ja))
                            .checked(selected_language.as_ref() == Some(language))
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.language = Some(code.clone());
                                    this.review_wipe_reverse = false;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    }
    fn status_filter_bar(
        &self,
        id: &'static str,
        ja: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let statuses = [
            (CardStatusFilter::All, "card-status-all", t("すべて", "All")),
            (
                CardStatusFilter::Due,
                "card-status-due",
                t("復習対象", "Due"),
            ),
            (
                CardStatusFilter::Suspended,
                "card-status-suspended",
                t("休止中", "Suspended"),
            ),
        ];
        let selected_index = statuses
            .iter()
            .position(|(status, _, _)| *status == self.status_filter);
        let status_view = cx.entity().downgrade();
        SegmentedControl::new(id)
            .options(
                statuses
                    .iter()
                    .map(|(_, opt_id, label)| SegmentedOption::new(*opt_id, *label)),
            )
            .selected_index(selected_index)
            .accessibility_label(t("状態で絞り込む", "Filter by status"))
            .on_select(move |ix, _, cx| {
                if let Some((status, _, _)) = statuses.get(ix) {
                    let _ = status_view.update(cx, |this, cx| {
                        this.status_filter = *status;
                        cx.notify();
                    });
                }
            })
    }
    fn media_dropdown(
        &self,
        id: &'static str,
        media_options: &[(String, String)],
        ja: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let selected_media = self.media_filter.clone();
        let media_view = cx.entity().downgrade();
        let media_label = selected_media
            .as_ref()
            .and_then(|target| {
                media_options
                    .iter()
                    .find(|(media_id, _)| media_id == target)
                    .map(|(_, title)| title.clone())
            })
            .unwrap_or_else(|| t("すべての作品", "All media").to_owned());
        let media_labels = std::iter::once(t("すべての作品", "All media").to_owned())
            .chain(media_options.iter().map(|(_, title)| title.clone()))
            .collect::<Vec<_>>();
        let owned_media = media_options.to_vec();
        button(id)
            .accessibility_label(media_label.clone())
            .child(state_label(
                media_label,
                &media_labels.iter().map(String::as_str).collect::<Vec<_>>(),
            ))
            .icon(IconName::ChevronDown)
            .accessibility_id(id)
            .dropdown_menu(move |mut menu, _, _| {
                let view = media_view.clone();
                menu = menu.item(
                    PopupMenuItem::new(t("すべての作品", "All media"))
                        .checked(selected_media.is_none())
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.media_filter = None;
                                this.review_wipe_reverse = false;
                                cx.notify();
                            });
                        }),
                );
                for (media_id, title) in &owned_media {
                    let view = media_view.clone();
                    let target = media_id.clone();
                    menu = menu.item(
                        PopupMenuItem::new(title.clone())
                            .checked(selected_media.as_ref() == Some(media_id))
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.media_filter = Some(target.clone());
                                    this.review_wipe_reverse = false;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            })
    }
}
impl Render for CardsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        if self.search_ja != ja {
            self.search_ja = ja;
            self.search.update(cx, |input, cx| {
                input.set_placeholder(
                    t(
                        "表現・訳・解説を検索",
                        "Search phrases, translations, notes",
                    ),
                    window,
                    cx,
                )
            });
        }
        self.arm_due_timer(cx);
        let generation = self
            .session
            .read(cx)
            .backend
            .generation
            .load(std::sync::atomic::Ordering::Acquire);
        if self.last_generation != generation {
            self.last_generation = generation;
            self.last_undo = None;
            self.reviewed.clear();
            self.autoplay_card_id = None;
            self.review_current = None;
            self.review_last = None;
            self.review_outgoing = None;
            self.review_started = None;
            self.review_wipe = 1.;
            self.review_wipe_reverse = false;
        }
        let snapshot = self.session.read(cx).snapshot.clone();
        let query = self.search.read(cx).value().trim().to_lowercase();
        let now = self.session.read(cx).utc_now();
        let due = move |card: &StudyCard| {
            !card.suspended
                && chrono::DateTime::parse_from_rfc3339(&card.due_at).is_ok_and(|date| date <= now)
        };
        let languages: BTreeSet<String> = snapshot
            .as_ref()
            .into_iter()
            .flat_map(|s| &s.cards)
            .map(|c| c.language.clone())
            .collect();
        let media_options: Vec<(String, String)> = {
            let mut map = BTreeMap::new();
            if let Some(s) = snapshot.as_ref() {
                for card in &s.cards {
                    let title = s
                        .media
                        .iter()
                        .find(|m| m.id == card.media_id)
                        .map(|m| m.title.clone())
                        .unwrap_or_else(|| card.source_title.clone());
                    map.entry(card.media_id.clone()).or_insert(title);
                }
            }
            let mut options: Vec<(String, String)> = map.into_iter().collect();
            options.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
            options
        };
        let cards: Vec<StudyCard> = snapshot
            .as_ref()
            .into_iter()
            .flat_map(|s| &s.cards)
            .filter(|card| {
                let matches_scope = self
                    .language
                    .as_ref()
                    .is_none_or(|language| language == &card.language)
                    && self
                        .media_filter
                        .as_ref()
                        .is_none_or(|media_id| media_id == &card.media_id);
                if self.review {
                    return matches_scope
                        && due(card)
                        && self.reviewed.get(&card.id) != Some(&card.due_at);
                }
                let matches_status = match self.status_filter {
                    CardStatusFilter::All => true,
                    CardStatusFilter::Due => due(card),
                    CardStatusFilter::Suspended => card.suspended,
                };
                matches_scope
                    && matches_status
                    && (query.is_empty()
                        || [
                            &card.term,
                            &card.meaning,
                            &card.example,
                            card.translation.as_deref().unwrap_or(""),
                            card.explanation.as_deref().unwrap_or(""),
                            &card.source_title,
                        ]
                        .iter()
                        .any(|text| text.to_lowercase().contains(&query)))
            })
            .cloned()
            .collect();
        let disabled = self.busy || self.editors.read(cx).frozen();
        let theme = cx.theme().clone();
        let gutter = 24.;
        if self.review {
            if let Some(previous_focus) = self.focus_after_rating.take()
                && previous_focus.is_focused(window)
            {
                self.prompt_focus.focus(window, cx);
            }
            let current = cards.first().cloned();
            let autoplay_enabled = snapshot
                .as_ref()
                .is_some_and(|s| s.settings.review_autoplay_audio);
            if !self.review_active || !autoplay_enabled {
                self.autoplay_card_id = None;
            } else if !disabled && window.is_visible() {
                if let Some(card) = &current {
                    if self.autoplay_card_id.as_deref() != Some(card.id.as_str()) {
                        self.autoplay_card_id = Some(card.id.clone());
                        if card.audio_path.is_some() {
                            let id = card.id.clone();
                            let entity = cx.entity().downgrade();
                            let handle = window.window_handle();
                            gpui_kit::App::defer(cx, move |cx| {
                                let visible = handle
                                    .update(cx, |_, window, _| window.is_visible())
                                    .unwrap_or(false);
                                if visible {
                                    let _ = entity.update(cx, |this, cx| {
                                        if this.review_active && !this.busy {
                                            this.audio(id, cx);
                                        }
                                    });
                                }
                            });
                        }
                    }
                } else {
                    self.autoplay_card_id = None;
                }
            }
            let next_id = current.as_ref().map(|card| card.id.clone());
            let had_visual = self.review_last.is_some();
            if self.review_current != next_id && had_visual {
                self.review_outgoing = self.review_last.take();
                self.review_started = Some(cx.background_executor().now());
            }
            self.review_current = next_id;
            self.review_wipe = self.review_started.map_or(1., |started| {
                let progress = (cx
                    .background_executor()
                    .now()
                    .saturating_duration_since(started)
                    .as_secs_f32()
                    / super::motion::REVIEW.as_secs_f32())
                .clamp(0., 1.);
                super::motion::entering_easing().sample(progress)
            });
            if cx.reduce_motion() || !window.is_visible() || self.review_wipe >= 1. {
                self.review_wipe = 1.;
                self.review_outgoing = None;
                self.review_started = None;
            } else {
                window.request_animation_frame();
            }

            let reviewed_empty = self.reviewed.is_empty();
            let filtered_scope = self.language.is_some() || self.media_filter.is_some();
            let current_visual = match current.as_ref() {
                Some(card) => ReviewVisual::Card(Box::new(card.clone()), self.revealed),
                None => ReviewVisual::Complete {
                    reviewed_empty,
                    filtered_scope,
                },
            };
            self.review_last = Some(match self.review_outgoing.clone() {
                Some(outgoing) => ReviewVisual::Wipe {
                    current: Box::new(current_visual),
                    outgoing: Box::new(outgoing),
                    progress: self.review_wipe,
                    reverse: self.review_wipe_reverse,
                },
                None => current_visual,
            });
            let total = self.reviewed.len() + cards.len();
            let back = self.session.clone();
            let (return_route, back_label) = match self
                .session
                .read(cx)
                .review_return_route
                .clone()
                .unwrap_or(Route::Library)
            {
                Route::Cards => (Route::Cards, t("フレーズ帳に戻る", "Back to phrases")),
                Route::Study(media_id) => {
                    (Route::Study(media_id), t("学習に戻る", "Back to study"))
                }
                Route::Settings => (Route::Settings, t("設定に戻る", "Back to settings")),
                other => (other, t("ライブラリに戻る", "Back to library")),
            };
            let scope_badge = if filtered_scope {
                let mut parts = Vec::new();
                if let Some(code) = self.language.as_deref() {
                    parts.push(language_name(code, ja));
                }
                if let Some(media_id) = self.media_filter.as_deref() {
                    let media_title = media_options
                        .iter()
                        .find(|(id, _)| id == media_id)
                        .map(|(_, title)| title.clone())
                        .or_else(|| {
                            snapshot
                                .as_ref()
                                .and_then(|s| s.media.iter().find(|m| m.id == media_id))
                                .map(|m| m.title.clone())
                        })
                        .unwrap_or_else(|| media_id.to_owned());
                    parts.push(media_title);
                }
                Some(parts.join(" · "))
            } else {
                None
            };
            let current_has_audio = current
                .as_ref()
                .is_some_and(|card| card.audio_path.is_some());
            let mut inner = column()
                .max_w(px(840.))
                .mx_auto()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .gap_4()
                .child(
                    row()
                        .justify_between()
                        .gap_4()
                        .child(
                            div().flex_1().child(
                                button("review-back")
                                    .ghost()
                                    .icon(IconName::ArrowLeft)
                                    .label(back_label)
                                    .on_click(move |_, _, cx| {
                                        let route = return_route.clone();
                                        back.update(cx, |s, cx| s.navigate(route, cx))
                                    }),
                            ),
                        )
                        .child(
                            column()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .text_size(px(28.))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child(t("復習", "Review")),
                                )
                                .child(muted(t(
                                    "音声と文脈を手がかりに思い出す",
                                    "Recall with audio and context",
                                ))),
                        )
                        .child(
                            row()
                                .flex_1()
                                .justify_end()
                                .gap_3()
                                .when(self.last_undo.is_some(), |right| {
                                    let undo_label = t("直前の評価を戻す", "Undo");
                                    right.child(
                                        compact_button("review-undo")
                                            .ghost()
                                            .icon(IconName::RotateCcw)
                                            .accessibility_id("review-undo")
                                            .accessibility_label(undo_label)
                                            .tooltip(t(
                                                "直前の評価を戻す (Z)",
                                                "Undo last rating (Z)",
                                            ))
                                            .child(
                                                row()
                                                    .gap_2()
                                                    .child(undo_label)
                                                    .child(keycap_hint("z", cx)),
                                            )
                                            .disabled(disabled)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.undo_last_review(window, cx)
                                            })),
                                    )
                                })
                                .child({
                                    let progress_label = if ja {
                                        format!("{} / {total} 件", self.reviewed.len())
                                    } else {
                                        format!("{} of {total} reviewed", self.reviewed.len())
                                    };
                                    let progress_reserve = if ja {
                                        format!("{total} / {total} 件")
                                    } else {
                                        format!("{total} of {total} reviewed")
                                    };
                                    div()
                                        .text_size(px(13.))
                                        .font_features(tabular_numbers())
                                        .text_color(theme.muted_foreground)
                                        .child(state_label(
                                            progress_label.clone(),
                                            &[progress_label.as_str(), progress_reserve.as_str()],
                                        ))
                                }),
                        ),
                )
                .when(
                    languages.len() > 1 || media_options.len() > 1 || filtered_scope,
                    |page| {
                        page.child(
                            row()
                                .justify_between()
                                .gap_2()
                                .flex_wrap()
                                .child(row().gap_2().when_some(
                                    scope_badge.clone(),
                                    |scope, label| {
                                        scope.child(phrase_badge(label, true, cx)).child(
                                            compact_button("review-scope-reset")
                                                .ghost()
                                                .accessibility_id("review-scope-reset")
                                                .label(t("すべて表示", "Show all"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.set_scope(None, None, cx);
                                                })),
                                        )
                                    },
                                ))
                                .child(
                                    row()
                                        .gap_2()
                                        .flex_wrap()
                                        .when(
                                            languages.len() > 1 || self.language.is_some(),
                                            |filters| {
                                                filters.child(self.language_dropdown(
                                                    "review-language",
                                                    &languages,
                                                    ja,
                                                    cx,
                                                ))
                                            },
                                        )
                                        .when(
                                            media_options.len() > 1 || self.media_filter.is_some(),
                                            |filters| {
                                                filters.child(self.media_dropdown(
                                                    "review-media",
                                                    &media_options,
                                                    ja,
                                                    cx,
                                                ))
                                            },
                                        ),
                                ),
                        )
                    },
                )
                .child(
                    div()
                        .id("review-progress")
                        .test_support()
                        .role(gpui_kit::accesskit::Role::ProgressIndicator)
                        .aria_label(t("復習の進み具合", "Review progress"))
                        .aria_numeric_value(self.reviewed.len() as f64)
                        .aria_min_numeric_value(0.)
                        .aria_max_numeric_value(total as f64)
                        .h(px(4.))
                        .w_full()
                        .rounded(px(3.))
                        .bg(theme.secondary)
                        .child(
                            div()
                                .h_full()
                                .w(relative(super::motion_controls::progress(
                                    "review-progress",
                                    if total == 0 {
                                        0.
                                    } else {
                                        self.reviewed.len() as f32 / total as f32
                                    },
                                    window,
                                    cx,
                                )))
                                .bg(theme.primary),
                        ),
                );
            if let Some(card) = current {
                let short = window.viewport_size().height < px(760.);
                let retention = snapshot.as_ref().map_or(0.9, |s| s.settings.retention);
                let intervals = surtitle_core::preview_review_intervals(&card, retention, now).ok();
                let format_days = |days: u32| -> String {
                    if ja {
                        format!("{days}日")
                    } else {
                        format!("{days}d")
                    }
                };
                let interval_texts = [
                    intervals.map_or_else(
                        || if ja { "1分".into() } else { "1m".into() },
                        |i| {
                            if ja {
                                format!("{}分", i.again_minutes)
                            } else {
                                format!("{}m", i.again_minutes)
                            }
                        },
                    ),
                    intervals
                        .map(|i| format_days(i.hard_days))
                        .unwrap_or_default(),
                    intervals
                        .map(|i| format_days(i.good_days))
                        .unwrap_or_default(),
                    intervals
                        .map(|i| format_days(i.easy_days))
                        .unwrap_or_default(),
                ];
                let body = self.review_card(&card, self.revealed, disabled, true, window, cx);
                let outgoing = self
                    .review_outgoing
                    .as_ref()
                    .map(|visual| self.review_visual(visual, window, cx));
                inner = inner.child(super::motion_controls::wipe_direction(
                    body,
                    outgoing,
                    self.review_wipe,
                    self.review_wipe_reverse,
                ));
                let ratings_progress = super::motion::reveal(
                    (format!("review-ratings-{}", card.id), "reveal"),
                    self.revealed,
                    if self.revealed {
                        super::motion::DISCLOSE_ENTER
                    } else {
                        std::time::Duration::ZERO
                    },
                    super::motion::entering_easing(),
                    window,
                    cx,
                );
                let id = card.id.clone();
                inner = inner.child(
                    column()
                        .min_h(px(140.))
                        .gap_3()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(15.))
                                .w_full()
                                .text_center()
                                .child(state_message(
                                    if self.revealed {
                                        t(
                                            "どれくらい思い出せましたか？",
                                            "How well did you remember?",
                                        )
                                    } else {
                                        t(
                                            "まずは自分の言葉で意味を思い浮かべて。",
                                            "Take a moment to recall the meaning in your own words.",
                                        )
                                    },
                                    &[
                                        t(
                                            "どれくらい思い出せましたか？",
                                            "How well did you remember?",
                                        ),
                                        t(
                                            "まずは自分の言葉で意味を思い浮かべて。",
                                            "Take a moment to recall the meaning in your own words.",
                                        ),
                                    ],
                                )),
                        )
                        .when(self.revealed, |body| {
                            body.child(super::motion_controls::reveal_vertical(
                                div()
                                    .w_full()
                                    .relative()
                                    .top(px(6. * (1. - ratings_progress)))
                                    .child(row().w_full().items_stretch().gap(px(10.)).children(
                                        [
                                            (
                                                "again",
                                                t("もう一度", "Again"),
                                                t("思い出せなかった", "Could not recall"),
                                                theme.danger,
                                            ),
                                            (
                                                "hard",
                                                t("難しい", "Hard"),
                                                t("少し迷った", "Took some effort"),
                                                theme.warning,
                                            ),
                                            (
                                                "good",
                                                t("覚えていた", "Good"),
                                                t("思い出せた", "Recalled it"),
                                                theme.primary,
                                            ),
                                            (
                                                "easy",
                                                t("簡単", "Easy"),
                                                t("すぐにわかった", "Knew it instantly"),
                                                theme.primary.opacity(0.75),
                                            ),
                                        ]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(index, (rating, label, detail, cue))| {
                                            let id = id.clone();
                                            let interval = &interval_texts[index];
                                            let caption = if interval.is_empty() {
                                                (index + 1).to_string()
                                            } else {
                                                format!("{} · {interval}", index + 1)
                                            };
                                            let a11y_label = if interval.is_empty() {
                                                format!("{} {label} — {detail}", index + 1)
                                            } else {
                                                format!(
                                                    "{} {label} ({interval}) — {detail}",
                                                    index + 1
                                                )
                                            };
                                            button(rating)
                                                .track_focus(&self.rating_focus[index])
                                                .accessibility_id(format!("review-rate-{rating}"))
                                                .accessibility_label(a11y_label)
                                                .flex_1()
                                                .h(px(if short { 80. } else { 94. }))
                                                .border_color(cue.opacity(0.45))
                                                .disabled(disabled)
                                                .child(
                                                    column()
                                                        .gap_1()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(px(12.))
                                                                .font_features(tabular_numbers())
                                                                .text_color(cue)
                                                                .child(caption),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(15.))
                                                                .font_weight(
                                                                    gpui_kit::FontWeight::MEDIUM,
                                                                )
                                                                .child(label),
                                                        )
                                                        .child(muted(detail)),
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.rate(id.clone(), rating, window, cx)
                                                }))
                                        }),
                                    )),
                                ratings_progress,
                            ))
                        })
                        .when(!self.revealed, |body| {
                            body.child(
                                row()
                                    .w_full()
                                    .h(px(if short { 80. } else { 94. }))
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        button("review-reveal")
                                            .primary()
                                            .icon(IconName::Eye)
                                            .accessibility_id("review-reveal")
                                            .accessibility_label(t(
                                                "意味を確認する",
                                                "Reveal meaning",
                                            ))
                                            .child(
                                                row()
                                                    .gap_2()
                                                    .child(t("意味を確認する", "Reveal meaning"))
                                                    .child(
                                                        kbd_chip("space")
                                                            .bg(theme
                                                                .primary_foreground
                                                                .opacity(0.16))
                                                            .border_color(
                                                                theme
                                                                    .primary_foreground
                                                                    .opacity(0.35),
                                                            )
                                                            .text_color(theme.primary_foreground),
                                                    ),
                                            )
                                            .disabled(disabled)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.reveal(window, cx)
                                            })),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.muted_foreground)
                                .child(t(
                                    "思い出しやすさに合わせて、次の復習時刻が調整されます。",
                                    "Your next review is scheduled from how well you recalled this phrase.",
                                )),
                        ),
                );
            } else {
                let complete = self.review_complete(
                    reviewed_empty,
                    filtered_scope,
                    disabled,
                    true,
                    window,
                    cx,
                );
                let outgoing = self
                    .review_outgoing
                    .as_ref()
                    .map(|visual| self.review_visual(visual, window, cx));
                inner = inner.child(super::motion_controls::wipe_direction(
                    complete,
                    outgoing,
                    self.review_wipe,
                    self.review_wipe_reverse,
                ));
            }
            let page = column()
                .track_focus(&self.focus)
                .key_context("SurtitleReview")
                .on_key_down(cx.listener(
                    move |this, event: &gpui_kit::KeyDownEvent, window, cx| {
                        if event.is_held
                            || !super::keyboard::page_shortcut(
                                event,
                                &[&this.focus, &this.prompt_focus, &this.answer_focus],
                                window,
                            )
                            || this.busy
                            || this.editors.read(cx).frozen()
                        {
                            return;
                        }
                        if event.keystroke.key == "z" {
                            if this.last_undo.is_some() {
                                this.undo_last_review(window, cx);
                                cx.stop_propagation();
                            }
                            return;
                        }
                        let Some(id) = this.review_current.clone() else {
                            return;
                        };
                        match event.keystroke.key.as_str() {
                            "space" => this.reveal(window, cx),
                            "r" => {
                                if current_has_audio {
                                    this.audio(id, cx);
                                } else {
                                    return;
                                }
                            }
                            "e" => this.open(id, window, cx),
                            "1" if this.revealed => this.rate(id, "again", window, cx),
                            "2" if this.revealed => this.rate(id, "hard", window, cx),
                            "3" if this.revealed => this.rate(id, "good", window, cx),
                            "4" if this.revealed => this.rate(id, "easy", window, cx),
                            _ => return,
                        }
                        cx.stop_propagation();
                    },
                ))
                .id("review-scroll")
                .role(gpui_kit::accesskit::Role::Group)
                .aria_label(t("復習", "Review"))
                .size_full()
                .min_h(px(0.))
                .overflow_y_scroll()
                .px(px(gutter))
                .py_4()
                .child(inner.when_some(self.error.clone(), |body, error| {
                    body.child(
                        div()
                            .id("review-error")
                            .test_support()
                            .aria_label(error.clone())
                            .child(Alert::error("review-error-alert", error).small()),
                    )
                }));
            return page.into_any_element();
        }
        let count = cards.len();
        let total = snapshot.as_ref().map_or(0, |s| s.cards.len());
        let due_count = snapshot.as_ref().map_or(0, |s| {
            s.cards
                .iter()
                .filter(|c| {
                    self.language
                        .as_ref()
                        .is_none_or(|language| language == &c.language)
                        && self
                            .media_filter
                            .as_ref()
                            .is_none_or(|media_id| media_id == &c.media_id)
                        && due(c)
                })
                .count()
        });
        let mut key = format!(
            "{:?}:{:?}:{:?}:{query}:{:?}:{:?}",
            self.language,
            self.media_filter,
            self.status_filter,
            self.expanded,
            window.viewport_size().width
        );
        for card in &cards {
            key.push_str(&format!(
                "{}:{}:{}:{}:{}:{}:{:?}:{:?}",
                card.id,
                card.term,
                card.meaning,
                card.example,
                card.due_at,
                card.suspended,
                card.translation,
                card.explanation
            ));
        }
        self.row_motion.viewport(
            window.viewport_size(),
            self.list.scroll_px_offset_for_scrollbar(),
        );
        if key != self.list_key {
            let filter = format!(
                "{:?}:{:?}:{:?}:{query}",
                self.language, self.media_filter, self.status_filter
            );
            if filter != self.list_filter {
                let anchor = self.list.logical_scroll_top();
                let ids = cards.iter().map(|card| card.id.clone()).collect::<Vec<_>>();
                self.list.splice(0..self.list.item_count(), cards.len());
                if let Some(index) =
                    super::list_motion::retained_anchor(&self.list_ids, anchor.item_ix, &ids)
                {
                    self.list.scroll_to(gpui_kit::ListOffset {
                        item_ix: index,
                        offset_in_item: anchor.offset_in_item,
                    });
                }
                self.row_motion.viewport(
                    window.viewport_size(),
                    self.list.scroll_px_offset_for_scrollbar(),
                );
                if !self.list_key.is_empty() {
                    self.row_motion.filter_changed();
                }
                self.list_filter = filter;
            } else {
                self.list.splice(0..self.list.item_count(), cards.len());
            }
            self.list_key = key;
            self.list_ids = cards.iter().map(|card| card.id.clone()).collect();
        }
        let row_motion = self.row_motion.clone();
        self.row_motion.begin_layout();
        let view = cx.entity().downgrade();
        let model = self.session.clone();
        let filter = self.language_dropdown("card-language", &languages, ja, cx);
        let status_filter = self.status_filter_bar("card-status", ja, cx);
        let export = self.session.clone();
        let review = self.session.clone();
        let review_language = self.language.clone();
        let review_media = self.media_filter.clone();
        let expanded = self.expanded.clone();
        let review_label = if due_count > 0 {
            format!("{}  {due_count}", t("復習する", "Start review"))
        } else {
            t("復習する", "Start review").into()
        };
        let review_capacity = format!("{}  {total}", t("復習する", "Start review"));
        let mut inner=column().max_w(px(1040.)).mx_auto().w_full().flex_1().min_h(px(0.)).gap_6()
            .child(row().justify_between().gap_6().flex_wrap()
                .child(column().gap_2().child(title(t("フレーズ帳","Phrases"))).child(div().text_size(px(15.)).text_color(theme.muted_foreground).child(t("作品で出会った表現を、音声と文脈から振り返る。","Return to the phrases you saved, with their original audio and context."))))
                .child(row().gap_2().child(button("cards-export").icon(IconName::ArrowDownToLine).label(t("書き出す","Export")).disabled(disabled).on_click(move|_,_,cx|export.update(cx,|s,cx|s.request_transfer(cx))))
                    .child(button("cards-review").primary().icon(IconName::BookOpen).accessibility_label(review_label.clone()).child(state_label(review_label, &[&review_capacity]).font_features(tabular_numbers())).on_click(move|_,_,cx|review.update(cx,|s,cx|s.start_review(review_language.clone(), review_media.clone(), cx))))))
            .child(row().justify_between().gap_4().flex_wrap()
                .child(row().gap_2().child(div().text_size(px(17.)).font_weight(gpui_kit::FontWeight::SEMIBOLD).child(t("保存した表現","Saved phrases"))).child(phrase_badge(count.to_string(),false,cx)))
                .child(row().gap_3().flex_wrap()
                    .when(media_options.len() > 1 || self.media_filter.is_some(), |controls| {
                        controls.child(self.media_dropdown("card-media", &media_options, ja, cx))
                    })
                    .child(status_filter)
                    .child(filter)
                    .child(
                        Input::new(&self.search)
                            .id("card-search")
                            .accessibility_id("card-search")
                            .aria_label(t("表現・訳・解説を検索","Search phrases, translations, notes"))
                            .prefix(Icon::new(IconName::Search))
                            .when(!self.search.read(cx).value().is_empty(), |input| {
                                input.suffix(
                                    icon_button(
                                        "clear-card-search",
                                        IconName::X,
                                        t("検索をクリア", "Clear search"),
                                    )
                                    .w(px(30.))
                                    .h(px(30.))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.search
                                            .update(cx, |search, cx| search.set_value("", window, cx));
                                        this.search.read(cx).focus_handle(cx).focus(window, cx);
                                        cx.notify();
                                    })),
                                )
                            })
                            .w(px(310.)),
                    ))) ;
        if cards.is_empty() {
            let library = self.session.clone();
            inner = inner.child(
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .media(
                                EmptyMedia::new()
                                    .with_variant(EmptyMediaVariant::Icon)
                                    .child(Icon::new(if total > 0 {
                                        IconName::Search
                                    } else {
                                        IconName::Layers
                                    })),
                            )
                            .title(EmptyTitle::new().text_size(px(22.)).child(if total > 0 {
                                t("一致するフレーズはありません", "No matching phrases")
                            } else {
                                t("保存したフレーズはまだありません", "No saved phrases yet")
                            }))
                            .description(EmptyDescription::new().child(if total > 0 {
                                t(
                                    "検索語や言語・作品・状態の絞り込みを変えてください。",
                                    "Try another search, language, media, or status filter.",
                                )
                            } else {
                                t(
                                    "作品を観ながら気になる表現を保存すると、ここで原音を聴き直せます。",
                                    "Save a phrase while watching, then listen to its original audio here.",
                                )
                            })),
                    )
                    .content(
                        EmptyContent::new()
                            .when(total > 0, |body| {
                                body.child(
                                    button("cards-reset")
                                        .primary()
                                        .label(t("絞り込みをリセット", "Reset filters"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.language = None;
                                            this.media_filter = None;
                                            this.status_filter = CardStatusFilter::All;
                                            this.search
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(total == 0, |body| {
                                body.child(
                                    button("cards-library")
                                        .primary()
                                        .label(t("作品を選ぶ", "Choose something to watch"))
                                        .on_click(move |_, _, cx| {
                                            library.update(cx, |s, cx| {
                                                s.navigate(Route::Library, cx)
                                            })
                                        }),
                                )
                            }),
                    ),
            );
        } else {
            inner = inner.child(
                gpui_kit::list(self.list.clone(), move |index, window, cx| {
                    let card = &cards[index];
                    let is_expanded = expanded.as_ref() == Some(&card.id);
                    let id = card.id.clone();
                    let edit_view = view.clone();
                    let edit_id = id.clone();
                    let audio_view = view.clone();
                    let audio_id = id.clone();
                    let detail_view = view.clone();
                    let detail_id = id.clone();
                    let actions_view = view.clone();
                    let actions_id = id.clone();
                    let suspended = card.suspended;
                    let more = button(("card-options", index))
                        .ghost()
                        .icon(IconName::Ellipsis)
                        .w(px(40.))
                        .p_0()
                        .accessibility_id(format!("card-options-{}", card.id))
                        .accessibility_label(format!("{} — {}", card.term, t("操作", "Actions")))
                        .disabled(disabled)
                        .dropdown_menu(move |menu, _, _| {
                            let suspend_view = actions_view.clone();
                            let suspend_id = actions_id.clone();
                            let delete_view = actions_view.clone();
                            let delete_id = actions_id.clone();
                            menu.item(
                                PopupMenuItem::new(if suspended {
                                    t("復習を再開", "Resume reviews")
                                } else {
                                    t("復習を停止", "Suspend reviews")
                                })
                                .on_click(move |_, window, cx| {
                                    let _ = suspend_view.update(cx, |this, cx| {
                                        this.card_action(suspend_id.clone(), false, window, cx)
                                    });
                                }),
                            )
                            .separator()
                            .item(
                                PopupMenuItem::element(move |_, cx| {
                                    div()
                                        .text_color(cx.theme().danger)
                                        .child(t("削除", "Delete"))
                                })
                                .on_click(move |_, window, cx| {
                                    let _ = delete_view.update(cx, |this, cx| {
                                        this.card_action(delete_id.clone(), true, window, cx)
                                    });
                                }),
                            )
                        });
                    let source = model.clone();
                    let media_id = card.media_id.clone();
                    let media = snapshot
                        .as_ref()
                        .and_then(|s| s.media.iter().find(|m| m.id == media_id));
                    let title =
                        media.map_or_else(|| card.source_title.clone(), |m| m.title.clone());
                    let available = media.is_some();
                    let is_due = due(card);
                    let study_target = super::session::StudyTarget {
                        media_id: media_id.clone(),
                        cue_id: (!card.segment_id.is_empty()).then(|| card.segment_id.clone()),
                        position_ms: card
                            .audio_clip_range
                            .as_ref()
                            .map(|r| r.start_ms)
                            .or(Some(card.start_ms)),
                    };
                    let has_details = card
                        .translation
                        .as_ref()
                        .is_some_and(|text| !text.trim().is_empty())
                        || card
                            .explanation
                            .as_ref()
                            .is_some_and(|text| !text.trim().is_empty());
                    let details_progress = super::motion::reveal(
                        (format!("card-details-{}", card.id), "reveal"),
                        is_expanded && has_details,
                        if is_expanded && has_details {
                            super::motion::DISCLOSE_ENTER
                        } else {
                            std::time::Duration::ZERO
                        },
                        super::motion::entering_easing(),
                        window,
                        cx,
                    );
                    let mut article = column()
                        .id(gpui_kit::SharedString::from(format!("phrase-{}", card.id)))
                        .w_full()
                        .min_w(px(0.))
                        .py_6()
                        .gap_2()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            row()
                                .items_start()
                                .justify_between()
                                .gap_6()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .text_size(px(28.))
                                        .line_height(relative(1.4))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .whitespace_normal()
                                        .child(card.term.clone()),
                                )
                                .child(
                                    row()
                                        .gap_2()
                                        .child(
                                            button(("edit-card", index))
                                                .ghost()
                                                .label(t("編集", "Edit"))
                                                .accessibility_id(format!("edit-card-{}", card.id))
                                                .disabled(disabled)
                                                .on_click(move |_, window, cx| {
                                                    let _ = edit_view.update(cx, |this, cx| {
                                                        this.open(edit_id.clone(), window, cx)
                                                    });
                                                }),
                                        )
                                        .child(
                                            button(("card-audio", index))
                                                .ghost()
                                                .icon(IconName::Volume2)
                                                .label(t("原音を聴く", "Listen"))
                                                .accessibility_id(format!("card-audio-{}", card.id))
                                                .disabled(disabled || card.audio_path.is_none())
                                                .on_click(move |_, _, cx| {
                                                    let _ = audio_view.update(cx, |this, cx| {
                                                        this.audio(audio_id.clone(), cx)
                                                    });
                                                }),
                                        )
                                        .child(more),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(15.))
                                .line_height(relative(1.75))
                                .whitespace_normal()
                                .child(card.meaning.clone()),
                        )
                        .child(
                            div()
                                .my_2()
                                .pl_4()
                                .border_l_2()
                                .border_color(cx.theme().border)
                                .text_size(px(16.))
                                .line_height(relative(1.8))
                                .text_color(cx.theme().muted_foreground)
                                .whitespace_normal()
                                .child(card.example.clone()),
                        )
                        .child(
                            column().gap_1().when(
                                !is_expanded
                                    && !query.is_empty()
                                    && ![&card.term, &card.meaning, &card.example]
                                        .iter()
                                        .any(|text| text.to_lowercase().contains(&query)),
                                |matches| {
                                    matches.children(
                                        [
                                            (
                                                t("翻訳に一致：", "Translation match: "),
                                                card.translation.as_ref(),
                                            ),
                                            (
                                                t("解説・メモに一致：", "Notes match: "),
                                                card.explanation.as_ref(),
                                            ),
                                        ]
                                        .into_iter()
                                        .filter_map(
                                            |(label, text)| {
                                                text.filter(|text| {
                                                    text.to_lowercase().contains(&query)
                                                })
                                                .map(|text| {
                                                    div()
                                                        .text_size(px(13.))
                                                        .line_height(relative(1.7))
                                                        .child(format!("{label}{text}"))
                                                })
                                            },
                                        ),
                                    )
                                },
                            ),
                        )
                        .when(has_details, |body| {
                            body.child(
                                div().child(
                                    button(("card-details", index))
                                        .ghost()
                                        .icon(if is_expanded {
                                            IconName::ChevronUp
                                        } else {
                                            IconName::ChevronDown
                                        })
                                        .text_color(cx.theme().primary)
                                        .label(t("訳・解説", "Translation and notes"))
                                        .accessibility_id(format!("card-details-{}", card.id))
                                        .on_click(move |_, _, cx| {
                                            let _ = detail_view.update(cx, |this, cx| {
                                                this.expanded =
                                                    if this.expanded.as_ref() == Some(&detail_id) {
                                                        None
                                                    } else {
                                                        Some(detail_id.clone())
                                                    };
                                                cx.notify();
                                            });
                                        }),
                                ),
                            )
                        });
                    if is_expanded && has_details {
                        let mut details = column()
                            .p_5()
                            .gap_4()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().popover);
                        for (label, text) in [
                            (t("翻訳", "Translation"), card.translation.as_ref()),
                            (
                                t("解説・メモ", "Explanation or notes"),
                                card.explanation.as_ref(),
                            ),
                        ] {
                            if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
                                details = details.child(
                                    column().gap_2().child(muted(label)).child(
                                        div()
                                            .text_size(px(15.))
                                            .line_height(relative(1.8))
                                            .whitespace_normal()
                                            .child(text.clone()),
                                    ),
                                );
                            }
                        }
                        article = article.child(super::motion_controls::reveal_vertical(
                            details,
                            details_progress,
                        ));
                    }
                    row_motion
                        .row(
                            card.id.clone(),
                            article.child(
                                row()
                                    .justify_between()
                                    .flex_wrap()
                                    .mt_2()
                                    .gap_4()
                                    .child(
                                        button(("card-source", index))
                                            .ghost()
                                            .icon(IconName::BookOpen)
                                            .label(title)
                                            .accessibility_id(format!("card-source-{}", card.id))
                                            .disabled(disabled || !available)
                                            .on_click(move |_, _, cx| {
                                                let target = study_target.clone();
                                                source
                                                    .update(cx, |s, cx| s.open_study_at(target, cx))
                                            }),
                                    )
                                    .child(
                                        row()
                                            .gap_2()
                                            .child(muted(language_name(&card.language, ja)))
                                            .child(phrase_badge(
                                                if card.suspended {
                                                    t("復習を停止中", "Reviews suspended")
                                                } else if is_due {
                                                    t("復習の時間", "Ready to review")
                                                } else {
                                                    t("次回の復習待ち", "Review scheduled")
                                                },
                                                is_due,
                                                cx,
                                            )),
                                    ),
                            ),
                        )
                        .into_any_element()
                })
                .w_full()
                .min_w(px(0.))
                .flex_1()
                .min_h(px(0.))
                .border_t_1()
                .border_color(theme.border),
            );
        }
        column()
            .size_full()
            .min_h(px(0.))
            .px(px(gutter))
            .py_6()
            .child(inner.when_some(self.error.clone(), |body, error| {
                body.child(Alert::error("cards-error", error).small())
            }))
            .into_any_element()
    }
}

fn keycap_hint(key: &'static str, _cx: &gpui_kit::App) -> impl IntoElement {
    kbd_chip(key)
}

fn phrase_badge(
    text: impl Into<gpui_kit::SharedString>,
    accent: bool,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    status_tag(
        text,
        if accent {
            StatusTone::Accent
        } else {
            StatusTone::Neutral
        },
        cx,
    )
    .font_features(tabular_numbers())
}

pub(super) struct CardForm {
    card_id: String,
    session: Entity<Session>,
    editors: Entity<EditorRegistry>,
    window: Option<gpui_kit::AnyWindowHandle>,
    key: Option<EditorKey>,
    fields: BTreeMap<&'static str, Entity<TextareaState>>,
    delivered: BTreeMap<&'static str, String>,
    error: Option<String>,
    busy: bool,
    generation: u64,
    deleted: bool,
    _subscriptions: Vec<Subscription>,
}
impl CardForm {
    fn new(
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
            window: None,
            key,
            fields,
            delivered: BTreeMap::new(),
            error,
            busy: false,
            generation,
            deleted: false,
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
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::desktop::dialog::request_close(window, cx);
    }
    fn suspend(&mut self, cx: &mut Context<Self>) {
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
    fn delete(&mut self, cx: &mut Context<Self>) {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let prompt = t(
            "このフレーズと復習記録を削除しますか？",
            "Delete this phrase and its review history?",
        );
        self.delete_with(
            async move {
                let confirmed = rfd::AsyncMessageDialog::new()
                    .set_title("Surtitle")
                    .set_description(prompt)
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show()
                    .await;
                confirmed == rfd::MessageDialogResult::Yes
            },
            cx,
        );
    }
    pub(super) fn delete_with(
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
                        this.session.update(cx, |session, cx| session.refresh(cx));
                        if this.error.is_none()
                            && let Some(window) = this.window
                        {
                            let _ = window.update(cx, |_, window, cx| {
                                crate::desktop::dialog::request_close(window, cx);
                            });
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
        let has_audio = card.is_some_and(|card| card.audio_path.is_some());
        let suspended = card.is_some_and(|card| card.suspended);
        let suspend_labels = [
            t("復習を休止する", "Suspend review"),
            t("復習を再開する", "Resume review"),
        ];
        let suspend_label = suspend_labels[usize::from(suspended)];
        super::keyboard::form_tab_navigation(column())
            .id("card-form")
            .size_full()
            .gap_0()
            .bg(cx.theme().popover)
            .child(
                row()
                    .px_6()
                    .py_5()
                    .justify_between()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        column()
                            .gap_1()
                            .child(
                                row()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(20.))
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .child(t("フレーズを編集", "Edit phrase")),
                                    )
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
                                .text_size(px(13.))
                                .opacity(0.75),
                            ),
                    )
                    .child(
                        icon_button("close-card", IconName::X, t("閉じる", "Close"))
                            .disabled(close_disabled)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .child(
                column()
                    .id("card-form-fields")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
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
            .child(
                row()
                    .px_6()
                    .py_4()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        button("card-form-audio")
                            .ghost()
                            .icon(IconName::Volume2)
                            .accessibility_id("card-form-audio")
                            .label(t("原音を聴く", "Listen"))
                            .disabled(disabled || !has_audio)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let backend = this.session.read(cx).backend.clone();
                                let state = backend.state.clone();
                                let host = backend.host.clone();
                                let id = this.card_id.clone();
                                run(
                                    &backend,
                                    cx,
                                    async move {
                                        commands::playback::play_card_audio(host, &state, id).await
                                    },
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
