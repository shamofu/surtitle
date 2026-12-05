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
    ActiveTheme, Icon, Selectable, Sizable,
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
use surtitle_core::{CardDestination, CardExample, StudyCard};

mod examples;
pub(super) use examples::destination_picker;
use examples::{ExampleKey, select_review_example, study_target};
mod form;
pub(super) use form::CardForm;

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
    sources: Entity<super::source_editors::SourceEditors>,
    candidates_page: Option<bool>,
    candidate_form: Option<(String, Entity<super::source_form::SourceForm>)>,
    candidate_ix: usize,
    notebook_review_focus: gpui_kit::FocusHandle,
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
    review_current: Option<ExampleKey>,
    failed_audio: BTreeSet<String>,
    retry_audio: Option<ExampleKey>,
    moving: Option<ExampleKey>,
    destination_search: Entity<InputState>,
    review_scroll: gpui_kit::ScrollHandle,

    language: Option<String>,
    media_filter: Option<String>,
    status_filter: CardStatusFilter,
    last_undo: Option<surtitle_core::ReviewReceipt>,
    autoplay_card_id: Option<ExampleKey>,
    last_generation: u64,
    review_active: bool,
    due_timer: Option<gpui_kit::Task<()>>,
    next_due: Option<String>,
    expanded: Option<String>,
    list: gpui_kit::ListState,
    list_key: String,
    list_filter: String,
    list_ids: Vec<String>,
    viewport_size: Option<gpui_kit::Size<gpui_kit::Pixels>>,
    review_card_generation: u64,
    last_review_card_id: Option<String>,
    _subscriptions: Vec<Subscription>,
}

struct ReviewCardState {
    has_audio: bool,
    disabled: bool,
    prompt_enter: f32,
}

impl CardsView {
    pub fn new(
        session: Entity<Session>,
        editors: Entity<EditorRegistry>,
        sources: Entity<super::source_editors::SourceEditors>,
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
        let destination_search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("見出し表現・語義で検索", "Search by headword or meaning"))
        });
        let destination_input =
            cx.subscribe(&destination_search, |_, _, _: &InputEvent, cx| cx.notify());
        let changes = cx.subscribe(&session, |this, _, event: &UiEvent, cx| match event {
            UiEvent::Snapshot => cx.notify(),
            UiEvent::ClearReviewScope if this.review => {
                this.language = None;
                this.media_filter = None;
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
            sources,
            candidates_page: None,
            candidate_form: None,
            candidate_ix: 0,
            notebook_review_focus: cx.focus_handle(),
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
            failed_audio: Default::default(),
            retry_audio: None,
            moving: None,
            destination_search,
            review_scroll: Default::default(),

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
            list_ids: Vec::new(),
            viewport_size: None,
            review_card_generation: 0,
            last_review_card_id: None,
            _subscriptions: vec![input, destination_input, changes, editing],
        }
    }
    pub fn enter_notebook(&mut self, cx: &mut Context<Self>) {
        self.candidates_page = None;
        cx.notify();
    }
    pub fn set_scope(
        &mut self,
        language: Option<String>,
        media_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.language = language;
        self.media_filter = media_id;
        cx.notify();
    }
    pub fn set_active(&mut self, active: bool) {
        self.review_active = active;
        if !active {
            self.autoplay_card_id = None;
            self.revealed = false;
            self.retry_audio = None;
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
        example: &CardExample,
        state: ReviewCardState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let ReviewCardState {
            has_audio,
            disabled,
            prompt_enter,
        } = state;
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t = move |j: &'static str, e: &'static str| if ja { j } else { e };
        let theme = cx.theme().clone();
        let revealed = self.revealed;
        let snapshot = self.session.read(cx).snapshot.clone();
        let source = self.session.clone();
        let media_id = example.media_id.clone();
        let media = snapshot
            .as_ref()
            .and_then(|s| s.media.iter().find(|m| m.id == media_id));
        let source_available = media.is_some();
        let source_title = media.map_or_else(|| example.source_title.clone(), |m| m.title.clone());
        let show_text = revealed || !has_audio;
        let heading = if show_text {
            card.term.clone()
        } else {
            t("用例の音声を聴く", "Listen to the example").to_owned()
        };
        let short = window.viewport_size().height < px(760.);
        let mut prompt = column()
            .gap_3()
            .px_6()
            .py(px(if short { 10. } else { 20. }))
            .child(
                div()
                    .id("review-prompt")
                    .test_support()
                    .track_focus(&self.prompt_focus)
                    .role(gpui_kit::accesskit::Role::Heading)
                    .aria_level(2)
                    .aria_label(heading.clone())
                    .when(
                        !revealed && !self.prompt_focus.is_focused(window),
                        |prompt| prompt.aria_active_descendant(),
                    )
                    .text_size(px(if short { 26. } else { 34. }))
                    .line_height(relative(1.4))
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .whitespace_normal()
                    .child(heading),
            )
            .when(show_text, |prompt| {
                let original = example.original_text().unwrap_or_else(|| {
                    t(
                        "場面の原文は記録されていません",
                        "No original text was recorded",
                    )
                    .into()
                });
                prompt.child(
                    div()
                        .id("review-original")
                        .test_support()
                        .role(gpui_kit::accesskit::Role::Label)
                        .aria_value(original.clone())
                        .text_size(px(if short { 16. } else { 18. }))
                        .line_height(relative(1.8))
                        .whitespace_normal()
                        .child(original),
                )
            });
        if !has_audio {
            prompt = prompt.child(div().id("review-audio-unavailable").test_support().child(
                muted(t("カード音声を利用できません", "Card audio is unavailable")),
            ));
        } else if let Some(key) = &self.review_current {
            let audio_key = key.clone();
            let audio_label = t("文脈を聴く", "Listen in context");
            prompt = prompt.child(
                div().child(
                    button("review-audio")
                        .ghost()
                        .icon(IconName::AudioLines)
                        .accessibility_id("review-audio")
                        .accessibility_label(audio_label)
                        .tooltip(t("文脈を聴く (R)", "Listen in context (R)"))
                        .child(row().gap_2().child(audio_label).child(keycap_hint("r", cx)))
                        .disabled(disabled)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.audio(audio_key.clone(), cx)),
                        ),
                ),
            );
        }
        let prompt = super::motion_controls::entrance_lift(prompt, prompt_enter, 6.);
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
                    .text_size(px(TEXT_CAPTION))
                    .text_color(theme.muted_foreground)
                    .child(t("意味", "Meaning")),
            )
            .child(
                div()
                    .id("review-meaning")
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
                                .id("review-translation")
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
                                .id("review-explanation")
                                .role(gpui_kit::accesskit::Role::Label)
                                .aria_value(text.clone())
                                .text_size(px(15.))
                                .line_height(relative(1.8))
                                .child(text)
                                .test_support(),
                        ),
                )
            });
        let answer = column().relative().gap_0().when(revealed, |answer| {
            answer.child(super::motion_controls::reveal_vertical(
                answer_content,
                answer_progress,
            ))
        });
        let study_target = study_target(example);
        let footer = row()
            .px_6()
            .py_4()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .child(
                button("review-source")
                    .ghost()
                    .icon(IconName::BookOpen)
                    .accessibility_id("review-source")
                    .flex_1()
                    .min_w_0()
                    .h_auto()
                    .min_h(px(36.))
                    .py_2()
                    .accessibility_label(source_title.clone())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .child(source_title),
                    )
                    .disabled(disabled || !source_available)
                    .on_click(move |_, _, cx| {
                        let target = study_target.clone();
                        source.update(cx, |s, cx| s.open_study_at(target, cx))
                    }),
            )
            .child({
                let edit_id = card.id.clone();
                let edit_control_id = "review-edit";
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
            .child(
                muted(if ja {
                    format!("{} 回の復習", card.review_count)
                } else {
                    format!("{} reviews", card.review_count)
                })
                .font_features(tabular_numbers()),
            );
        let body = column()
            .id(gpui_kit::SharedString::from(format!(
                "review-card-{}",
                card.id
            )))
            .gap_0()
            .rounded(px(RADIUS_LG))
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .overflow_hidden()
            .child(
                row()
                    .justify_between()
                    .px_6()
                    .pt_4()
                    .child(muted(language_name(&card.language, ja))),
            );
        if window.viewport_size().height < px(600.) {
            let reading = if revealed {
                body.child(answer).child(prompt)
            } else {
                body.child(prompt)
            };
            return reading.flex_none().child(footer).into_any_element();
        }
        let body = body
            .flex_1()
            .min_h(px(340.))
            .child(prompt)
            .child(
                answer
                    .flex_1()
                    .id("review-answer-scroll")
                    .min_h(px(64.))
                    .overflow_y_scroll()
                    .test_support(),
            )
            .child(footer);
        body.into_any_element()
    }
    fn completion_destination(&self, cx: &gpui_kit::App) -> (Route, String) {
        let session = self.session.read(cx);
        if let Some(media) = session.review_source.as_ref().and_then(|id| {
            session
                .snapshot
                .as_ref()?
                .media
                .iter()
                .find(|m| &m.id == id)
        }) {
            let label = if session.text("ja", "en") == "ja" {
                format!("「{}」に戻る", media.title)
            } else {
                format!("Return to {}", media.title)
            };
            (Route::Study(media.id.clone()), label)
        } else {
            (
                Route::Library,
                session.text("作品に戻る", "Back to watching").to_owned(),
            )
        }
    }
    fn review_complete(
        &self,
        reviewed_empty: bool,
        filtered_scope: bool,
        disabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let theme = cx.theme();
        let (return_route, return_label) = self.completion_destination(cx);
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
            .id("review-complete")
            .role(gpui_kit::accesskit::Role::Heading)
            .aria_level(2)
            .aria_label(heading)
            .text_size(px(24.))
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .child(heading);
        let title = title
            .test_support()
            .track_focus(&self.prompt_focus)
            .when(!self.prompt_focus.is_focused(window), |heading| {
                heading.aria_active_descendant()
            })
            .into_any_element();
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
                        "作品の続きを観るか、学習ノートで保存した表現を確認できます。",
                        "Continue watching or browse the phrases you have saved.",
                    ))),
            )
            .content(
                EmptyContent::new().child(
                    row()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .justify_center()
                        .gap_2()
                        .when(filtered_scope, |actions| {
                            actions.child(
                                button("review-clear-scope")
                                    .label(t("すべての表現を復習", "Review all phrases"))
                                    .disabled(disabled)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_scope(None, None, cx);
                                    })),
                            )
                        })
                        .child(
                            button("review-library")
                                .accessibility_id("review-return")
                                .primary()
                                .tooltip(format!("{return_label} (Enter)"))
                                .w_full()
                                .min_w_0()
                                .h_auto()
                                .min_h(px(38.))
                                .py_2()
                                .accessibility_label(return_label.clone())
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .child(return_label),
                                )
                                .disabled(disabled)
                                .on_click(move |_, _, cx| {
                                    library.update(cx, |s, cx| s.navigate(return_route.clone(), cx))
                                }),
                        )
                        .child(
                            button("review-phrases")
                                .label(t("学習ノートを開く", "Open notebook"))
                                .disabled(disabled)
                                .on_click(move |_, _, cx| {
                                    phrases.update(cx, |s, cx| s.navigate(Route::Cards, cx))
                                }),
                        ),
                ),
            )
            .into_any_element()
    }
    fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.viewport_size().height < px(600.) {
            self.review_scroll.set_offset(Default::default());
        }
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
            .filter(|card| !card.suspended && !card.examples.is_empty())
            .filter_map(|card| {
                surtitle_core::datetime::parse_rfc3339(&card.due_at)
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
            let delay = std::time::Duration::try_from(due.duration_since(now))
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
    fn audio(&mut self, key: ExampleKey, cx: &mut Context<Self>) {
        if self.editors.read(cx).frozen() {
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let host = backend.host.clone();
        let request = key.clone();
        run(
            &backend,
            cx,
            commands::playback::play_card_audio(
                host,
                &state,
                request.card,
                request.example,
                request.generation,
            ),
            move |this, result, cx| {
                if this.review
                    && (!this.review_active || this.review_current.as_ref() != Some(&key))
                {
                    return;
                }
                if this.review && result.is_err() {
                    this.failed_audio.insert(key.example);
                    let snapshot = this.session.read(cx).snapshot.as_ref();
                    this.retry_audio = snapshot.and_then(|snapshot| {
                        let card = snapshot.cards.iter().find(|card| card.id == key.card)?;
                        let (next, audio) = select_review_example(
                            card,
                            this.media_filter.as_deref(),
                            &snapshot.available_card_audio,
                            &this.failed_audio,
                        )?;
                        audio.then(|| ExampleKey::new(card, next, &snapshot.learning_generation))
                    });
                }
                this.error = result.err();
            },
        );
    }
    fn move_example(&mut self, destination: CardDestination, cx: &mut Context<Self>) {
        let Some(key) = self.moving.clone() else {
            return;
        };
        if self.busy || self.editors.read(cx).frozen() {
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.busy = true;
        run(
            &backend,
            cx,
            async move {
                commands::cards::move_card_example(
                    &state,
                    &key.card,
                    &key.example,
                    &destination,
                    &key.generation,
                )
            },
            |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(()) => {
                        this.moving = None;
                        this.error = None;
                        this.session.update(cx, |session, cx| session.refresh(cx));
                    }
                    Err(error) => this.error = Some(error),
                }
            },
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
    fn rate(&mut self, key: ExampleKey, rating: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.editors.read(cx).frozen() {
            return;
        }
        if self.review_current.as_ref() != Some(&key) || !self.revealed {
            return;
        }
        let Some(expected) = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .filter(|s| s.learning_generation == key.generation)
            .and_then(|s| {
                s.cards.iter().find(|card| {
                    card.id == key.card
                        && card.due_at == key.due_at
                        && card.review_count == key.review_count
                })
            })
            .cloned()
        else {
            return;
        };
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
        let reviewed_id = key.card;
        let previous_due = expected.due_at.clone();
        run(
            &backend,
            cx,
            async move {
                commands::cards::rate_card_with_receipt(
                    &state,
                    expected,
                    key.example,
                    key.generation,
                    rating,
                )
            },
            move |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(receipt) => {
                        this.reviewed.insert(reviewed_id, previous_due);
                        this.last_undo = Some(receipt);
                        this.revealed = false;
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
                        this.autoplay_card_id = None;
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
            self.busy = false;
            self.error = None;
            self.retry_audio = None;
            self.last_undo = None;
            self.reviewed.clear();
            self.autoplay_card_id = None;
            self.review_current = None;
            self.moving = None;
            self.failed_audio.clear();
            self.revealed = false;
        }
        let snapshot = self.session.read(cx).snapshot.clone();
        let query = self.search.read(cx).value().trim().to_lowercase();
        let now = self.session.read(cx).utc_now();
        let due = move |card: &StudyCard| {
            !card.suspended
                && !card.examples.is_empty()
                && surtitle_core::datetime::parse_rfc3339(&card.due_at)
                    .is_ok_and(|date| date <= now)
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
                for example in s.cards.iter().flat_map(|card| &card.examples) {
                    let title = s
                        .media
                        .iter()
                        .find(|m| m.id == example.media_id)
                        .map(|m| m.title.clone())
                        .unwrap_or_else(|| example.source_title.clone());
                    map.entry(example.media_id.clone()).or_insert(title);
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
                    && self.media_filter.as_ref().is_none_or(|media_id| {
                        card.examples.iter().any(|e| &e.media_id == media_id)
                    });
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
                        ]
                        .iter()
                        .any(|text| text.to_lowercase().contains(&query))
                        || card.examples.iter().any(|e| {
                            e.source_title.to_lowercase().contains(&query)
                                || e.source_cues
                                    .iter()
                                    .any(|cue| cue.text.to_lowercase().contains(&query))
                        }))
            })
            .cloned()
            .collect();
        let disabled = self.busy || self.editors.read(cx).frozen();
        let theme = cx.theme().clone();
        let gutter = 24.;
        let viewport = window.viewport_size();
        let resized = self
            .viewport_size
            .is_some_and(|previous| previous != viewport);
        self.viewport_size = Some(viewport);
        if self.review {
            if let Some(previous_focus) = self.focus_after_rating.take()
                && previous_focus.is_focused(window)
            {
                self.prompt_focus.focus(window, cx);
            }
            let current = cards.first().and_then(|card| {
                let snapshot = snapshot.as_ref()?;
                let (example, audio) = select_review_example(
                    card,
                    self.media_filter.as_deref(),
                    &snapshot.available_card_audio,
                    &self.failed_audio,
                )?;
                Some((
                    card,
                    example,
                    audio,
                    ExampleKey::new(card, example, &snapshot.learning_generation),
                ))
            });
            let next_id = current.as_ref().map(|(_, _, _, key)| key.clone());
            if self.review_current != next_id {
                self.review_scroll.set_offset(Default::default());
                self.revealed = false;
            }
            self.review_current = next_id;
            let autoplay_enabled = snapshot
                .as_ref()
                .is_some_and(|s| s.settings.review_autoplay_audio);
            let retry_audio = self
                .retry_audio
                .take()
                .is_some_and(|key| Some(&key) == self.review_current.as_ref());
            if !self.review_active || !(autoplay_enabled || retry_audio) {
                self.autoplay_card_id = None;
            } else if !disabled && window.is_visible() {
                if let Some((_, _, has_audio, key)) = &current {
                    if self.autoplay_card_id.as_ref() != Some(key) {
                        self.autoplay_card_id = Some(key.clone());
                        if *has_audio {
                            let id = key.clone();
                            let entity = cx.entity().downgrade();
                            let handle = window.window_handle();
                            gpui_kit::App::defer(cx, move |cx| {
                                let visible = handle
                                    .update(cx, |_, window, _| window.is_visible())
                                    .unwrap_or(false);
                                if visible {
                                    let _ = entity.update(cx, |this, cx| {
                                        if this.review_active
                                            && !this.busy
                                            && this.review_current.as_ref() == Some(&id)
                                        {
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
            let reviewed_empty = self.reviewed.is_empty();
            let filtered_scope = self.language.is_some() || self.media_filter.is_some();
            let total = self.reviewed.len() + cards.len();
            let back = self.session.clone();
            let (return_route, back_label) = match self
                .session
                .read(cx)
                .review_return_route
                .clone()
                .unwrap_or(Route::Library)
            {
                Route::Cards => (Route::Cards, t("学習ノートに戻る", "Back to notebook")),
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
            let current_has_audio = current.as_ref().is_some_and(|(_, _, audio, _)| *audio);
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
            let compact_review = window.viewport_size().height < px(600.);
            let mut pinned_actions = None;
            if let Some((card, example, has_audio, key)) = current {
                if self.last_review_card_id.as_deref() != Some(card.id.as_str()) {
                    if self.last_review_card_id.is_some() {
                        self.review_card_generation = self.review_card_generation.wrapping_add(1);
                    }
                    self.last_review_card_id = Some(card.id.clone());
                }
                let prompt_enter = if self.review_card_generation > 0 {
                    super::motion::enter_once(
                        ("review-card-enter", self.review_card_generation as usize),
                        if resized {
                            std::time::Duration::ZERO
                        } else {
                            super::motion::ENTRANCE
                        },
                        super::motion::entering_easing(),
                        window,
                        cx,
                    )
                } else {
                    1.
                };
                let short = window.viewport_size().height < px(760.);
                let retention = snapshot.as_ref().map_or(0.9, |s| s.settings.retention);
                let intervals = surtitle_core::preview_review_intervals(card, retention, now).ok();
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
                let body = self.review_card(
                    card,
                    example,
                    ReviewCardState {
                        has_audio,
                        disabled,
                        prompt_enter,
                    },
                    window,
                    cx,
                );
                inner = inner.child(body);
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
                let id = key;
                let actions = column()
                        .when(!compact_review, |actions| actions.min_h(px(140.)))
                        .when(compact_review, |actions| actions.w_full().max_w(px(840.)).mx_auto().flex_shrink_0().py_2().border_t_1().border_color(theme.border))
                        .gap_3()
                        .items_center()
                        .when(!compact_review || self.revealed, |actions| actions.child(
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
                        ))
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
                                                theme.foreground,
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
                                                format!("{} {label}: {detail}", index + 1)
                                            } else {
                                                format!(
                                                    "{} {label} ({interval}): {detail}",
                                                    index + 1
                                                )
                                            };
                                            button(rating)
                                                .track_focus(&self.rating_focus[index])
                                                .accessibility_id(format!("review-rate-{rating}"))
                                                .accessibility_label(a11y_label)
                                                .flex_1()
                                                .h(px(if compact_review { 56. } else if short { 78. } else { 90. }))
                                                .border_color(cue.opacity(0.45))
                                                .hover_border_color(cue)
                                                .disabled(disabled)
                                                .child(
                                                    column()
                                                        .gap_1()
                                                        .items_center()
                                                        .child(
                                                            div()
                                                                .text_size(px(TEXT_CAPTION))
                                                                .font_features(tabular_numbers())
                                                                .text_color(cue)
                                                                .child(caption),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(TEXT_BODY))
                                                                .font_weight(
                                                                    gpui_kit::FontWeight::MEDIUM,
                                                                )
                                                                .child(label),
                                                        )
                                                        .when(!compact_review, |label| label.child(muted(detail))),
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
                                    .h(px(if compact_review { 56. } else if short { 78. } else { 90. }))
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
                        .when(!compact_review, |actions| actions.child(
                            div()
                                .text_size(px(TEXT_CAPTION))
                                .text_color(theme.muted_foreground)
                                .child(t(
                                    "思い出しやすさに合わせて、次の復習時刻が調整されます。",
                                    "Your next review is scheduled from how well you recalled this phrase.",
                                )),
                        ));
                if compact_review {
                    pinned_actions = Some(actions);
                } else {
                    inner = inner.child(actions);
                }
            } else {
                if self.last_review_card_id.is_some() {
                    self.review_card_generation = self.review_card_generation.wrapping_add(1);
                    self.last_review_card_id = None;
                }
                let complete_enter = if self.review_card_generation > 0 {
                    super::motion::enter_once(
                        (
                            "review-complete-enter",
                            self.review_card_generation as usize,
                        ),
                        if resized {
                            std::time::Duration::ZERO
                        } else {
                            super::motion::ENTRANCE
                        },
                        super::motion::entering_easing(),
                        window,
                        cx,
                    )
                } else {
                    1.
                };
                let complete =
                    self.review_complete(reviewed_empty, filtered_scope, disabled, window, cx);
                inner = inner.child(super::motion_controls::entrance_lift(
                    complete,
                    complete_enter,
                    6.,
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
                            if event.keystroke.key == "enter" {
                                let (route, _) = this.completion_destination(cx);
                                this.session
                                    .update(cx, |session, cx| session.navigate(route, cx));
                                cx.stop_propagation();
                            }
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
                            "e" => this.open(id.card, window, cx),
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
                .px(px(gutter))
                .child(
                    column()
                        .id("review-content-scroll")
                        .track_scroll(&self.review_scroll)
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .py_4()
                        .child(inner.when_some(self.error.clone(), |body, error| {
                            body.child(
                                div()
                                    .id("review-error")
                                    .test_support()
                                    .aria_label(error.clone())
                                    .child(Alert::error("review-error-alert", error).small()),
                            )
                        })),
                )
                .children(pinned_actions);
            return page.into_any_element();
        }
        let candidates = snapshot
            .as_ref()
            .map(|s| s.candidates.as_slice())
            .unwrap_or_default();
        if self.candidates_page.is_none() && !candidates.is_empty() {
            self.candidates_page = Some(true);
        }
        let on_candidates = self.candidates_page.unwrap_or(false);
        let tabs = row().flex_wrap().gap_2().children(
            [
                (true, "notebook-candidates", t("候補", "Candidates")),
                (false, "notebook-cards", t("復習カード", "Review cards")),
            ]
            .into_iter()
            .map(|(page, id, label)| {
                button(id)
                    .accessibility_id(id)
                    .label(label)
                    .selected(on_candidates == page)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.candidates_page = Some(page);
                        cx.notify();
                    }))
            }),
        );
        if on_candidates {
            let mut body = column()
                .id("notebook")
                .size_full()
                .min_w_0()
                .p_4()
                .gap_3()
                .child(
                    row()
                        .flex_wrap()
                        .justify_between()
                        .gap_2()
                        .child(title("notebook-title", t("学習ノート", "Study notebook")))
                        .child(tabs),
                );
            if candidates.is_empty() {
                if self.candidate_form.take().is_some() {
                    #[cfg(feature = "e2e-test")]
                    crate::candidate_timeline::CandidateEvent::BeforeReviewFocus.record();
                    self.notebook_review_focus.focus(window, cx);
                    #[cfg(feature = "e2e-test")]
                    crate::candidate_timeline::CandidateEvent::AfterReviewFocus.record();
                }
                body = body.child(muted(t(
                    "視聴中に「候補に保存」を押すと、ここで復習カードにできます。",
                    "Save a candidate while watching to make a review card here.",
                )));
                if snapshot.as_ref().is_some_and(|s| s.cards.iter().any(due)) {
                    body = body.child(
                        button("notebook-review")
                            .accessibility_id("notebook-review")
                            .track_focus(&self.notebook_review_focus)
                            .self_start()
                            .primary()
                            .label(t("復習を始める", "Start review"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.session
                                    .update(cx, |session, cx| session.start_review(None, None, cx))
                            })),
                    );
                }
            } else {
                let count = candidates.len();
                // Preserve the selected draft across unrelated changes, then advance on consumption.
                if let Some((id, _)) = &self.candidate_form
                    && let Some(index) = candidates.iter().position(|c| &c.draft.id == id)
                {
                    self.candidate_ix = index;
                }
                self.candidate_ix = self.candidate_ix.min(count - 1);
                let draft = &candidates[self.candidate_ix].draft;
                if self
                    .candidate_form
                    .as_ref()
                    .is_none_or(|(id, _)| id != &draft.id)
                {
                    match super::source_form::notebook_form(
                        self.session.clone(),
                        self.sources.clone(),
                        draft.clone(),
                        window,
                        cx,
                    ) {
                        Ok(form) => {
                            self.candidate_form = Some((draft.id.clone(), form));
                            #[cfg(feature = "e2e-test")]
                            crate::candidate_timeline::CandidateEvent::CandidateFormOpened.record();
                            self.error = None;
                        }
                        Err(error) => {
                            self.candidate_form = None;
                            self.error = Some(error);
                        }
                    }
                }
                body = body.when(count > 1, |page| {
                    page.child(
                        row()
                            .flex_wrap()
                            .gap_3()
                            .child(muted(format!("{} / {count}", self.candidate_ix + 1)))
                            .children(
                                [
                                    (
                                        false,
                                        "previous-candidate",
                                        t("前の候補", "Previous candidate"),
                                    ),
                                    (true, "next-candidate", t("次の候補", "Next candidate")),
                                ]
                                .into_iter()
                                .map(|(next, id, label)| {
                                    compact_button(id)
                                        .accessibility_id(id)
                                        .label(label)
                                        .disabled(if next {
                                            self.candidate_ix + 1 >= count
                                        } else {
                                            self.candidate_ix == 0
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.candidate_ix = if next {
                                                this.candidate_ix + 1
                                            } else {
                                                this.candidate_ix.saturating_sub(1)
                                            };
                                            this.candidate_form = None;
                                            cx.notify();
                                        }))
                                }),
                            ),
                    )
                });
                if let Some((_, form)) = &self.candidate_form {
                    body = body.child(div().flex_1().min_h_0().child(form.clone()));
                }
                if let Some(error) = &self.error {
                    body = body.child(Alert::error("candidate-error", error.clone()).small());
                }
            }
            return body.into_any_element();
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
                        && self.media_filter.as_ref().is_none_or(|media_id| {
                            c.examples.iter().any(|e| &e.media_id == media_id)
                        })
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
            for example in &card.examples {
                key.push_str(&example.id);
            }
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
        if key != self.list_key {
            let filter = format!(
                "{:?}:{:?}:{:?}:{query}",
                self.language, self.media_filter, self.status_filter
            );
            if filter != self.list_filter {
                let anchor = self.list.logical_scroll_top();
                let ids = cards.iter().map(|card| card.id.clone()).collect::<Vec<_>>();
                self.list.splice(0..self.list.item_count(), cards.len());
                if let Some(index) = retained_anchor(&self.list_ids, anchor.item_ix, &ids) {
                    self.list.scroll_to(gpui_kit::ListOffset {
                        item_ix: index,
                        offset_in_item: anchor.offset_in_item,
                    });
                }
                self.list_filter = filter;
            } else {
                self.list.splice(0..self.list.item_count(), cards.len());
            }
            self.list_key = key;
            self.list_ids = cards.iter().map(|card| card.id.clone()).collect();
        }
        let view = cx.entity().downgrade();
        let model = self.session.clone();
        let filter = self.language_dropdown("card-language", &languages, ja, cx);
        let status_filter = self.status_filter_bar("card-status", ja, cx);
        let export = self.session.clone();
        let review = self.session.clone();
        let review_language = self.language.clone();
        let review_media = self.media_filter.clone();
        let expanded = self.expanded.clone();
        let scoped_media = self.media_filter.clone();
        let review_label = if due_count > 0 {
            format!("{}  {due_count}", t("復習する", "Start review"))
        } else {
            t("復習する", "Start review").into()
        };
        let review_capacity = format!("{}  {total}", t("復習する", "Start review"));
        let mut inner =
            column()
                .max_w(px(1040.))
                .mx_auto()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .gap_4()
                .child(
                    row()
                        .justify_between()
                        .gap_6()
                        .flex_wrap()
                        .child(title("notebook-title", t("学習ノート", "Study notebook")))
                        .child(
                            row()
                                .gap_2()
                                .child(
                                    button("cards-export")
                                        .icon(IconName::ArrowDownToLine)
                                        .label(t("書き出す", "Export"))
                                        .disabled(disabled)
                                        .on_click(move |_, _, cx| {
                                            export.update(cx, |s, cx| s.request_transfer(cx))
                                        }),
                                )
                                .child(
                                    button("cards-review")
                                        .primary()
                                        .disabled(disabled || due_count == 0)
                                        .icon(IconName::BookOpen)
                                        .accessibility_label(review_label.clone())
                                        .child(
                                            state_label(review_label, &[&review_capacity])
                                                .font_features(tabular_numbers()),
                                        )
                                        .on_click(move |_, _, cx| {
                                            review.update(cx, |s, cx| {
                                                s.start_review(
                                                    review_language.clone(),
                                                    review_media.clone(),
                                                    cx,
                                                )
                                            })
                                        }),
                                ),
                        ),
                )
                .child(tabs)
                .child(
                    row()
                        .justify_between()
                        .gap_4()
                        .flex_wrap()
                        .child(
                            row()
                                .gap_2()
                                .child(section_title(t("復習カード", "Review cards")))
                                .child(inline_count(count.to_string(), cx)),
                        )
                        .child(
                            row()
                                .gap_3()
                                .flex_wrap()
                                .when(
                                    media_options.len() > 1 || self.media_filter.is_some(),
                                    |controls| {
                                        controls.child(self.media_dropdown(
                                            "card-media",
                                            &media_options,
                                            ja,
                                            cx,
                                        ))
                                    },
                                )
                                .child(status_filter)
                                .child(filter)
                                .child(
                                    Input::new(&self.search)
                                        .id("card-search")
                                        .accessibility_id("card-search")
                                        .aria_label(t(
                                            "表現・訳・解説を検索",
                                            "Search phrases, translations, notes",
                                        ))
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
                                                    this.search.update(cx, |search, cx| {
                                                        search.set_value("", window, cx)
                                                    });
                                                    this.search
                                                        .read(cx)
                                                        .focus_handle(cx)
                                                        .focus(window, cx);
                                                    cx.notify();
                                                })),
                                            )
                                        })
                                        .max_w_full()
                                        .w(px(310.)),
                                ),
                        ),
                );
        if let Some(moving) = &self.moving
            && let Some(s) = snapshot.as_ref()
            && let Some(card) = s.cards.iter().find(|card| card.id == moving.card)
            && let Some(example) = card.examples.iter().find(|e| e.id == moving.example)
        {
            let handle = cx.entity().downgrade();
            let picker = destination_picker(
                &self.destination_search,
                &s.cards,
                &card.language,
                Some(&card.id),
                disabled,
                ja,
                cx,
                move |id, _, cx| {
                    let _ = handle.update(cx, |this, cx| {
                        this.move_example(CardDestination::Existing(id), cx)
                    });
                },
            );
            inner = inner.child(
                column()
                    .gap_2()
                    .child(section_title(t("用例の移動先", "Move example to")))
                    .child(muted(
                        example
                            .original_text()
                            .unwrap_or_else(|| example.source_title.clone()),
                    ))
                    .child(picker)
                    .child(
                        row()
                            .gap_2()
                            .child(
                                button("move-example-new")
                                    .accessibility_id("move-example-new")
                                    .disabled(disabled)
                                    .label(t("新しいカードに分ける", "Move to a new card"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.move_example(CardDestination::New, cx)
                                    })),
                            )
                            .child(
                                button("cancel-example-move")
                                    .label(t("キャンセル", "Cancel"))
                                    .disabled(disabled)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.moving = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            );
        }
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
                            .title(EmptyTitle::new().text_size(px(TEXT_HEADING)).child(if total > 0 {
                                t("一致するフレーズはありません", "No matching phrases")
                            } else {
                                t("復習カードはまだありません", "No review cards yet")
                            }))
                            .description(EmptyDescription::new().child(if total > 0 {
                                t(
                                    "検索語や言語・作品・状態の絞り込みを変えてください。",
                                    "Try another search, language, media, or status filter.",
                                )
                            } else {
                                t(
                                    "「候補」で表現を選び、「復習カードにする」を押すとここに表示されます。",
                                    "Open Candidates and choose Make review card to add a card here.",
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
                        .accessibility_label(format!("{}: {}", card.term, t("操作", "Actions")))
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
                    let snapshot = snapshot
                        .as_ref()
                        .expect("a listed card belongs to the snapshot");
                    let example = card
                        .examples
                        .iter()
                        .find(|e| scoped_media.as_ref().is_none_or(|id| &e.media_id == id));
                    let media =
                        example.and_then(|e| snapshot.media.iter().find(|m| m.id == e.media_id));
                    let title = media
                        .map(|m| m.title.clone())
                        .or_else(|| example.map(|e| e.source_title.clone()))
                        .unwrap_or_default();
                    let available = media.is_some();
                    let audio_id = card
                        .examples
                        .iter()
                        .find(|e| {
                            scoped_media.as_ref().is_none_or(|id| &e.media_id == id)
                                && snapshot.available_card_audio.contains(&e.id)
                        })
                        .map(|e| ExampleKey::new(card, e, &snapshot.learning_generation));
                    let is_due = due(card);
                    let first_target = example.map(study_target);
                    let has_details = !card.examples.is_empty()
                        || card
                            .translation
                            .as_ref()
                            .is_some_and(|text| !text.trim().is_empty())
                        || card
                            .explanation
                            .as_ref()
                            .is_some_and(|text| !text.trim().is_empty());
                    let details_content = (is_expanded && has_details).then(|| {
                        let mut details = column()
                            .pl_4()
                            .pr_4()
                            .py_3()
                            .gap_3()
                            .rounded(px(RADIUS_SM))
                            .border_l_2()
                            .border_color(cx.theme().primary)
                            .bg(cx.theme().secondary);
                        for (label, text) in [
                            (t("翻訳", "Translation"), card.translation.as_ref()),
                            (
                                t("解説・メモ", "Explanation or notes"),
                                card.explanation.as_ref(),
                            ),
                        ] {
                            if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
                                details = details.child(
                                    column().gap_1().child(muted(label)).child(
                                        div()
                                            .text_size(px(TEXT_BODY))
                                            .line_height(relative(1.75))
                                            .whitespace_normal()
                                            .child(text.clone()),
                                    ),
                                );
                            }
                        }
                        for (example_ix, example) in card.examples.iter().enumerate() {
                            let key = ExampleKey::new(card, example, &snapshot.learning_generation);
                            let move_key = key.clone();
                            let move_view = view.clone();
                            let audio_view = view.clone();
                            let target = study_target(example);
                            let session = model.clone();
                            let media = snapshot.media.iter().find(|m| m.id == example.media_id);
                            let title = media
                                .map_or_else(|| example.source_title.clone(), |m| m.title.clone());
                            details = details.child(
                                column()
                                    .gap_1()
                                    .child(div().child(example.original_text().unwrap_or_else(
                                        || {
                                            t(
                                                "場面の原文は記録されていません",
                                                "No original text was recorded",
                                            )
                                            .into()
                                        },
                                    )))
                                    .child(
                                        row()
                                            .flex_wrap()
                                            .gap_1()
                                            .child(
                                                compact_button(("example-source", example_ix))
                                                    .label(title)
                                                    .disabled(disabled || media.is_none())
                                                    .accessibility_id(format!(
                                                        "example-source-{}",
                                                        example.id
                                                    ))
                                                    .on_click(move |_, _, cx| {
                                                        session.update(cx, |s, cx| {
                                                            s.open_study_at(target.clone(), cx)
                                                        })
                                                    }),
                                            )
                                            .child(
                                                compact_button(("example-audio", example_ix))
                                                    .label(t("原音を聴く", "Listen"))
                                                    .accessibility_id(format!(
                                                        "example-audio-{}",
                                                        example.id
                                                    ))
                                                    .disabled(
                                                        disabled
                                                            || !snapshot
                                                                .available_card_audio
                                                                .contains(&example.id),
                                                    )
                                                    .on_click(move |_, _, cx| {
                                                        let _ = audio_view
                                                            .update(cx, |this, cx| {
                                                                this.audio(key.clone(), cx)
                                                            });
                                                    }),
                                            )
                                            .child(
                                                compact_button(("example-move", example_ix))
                                                    .label(t("用例を移動", "Move example"))
                                                    .accessibility_id(format!(
                                                        "example-move-{}",
                                                        example.id
                                                    ))
                                                    .disabled(disabled)
                                                    .on_click(move |_, window, cx| {
                                                        let _ = move_view.update(cx, |this, cx| {
                                                            this.moving = Some(move_key.clone());
                                                            this.destination_search
                                                                .update(cx, |s, cx| {
                                                                    s.set_value("", window, cx)
                                                                });
                                                            this.destination_search
                                                                .read(cx)
                                                                .focus_handle(cx)
                                                                .focus(window, cx);
                                                            cx.notify();
                                                        });
                                                    }),
                                            ),
                                    ),
                            );
                        }
                        div().pt_2().child(details).into_any_element()
                    });
                    let details_panel = super::motion_controls::collapsible_reveal(
                        format!("card-details-{}", card.id),
                        details_content,
                        resized,
                        window,
                        cx,
                    );
                    let article = column()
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
                                                .disabled(disabled || audio_id.is_none())
                                                .on_click(move |_, _, cx| {
                                                    let _ = audio_view.update(cx, |this, cx| {
                                                        if let Some(key) = &audio_id {
                                                            this.audio(key.clone(), cx)
                                                        }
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
                                column()
                                    .gap_0()
                                    .child(
                                        div().child(
                                            button(("card-details", index))
                                                .ghost()
                                                .icon(if is_expanded {
                                                    IconName::ChevronUp
                                                } else {
                                                    IconName::ChevronDown
                                                })
                                                .text_color(cx.theme().primary)
                                                .label(if ja {
                                                    format!(
                                                        "用例・訳・解説 ({})",
                                                        card.examples.len()
                                                    )
                                                } else {
                                                    format!(
                                                        "Examples and notes ({})",
                                                        card.examples.len()
                                                    )
                                                })
                                                .accessibility_id(format!(
                                                    "card-details-{}",
                                                    card.id
                                                ))
                                                .on_click(move |_, _, cx| {
                                                    let _ = detail_view.update(cx, |this, cx| {
                                                        this.expanded = if this.expanded.as_ref()
                                                            == Some(&detail_id)
                                                        {
                                                            None
                                                        } else {
                                                            Some(detail_id.clone())
                                                        };
                                                        cx.notify();
                                                    });
                                                }),
                                        ),
                                    )
                                    .when_some(details_panel, |group, panel| group.child(panel)),
                            )
                        });
                    article
                        .child(
                            row()
                                .justify_between()
                                .flex_wrap()
                                .mt_2()
                                .gap_4()
                                .when(first_target.is_some(), |footer| {
                                    footer.child(
                                        button(("card-source", index))
                                            .ghost()
                                            .icon(IconName::BookOpen)
                                            .label(title)
                                            .accessibility_id(format!("card-source-{}", card.id))
                                            .disabled(disabled || !available)
                                            .on_click(move |_, _, cx| {
                                                if let Some(target) = &first_target {
                                                    source.update(cx, |s, cx| {
                                                        s.open_study_at(target.clone(), cx)
                                                    })
                                                }
                                            }),
                                    )
                                })
                                .child(
                                    row()
                                        .gap_2()
                                        .child(muted(language_name(&card.language, ja)))
                                        .child(phrase_badge(
                                            if card.suspended {
                                                t("復習を停止中", "Reviews suspended")
                                            } else if card.examples.is_empty() {
                                                t("用例なし", "No examples")
                                            } else if is_due {
                                                t("復習の時間", "Ready to review")
                                            } else {
                                                t("次回の復習待ち", "Review scheduled")
                                            },
                                            is_due,
                                            cx,
                                        )),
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
