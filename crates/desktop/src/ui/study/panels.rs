// SPDX-License-Identifier: GPL-3.0-or-later
//! Retained companion panels. A tab always presents its corresponding content;
//! an intentional edit/review action may open the existing owned dialog.
use super::*;
#[cfg(test)]
use crate::application::ai::VocabularyCandidate;
pub(super) use crate::application::ai::scenes::BoundCandidate;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CompanionTab {
    Transcript,
    Transcription,
    Suggestions,
    Tools,
    Meaning,
}

impl CompanionTab {
    pub(super) fn order(self) -> usize {
        match self {
            Self::Transcript => 0,
            Self::Transcription => 1,
            Self::Suggestions => 2,
            Self::Tools => 3,
            Self::Meaning => 4,
        }
    }

    pub(super) fn rail_order(self) -> usize {
        match self {
            Self::Transcript | Self::Meaning => 0,
            Self::Transcription => 1,
            Self::Suggestions => 2,
            Self::Tools => 3,
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Transcript => "transcript",
            Self::Transcription => "transcription",
            Self::Suggestions => "suggestions",
            Self::Tools => "tools",
            Self::Meaning => "meaning",
        }
    }
}

impl StudyView {
    /// Every destination, including caption actions and return links, shares
    /// selection semantics and the same rendered transition channels.
    pub(super) fn companion_has_focus(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.companion_header_focus.contains_focused(window, cx)
            || self
                .companion_focus
                .iter()
                .any(|focus| focus.contains_focused(window, cx))
    }

    pub(super) fn select_companion(
        &mut self,
        tab: CompanionTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tab != self.companion_tab || !self.companion_open {
            self.captures.close_menu();
            let transfer_focus = self.companion_has_focus(window, cx);
            self.retained_selection = None;
            self.clear_retained_after_up = false;
            gpui_kit::base::TextSelection::clear(window, cx);
            if transfer_focus {
                let focus = if tab == CompanionTab::Transcript && !self.segments.is_empty() {
                    self.search.read(cx).focus_handle(cx)
                } else {
                    self.companion_focus[tab.order()].clone()
                };
                focus.focus(window, cx);
            }
        }
        if self.companion_open && self.companion_tab != tab {
            self.companion_tab_generation = self.companion_tab_generation.wrapping_add(1);
        }
        self.companion_tab = tab;
        self.companion_open = true;
        self.save_study_memo(cx);
        if tab == CompanionTab::Suggestions {
            self.refresh_candidates(cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_companion(
        &mut self,
        tab: CompanionTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.companion_open && self.companion_tab == tab {
            self.close_companion(window, cx);
        } else {
            self.select_companion(tab, window, cx);
        }
    }

    pub(super) fn close_companion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.companion_open {
            self.clear_cue_selection(window, cx);
            if self.companion_has_focus(window, cx) {
                self.focus.focus(window, cx);
            }
        }
        self.companion_open = false;
        self.captures.close_menu();
        self.save_study_memo(cx);
        cx.notify();
    }

    pub(super) fn tools_panel(&self, cx: &mut Context<Self>) -> gpui_kit::Stateful<gpui_kit::Div> {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t = |ja_text, en_text| if ja { ja_text } else { en_text };
        let frozen = self.sources.read(cx).frozen();
        let snapshot = self.session.read(cx).snapshot.clone();
        let jobs = snapshot
            .as_deref()
            .map(|snapshot| {
                snapshot
                    .jobs
                    .iter()
                    .filter(|job| job.media_id.as_deref() == Some(self.media_id.as_str()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        column()
            .id("study-tools-panel")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .p_4()
            .gap_4()
            .when(
                self.viewport_size
                    .is_some_and(|size| size.height < px(600.)),
                |body| {
                    body.when_some(
                        snapshot.as_ref().and_then(|snapshot| {
                            snapshot
                                .media
                                .iter()
                                .find(|media| media.id == self.media_id)
                        }),
                        |body, media| {
                            body.child(
                                div()
                                    .text_size(px(TEXT_HEADING))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(media.title.clone()),
                            )
                        },
                    )
                },
            )
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(t("教材と字幕", "Media and subtitles")),
            )
            .child(
                button("manage-media")
                    .self_start()
                    .icon(IconName::Settings2)
                    .accessibility_id("study-manage-media")
                    .label(t("教材の管理", "Manage media"))
                    .disabled(frozen)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let id = this.media_id.clone();
                        this.session
                            .update(cx, |session, cx| session.manage_media(id, cx));
                    })),
            )
            .child(
                button("ai-translate")
                    .self_start()
                    .icon(IconName::Languages)
                    .label(if self.selected.is_empty() {
                        t("字幕を全文翻訳", "Translate all subtitles")
                    } else {
                        t("選択した字幕を翻訳", "Translate selected subtitles")
                    })
                    .accessibility_id("ai-translate")
                    .disabled(frozen || self.segments.is_empty())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.request_ai(super::super::ai::AiKind::Translation, window, cx)
                    })),
            )
            .child(
                button("study-export")
                    .self_start()
                    .icon(IconName::Download)
                    .accessibility_id("study-export")
                    .label(t("字幕を書き出す", "Export subtitles"))
                    .disabled(frozen)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session
                            .update(cx, |session, cx| session.request_transfer(cx))
                    })),
            )
            .child(
                button("draft-study")
                    .self_start()
                    .icon(IconName::FileText)
                    .label(t("受信テキスト・下書き", "Received text and drafts"))
                    .disabled(frozen)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let id = this.media_id.clone();
                        this.session
                            .update(cx, |session, cx| session.request_draft_study(id, cx));
                    })),
            )
            .child(
                div()
                    .pt_4()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_size(px(16.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(t("この教材の処理", "Activity for this media")),
            )
            .when(jobs.is_empty(), |body| {
                body.child(
                    Empty::new().p_3().header(
                        EmptyHeader::new()
                            .media(
                                EmptyMedia::new()
                                    .with_variant(EmptyMediaVariant::Icon)
                                    .child(Icon::new(IconName::Activity)),
                            )
                            .description(EmptyDescription::new().child(t(
                                "実行中の処理はありません。",
                                "No activity for this media.",
                            ))),
                    ),
                )
            })
            .children(jobs.into_iter().map(|job| {
                let id = job.id.clone();
                let kind = match job.kind.as_str() {
                    "transcribe" => t("文字起こし", "Transcription").to_owned(),
                    "translate" => t("翻訳", "Translation").to_owned(),
                    "vocabulary" | "study" | "recommend" | "examples" => {
                        super::super::ai::job_kind_label(&job.kind, cx)
                    }
                    other => other.to_owned(),
                };
                let status = match job.status.as_str() {
                    "queued" => t("開始待ち", "Queued").to_owned(),
                    "running" => t("実行中", "Running").to_owned(),
                    "paused" => t("一時停止", "Paused").to_owned(),
                    "completed" => t("完了", "Completed").to_owned(),
                    "failed" => t("失敗", "Failed").to_owned(),
                    "cancelled" => t("中止", "Cancelled").to_owned(),
                    "unknown" => t("結果不明", "Unknown outcome").to_owned(),
                    other => other.to_owned(),
                };
                let pct = (job.progress * 100.).clamp(0., 100.) as f32;
                let progress_label = format!("{kind} · {status}");
                let live_line = self
                    .session
                    .read(cx)
                    .ai_runtime(&job.id)
                    .and_then(|runtime| super::super::ai::format_live_runtime_status(runtime, cx));
                column()
                    .gap_2()
                    .p_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        row()
                            .justify_between()
                            .gap_2()
                            .child(
                                row()
                                    .gap_2()
                                    .child(div().text_size(px(13.)).child(kind))
                                    .child(status_tag(status, job_status_tone(&job.status), cx)),
                            )
                            .when(job.request_counts.total > 0, |row| {
                                row.child(
                                    muted(format!("{pct:.0}%"))
                                        .flex_shrink_0()
                                        .font_features(tabular_numbers()),
                                )
                            }),
                    )
                    .when(job.request_counts.total > 0 && job.progress > 0., |body| {
                        body.child(
                            Progress::new(format!("study-job-progress-{id}"))
                                .value(pct)
                                .xsmall()
                                .accessibility_label(progress_label),
                        )
                    })
                    .when_some(live_line, |card, line| {
                        card.child(
                            div()
                                .text_size(px(12.))
                                .text_color(cx.theme().muted_foreground)
                                .font_features(tabular_numbers())
                                .child(line),
                        )
                    })
                    .child(
                        compact_button(format!("study-job-{id}"))
                            .self_start()
                            .label(t("結果・処理を確認", "Review result and activity"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.session
                                    .update(cx, |_, cx| cx.emit(UiEvent::ShowAiJob(id.clone())))
                            })),
                    )
            }))
    }

    pub(super) fn current_media_signature(&self, cx: &gpui_kit::App) -> Option<String> {
        let snapshot = self.session.read(cx).snapshot.as_ref()?;
        let media = snapshot
            .media
            .iter()
            .find(|media| media.id == self.media_id)?;
        serde_json::to_string(&(
            &media.path,
            media.audio_stream_index,
            &media.learning_language,
            &media.explanation_language,
        ))
        .ok()
    }
    fn meaning_candidate(&self, cx: &gpui_kit::App) -> Option<usize> {
        if self.meaning_stale(cx) {
            return None;
        }
        let term = self.meaning_term.clone().unwrap_or_else(|| {
            self.meaning_cues
                .iter()
                .map(|cue| cue.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        });
        self.candidates
            .iter()
            .enumerate()
            .filter(|(_, candidate)| {
                candidate
                    .value
                    .scene
                    .as_ref()
                    .is_none_or(|source| source.focus == self.meaning_term)
                    && candidate_matches(
                        candidate,
                        &self.meaning_cues,
                        &term,
                        &self.meaning_signature,
                    )
            })
            .min_by_key(|(_, candidate)| candidate.value.scene.is_none())
            .map(|(i, _)| i)
    }

    fn batch_notes(&self) -> Vec<usize> {
        if self.meaning_scenes.len() < 2 {
            return vec![];
        }
        self.meaning_scenes
            .iter()
            .filter_map(|scene| {
                self.candidates.iter().position(|candidate| {
                    candidate
                        .value
                        .scene
                        .as_ref()
                        .is_some_and(|source| source.focus.is_none() && source.scene == *scene)
                })
            })
            .collect()
    }

    pub(super) fn refresh_meaning_projection(&mut self, cx: &gpui_kit::App) {
        if self.meaning_waiting
            && !self.meaning_stale(cx)
            && (self.meaning_candidate(cx).is_some()
                || !self.batch_notes().is_empty()
                || self.meaning_cues.iter().any(|saved| {
                    self.cue_by_id(&saved.id).is_some_and(|cue| {
                        cue.translation
                            .as_ref()
                            .is_some_and(|text| !text.is_empty())
                    })
                }))
        {
            self.meaning_visible = true;
            self.meaning_waiting = false;
        }
    }
    pub(super) fn open_meaning(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() {
            return;
        }
        let (cues, term) = self.phrase_selection(window, cx);
        if cues.is_empty() {
            return;
        }
        self.meaning_signature = self.current_media_signature(cx).unwrap_or_default();
        self.meaning_scenes = if term.is_none() && cues.len() > 1 {
            crate::application::ai::scenes::selected_scenes(
                &self.segments,
                cues.iter().map(|cue| cue.id.as_str()),
            )
            .unwrap_or_default()
        } else {
            vec![]
        };
        self.meaning_cues = cues;
        self.meaning_term = term;
        let player = &self.session.read(cx).player;
        self.meaning_resume = player.position_ms;
        self.meaning_visible = true;
        self.meaning_waiting = false;
        self.control("pause", None, cx);
        self.select_companion(CompanionTab::Meaning, window, cx);
    }

    fn meaning_stale(&self, cx: &gpui_kit::App) -> bool {
        if self.current_media_signature(cx).as_deref() != Some(self.meaning_signature.as_str()) {
            return true;
        }
        self.meaning_cues.iter().any(|saved| {
            !self.cue_by_id(&saved.id).is_some_and(|current| {
                saved.start_ms == current.start_ms
                    && saved.end_ms == current.end_ms
                    && saved.text == current.text
                    && saved.status == current.status
                    && saved.timing_precision == current.timing_precision
                    && saved.reading == current.reading
            })
        })
    }

    fn meaning_ai(&mut self, cx: &mut Context<Self>) {
        if self.meaning_stale(cx) || self.meaning_cues.is_empty() || self.sources.read(cx).frozen()
        {
            return;
        }
        let cues = self.meaning_cues.clone();
        let intent = super::super::ai::AiIntent {
            media_id: self.media_id.clone(),
            kind: super::super::ai::AiKind::Study,
            start_ms: cues.iter().map(|s| s.start_ms).min().unwrap(),
            end_ms: cues.iter().map(|s| s.end_ms).max().unwrap(),
            focus_term: self.meaning_term.clone(),
        };
        self.meaning_waiting = true;
        self.session
            .update(cx, |_, cx| cx.emit(UiEvent::Ai { intent, cues }));
    }

    pub(super) fn edit_meaning(&mut self, kind: &str, cx: &mut Context<Self>) {
        if self.meaning_stale(cx) || self.sources.read(cx).frozen() {
            return;
        }
        if kind == "phrase" {
            if let Some(index) = self.meaning_candidate(cx) {
                self.prepare_suggestion(index, cx);
                return;
            }
            let cues = self
                .meaning_cues
                .iter()
                .filter_map(|saved| self.cue_by_id(&saved.id).cloned())
                .collect();
            self.capture(cues, self.meaning_term.clone(), cx);
            return;
        }
        if let Err(error) = super::super::source_form::open_with_term(
            self.session.clone(),
            self.sources.clone(),
            kind,
            self.meaning_cues.clone(),
            self.meaning_term.clone(),
            cx,
        ) {
            self.error = Some(error.to_string());
            cx.notify();
        }
    }

    pub(super) fn meaning_panel(
        &self,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t = |ja_text, en_text| if ja { ja_text } else { en_text };
        let stale = self.meaning_stale(cx);
        let disabled = self.sources.read(cx).frozen() || stale;
        let playback_disabled = disabled || !self.playback_ready(cx);
        let source = self
            .meaning_cues
            .iter()
            .map(|cue| cue.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let translation = self
            .meaning_cues
            .iter()
            .filter_map(|saved| {
                self.cue_by_id(&saved.id)
                    .and_then(|cue| cue.translation.as_deref())
            })
            .collect::<Vec<_>>()
            .join(" ");
        let candidate = self
            .meaning_candidate(cx)
            .map(|index| &self.candidates[index].value);
        let batch = if stale { vec![] } else { self.batch_notes() };
        let remaining = self.meaning_scenes.len().saturating_sub(batch.len());
        let translation = candidate
            .and_then(|c| c.translation.clone())
            .unwrap_or(translation);
        let display_term = candidate
            .map(|c| c.term.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| self.meaning_term.clone());
        let meaning = candidate
            .map(|candidate| candidate.meaning.clone())
            .unwrap_or_default();
        let explanation = candidate
            .map(|candidate| candidate.explanation.clone())
            .unwrap_or_default();
        let range = self
            .meaning_cues
            .first()
            .zip(self.meaning_cues.last())
            .map(|(first, last)| (first.start_ms, last.end_ms));
        let running_text_job = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|snapshot| {
                snapshot.jobs.iter().find(|job| {
                    job.media_id.as_deref() == Some(self.media_id.as_str())
                        && matches!(job.status.as_str(), "running" | "queued")
                        && matches!(job.kind.as_str(), "translate" | "vocabulary" | "study")
                })
            })
            .map(|job| job.id.clone());
        let matching_running_job = running_text_job.is_some();
        let (live_status, live_preview) = running_text_job
            .as_deref()
            .and_then(|job_id| self.session.read(cx).ai_runtime(job_id))
            .map(|runtime| {
                let status = super::super::ai::format_live_runtime_status(runtime, cx);
                let preview = runtime
                    .preview
                    .as_ref()
                    .map(|p| super::super::ai::runtime_preview_text(p).to_owned())
                    .filter(|text| !text.is_empty());
                (status, preview)
            })
            .unwrap_or((None, None));
        let ai_waiting = self.meaning_waiting || matching_running_job;
        column()
            .id("study-meaning-panel")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .p_5()
            .gap_4()
            .when(stale, |body| {
                body.child(
                    Alert::warning(
                        "meaning-stale-warning",
                        t(
                            "出典の字幕が変わりました。字幕や表現を選び直してください。",
                            "The source subtitles changed. Select the subtitles or phrase again.",
                        ),
                    )
                    .small(),
                )
            })
            .child(
                div()
                    .text_size(px(TEXT_HEADING))
                    .line_height(gpui_kit::relative(1.55))
                    .child(gpui_kit::base::SelectableText::new(
                        "meaning-source",
                        source,
                    )),
            )
            .when_some(display_term.clone(), |body, term| {
                body.child(
                    div()
                        .text_size(px(TEXT_SUBHEADING))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .pl_3()
                        .border_l_2()
                        .border_color(cx.theme().primary)
                        .text_color(cx.theme().primary)
                        .child(term),
                )
            })
            .child(
                compact_button("toggle-meaning")
                    .self_start()
                    .ghost()
                    .label(if self.meaning_visible {
                        t("意味を閉じる", "Hide meaning")
                    } else {
                        t("意味を見る", "Show meaning")
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.meaning_visible = !this.meaning_visible;
                        cx.notify();
                    })),
            )
            .when(ai_waiting, |body| {
                use gpui_kit::component::{Icon, Sizable, spinner::Spinner};
                body.child(
                    column()
                        .id("meaning-ai-waiting")
                        .test_support()
                        .gap_2()
                        .p_3()
                        .rounded(px(8.))
                        .bg(cx.theme().secondary)
                        .child(
                            row()
                                .gap_2()
                                .child(
                                    Spinner::new()
                                        .icon(Icon::new(IconName::RefreshCw))
                                        .with_size(px(16.)),
                                )
                                .child(muted(if let Some(status) = live_status.clone() {
                                    status
                                } else if matching_running_job {
                                    t(
                                        "AI が解説・翻訳を作成しています…",
                                        "AI is generating explanation / translation…",
                                    )
                                    .to_owned()
                                } else {
                                    t("AI の応答を待っています…", "Waiting for AI response…")
                                        .to_owned()
                                })),
                        )
                        .when_some(live_preview.clone(), |panel, preview| {
                            panel.child(
                                div()
                                    .id("meaning-ai-live-preview")
                                    .max_h(px(120.))
                                    .overflow_y_scroll()
                                    .p_2()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .bg(cx.theme().background)
                                    .text_size(px(12.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(preview),
                            )
                        }),
                )
            })
            .when(self.meaning_visible, |body| {
                body.child(
                    column()
                        .gap_3()
                        .text_size(px(15.))
                        .line_height(gpui_kit::relative(1.8))
                        .when(!meaning.is_empty(), |body| {
                            body.child(
                                div()
                                    .id("meaning-definition")
                                    .test_support()
                                    .role(gpui_kit::Role::Paragraph)
                                    .aria_label(meaning.clone())
                                    .child(meaning),
                            )
                        })
                        .when(batch.is_empty() && !translation.is_empty(), |body| {
                            body.child(
                                div()
                                    .id("meaning-translation")
                                    .test_support()
                                    .role(gpui_kit::Role::Paragraph)
                                    .aria_label(translation.clone())
                                    .child(translation),
                            )
                        })
                        .when(!explanation.is_empty(), |body| {
                            body.child(
                                div()
                                    .id("meaning-explanation")
                                    .test_support()
                                    .role(gpui_kit::Role::Paragraph)
                                    .aria_label(explanation.clone())
                                    .child(explanation),
                            )
                        })
                        .when(
                            candidate.is_none()
                                && batch.is_empty()
                                && self.meaning_cues.iter().all(|saved| {
                                    self.segments
                                        .iter()
                                        .find(|cue| cue.id == saved.id)
                                        .is_none_or(|cue| {
                                            cue.translation
                                                .as_ref()
                                                .is_none_or(|text| text.is_empty())
                                        })
                                }),
                            |body| {
                                body.child(div().child(t(
                                    "場面の訳と表現の使い方をまとめて確認できます。",
                                    "Get the translation and usage together.",
                                )))
                            },
                        ),
                )
            })
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        compact_button("meaning-play-range")
                            .icon(IconName::Play)
                            .label(t("この区間を再生", "Play this passage"))
                            .disabled(playback_disabled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.play_cues(
                                    this.meaning_cues.iter().map(|cue| cue.id.clone()).collect(),
                                    cx,
                                )
                            })),
                    )
                    .when_some(range, |body, (start, end)| {
                        body.child(
                            muted(format!(
                                "{}.{:03}–{}.{:03}",
                                timestamp(start),
                                start % 1000,
                                timestamp(end),
                                end % 1000
                            ))
                            .font_features(tabular_numbers()),
                        )
                    })
                    .child({
                        let looping = self.looping.is_some();
                        let loop_label = if looping {
                            t("リピート解除", "Stop repeat")
                        } else {
                            t("区間リピート", "Repeat passage")
                        };
                        compact_button("meaning-loop-range")
                            .icon(IconName::Repeat)
                            .toggled(looping)
                            .accessibility_label(loop_label)
                            .child(state_label(
                                loop_label,
                                &[
                                    t("リピート解除", "Stop repeat"),
                                    t("区間リピート", "Repeat passage"),
                                ],
                            ))
                            .disabled(playback_disabled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.looping.is_some() {
                                    this.set_loop(None, cx);
                                } else {
                                    this.loop_source = Some(this.meaning_cues.clone());
                                    this.set_loop(range, cx);
                                }
                            }))
                    }),
            )
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .when(self.meaning_scenes.len() > 4, |row| {
                        row.child(muted(t(
                            "一度に学べるのは4場面までです。",
                            "Select up to four scenes at a time.",
                        )))
                    })
                    .when(
                        self.meaning_scenes.len() <= 4
                            && (batch.is_empty() || remaining > 0)
                            && candidate.and_then(|c| c.scene.as_ref()).is_none(),
                        |row| {
                            row.child(
                                compact_button("ai-explanation")
                                    .icon(IconName::Sparkles)
                                    .label(if self.meaning_scenes.len() > 1 {
                                        if ja {
                                            format!("残りの{remaining}場面を学ぶ")
                                        } else if remaining == 1 {
                                            "Study the remaining scene".into()
                                        } else {
                                            format!("Study {remaining} scenes")
                                        }
                                    } else {
                                        t("この場面を学ぶ", "Study this scene").to_owned()
                                    })
                                    .accessibility_id("ai-explanation")
                                    .disabled(disabled || self.candidates_loading)
                                    .on_click(cx.listener(|this, _, _, cx| this.meaning_ai(cx))),
                            )
                        },
                    )
                    .child(
                        compact_button("edit-subtitle")
                            .ghost()
                            .icon(IconName::Pencil)
                            .label(t("字幕を編集", "Edit subtitle"))
                            .disabled(disabled || self.meaning_cues.len() != 1)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.edit_meaning("subtitle", cx)),
                            ),
                    ),
            )
            .when(self.meaning_visible && !batch.is_empty(), |body| {
                body.child(
                    column()
                        .id("meaning-batch")
                        .test_support()
                        .children(batch.iter().map(|&index| self.study_note(index, cx))),
                )
            })
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .mt_4()
                    .child(
                        self.captures.button(
                            button("save-meaning-phrase").primary().on_click(
                                cx.listener(|this, _, _, cx| this.edit_meaning("phrase", cx)),
                            ),
                            self.captures
                                .target(&self.meaning_cues, display_term.as_deref())
                                .as_ref(),
                            SaveStyle::Meaning,
                            cx.weak_entity(),
                            ja,
                            disabled,
                        ),
                    )
                    .child(
                        button("meaning-resume")
                            .icon(IconName::Play)
                            .label(t(
                                "元の位置から再生を再開",
                                "Resume from the original position",
                            ))
                            .disabled(playback_disabled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.set_loop(None, cx);
                                this.control("seek", Some(this.meaning_resume as f64), cx);
                                this.control("play", None, cx);
                                this.select_companion(CompanionTab::Transcript, window, cx);
                            })),
                    ),
            )
    }

    pub(super) fn refresh_candidates(&mut self, cx: &mut Context<Self>) {
        if self.candidates_loading {
            self.scene_browser.refresh_pending = true;
            return;
        }
        self.candidates_loading = true;
        let example_card_id = self.scene_browser.card_id.clone();
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let media_id = self.media_id.clone();
        run(
            &backend,
            cx,
            async move {
                let before = commands::synchronization::get_change_checkpoint(&state)?;
                let panel =
                    commands::ai::study_panel(&state, &media_id, example_card_id.as_deref())?;
                if before != commands::synchronization::get_change_checkpoint(&state)? {
                    return Err(if ja {
                        "元のデータが更新されました。保存する前に候補を更新してください。"
                    } else {
                        "Source data changed; refresh suggestions before saving."
                    }
                    .into());
                }
                Ok(panel)
            },
            |this, result, cx| {
                this.candidates_loading = false;
                if std::mem::take(&mut this.scene_browser.refresh_pending) {
                    this.refresh_candidates(cx);
                    return;
                }
                match result {
                    Ok(panel) => {
                        this.candidates = panel.candidates;
                        match panel.scenes {
                            Ok(scenes) => {
                                this.scene_browser.sync(scenes);
                                this.candidates_error = None;
                            }
                            Err(error) => {
                                this.scene_browser.sync(Default::default());
                                this.candidates_error = Some(error);
                            }
                        }
                    }
                    Err(error) => {
                        this.scene_browser.sync(Default::default());
                        this.candidates.clear();
                        this.candidates_error = Some(error);
                    }
                }
                this.refresh_meaning_projection(cx);
            },
        );
    }

    fn prepare_suggestion(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() {
            return;
        }
        let Some(candidate) = self.candidates.get(index) else {
            return;
        };
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let value = candidate.value.clone();
        let cues = candidate.cues.clone();
        let signature = candidate.media_signature.clone();
        if !self.captures.begin(&cues, Some(&value.term)) {
            return;
        }
        cx.notify();
        let receiver = self.session.update(cx, |session, cx| {
            session.prepare_candidate(value, cues, signature, cx)
        });
        // The root gate drains normal run() operations. Await its reply directly
        // so this UI request cannot wait for itself inside that gate.
        cx.spawn(async move |view, cx| {
            let result = receiver.await.unwrap_or_else(|_| {
                Err(if ja {
                    "候補の保存が中断されました。"
                } else {
                    "Saving the candidate was interrupted."
                }
                .into())
            });
            let _ = view.update(cx, |this, cx| {
                this.finish_capture(result, cx);
            });
        })
        .detach();
    }

    pub(super) fn companion_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::Icon;
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t = |ja_text, en_text| if ja { ja_text } else { en_text };
        let theme = cx.theme();
        let leading = if self.companion_tab == CompanionTab::Meaning {
            row()
                .flex_1()
                .min_w(px(0.))
                .gap_1()
                .child(
                    compact_button("meaning-back-transcript")
                        .ghost()
                        .h(px(30.))
                        .px(px(6.))
                        .icon(IconName::ArrowLeft)
                        .label(t("字幕一覧", "Transcript"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.select_companion(CompanionTab::Transcript, window, cx)
                        })),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .child("/"),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .whitespace_normal()
                        .child(t("場面の理解", "Study this scene")),
                )
        } else {
            let (icon, heading) = if self.ai_visible() {
                (IconName::Sparkles, t("AI依頼", "AI request"))
            } else {
                match self.companion_tab {
                    CompanionTab::Transcript => (IconName::Captions, t("字幕一覧", "Transcript")),
                    CompanionTab::Transcription => {
                        (IconName::AudioLines, t("文字起こし", "Transcription"))
                    }
                    CompanionTab::Suggestions => {
                        (IconName::Sparkles, t("学ぶ場面", "Scenes to study"))
                    }
                    CompanionTab::Tools => (
                        IconName::SlidersHorizontal,
                        t("処理・管理", "Activity & tools"),
                    ),
                    CompanionTab::Meaning => unreachable!(),
                }
            };
            row()
                .flex_1()
                .min_w(px(0.))
                .gap_2()
                .child(Icon::new(icon).size(px(16.)).text_color(theme.primary))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .whitespace_normal()
                        .child(heading),
                )
        };
        row()
            .id("study-companion-header")
            .test_support()
            .track_focus(&self.companion_header_focus)
            .min_h(px(44.))
            .flex_shrink_0()
            .px_3()
            .justify_between()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .child(leading)
            .child(
                icon_button("close-study-companion", IconName::X, t("閉じる", "Close"))
                    .w(px(30.))
                    .h(px(30.))
                    .flex_shrink_0()
                    .on_click(cx.listener(|this, _, window, cx| this.close_companion(window, cx))),
            )
    }

    pub(super) fn activity_rail(
        &self,
        subtitle_panel: bool,
        resized: bool,
        outer_width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use gpui_kit::base::Toggle;
        use gpui_kit::component::{Icon, badge::Badge, tooltip::Tooltip};
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t = |ja_text, en_text| if ja { ja_text } else { en_text };
        let theme = cx.theme();
        let (border, popover, accent, secondary, primary, muted_fg, fg, ring, warning) = (
            theme.border,
            theme.popover,
            theme.accent,
            theme.secondary,
            theme.primary,
            theme.muted_foreground,
            theme.foreground,
            theme.ring,
            theme.warning,
        );
        let spring_move = theme.motion.spring_move;
        let settle = resized || cx.reduce_motion() || !window.is_visible();
        let item_bounds = window
            .use_keyed_state("study-activity-rail-item-bounds", cx, |_, _| {
                super::super::nav_indicator::item_bounds_slots(4)
            })
            .read(cx)
            .clone();
        let rail_bounds = window
            .use_keyed_state("study-activity-rail-container-bounds", cx, |_, _| {
                std::rc::Rc::new(std::cell::RefCell::new(
                    None::<gpui_kit::Bounds<gpui_kit::Pixels>>,
                ))
            })
            .read(cx)
            .clone();
        let indicator_reveal = motion::reveal(
            "study-activity-rail-indicator-open",
            subtitle_panel,
            if settle {
                std::time::Duration::ZERO
            } else if subtitle_panel {
                motion::CONTROL_HOVER
            } else {
                motion::CONTROL_RELEASE
            },
            motion::resizing_easing(),
            window,
            cx,
        );
        let (transcription_dot, tools_dot) = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .map(|snapshot| {
                let mut tx_running = false;
                let mut tx_attention = false;
                let mut any_running = false;
                let mut any_attention = false;
                for job in snapshot
                    .jobs
                    .iter()
                    .filter(|job| job.media_id.as_deref() == Some(self.media_id.as_str()))
                {
                    let is_tx = job.kind == "transcribe" || job.automatic_transcript;
                    let running = matches!(job.status.as_str(), "running" | "queued");
                    let attention = job.needs_attention
                        || matches!(job.status.as_str(), "paused" | "failed" | "unknown")
                        || job.pending_results > 0
                        || job.transcript_review;
                    if running {
                        any_running = true;
                        if is_tx {
                            tx_running = true;
                        }
                    }
                    if attention {
                        any_attention = true;
                        if is_tx {
                            tx_attention = true;
                        }
                    }
                }
                let pick = |att: bool, run: bool| {
                    if att {
                        Some(warning)
                    } else if run {
                        Some(primary)
                    } else {
                        None
                    }
                };
                (
                    pick(tx_attention, tx_running),
                    pick(any_attention, any_running),
                )
            })
            .unwrap_or((None, None));
        let items = [
            (
                "study-rail-transcript",
                CompanionTab::Transcript,
                IconName::Captions,
                t("字幕一覧", "Transcript"),
                subtitle_panel
                    && matches!(
                        self.companion_tab,
                        CompanionTab::Transcript | CompanionTab::Meaning
                    ),
                None,
            ),
            (
                "study-rail-transcription",
                CompanionTab::Transcription,
                if self.embedded_ai.is_some() {
                    IconName::Sparkles
                } else {
                    IconName::AudioLines
                },
                if self.embedded_ai.is_some() {
                    t("AI依頼", "AI request")
                } else {
                    t("文字起こし", "Transcription")
                },
                subtitle_panel && self.companion_tab == CompanionTab::Transcription,
                transcription_dot,
            ),
            (
                "study-rail-suggestions",
                CompanionTab::Suggestions,
                IconName::Sparkles,
                t("学ぶ場面", "Scenes to study"),
                subtitle_panel && self.companion_tab == CompanionTab::Suggestions,
                None,
            ),
            (
                "study-rail-tools",
                CompanionTab::Tools,
                IconName::SlidersHorizontal,
                t("処理・管理", "Activity & tools"),
                subtitle_panel && self.companion_tab == CompanionTab::Tools,
                tools_dot,
            ),
        ];
        let view = cx.entity().downgrade();
        let rail_order = self.companion_tab.rail_order();
        let indicator_bounds = (indicator_reveal > 0.)
            .then(|| {
                let container = (*rail_bounds.borrow())?;
                let item = item_bounds.borrow().get(rail_order).copied().flatten()?;
                let target_top = f32::from(item.origin.y - container.origin.y) + 14.;
                let target_h = (f32::from(item.size.height) - 28.).max(0.);
                let top = super::super::motion::spring_value(
                    "study-activity-rail-indicator-top",
                    target_top,
                    spring_move,
                    settle,
                    window,
                    cx,
                );
                Some((top, target_h))
            })
            .flatten();
        let rail_probe_bounds = rail_bounds.clone();
        let items_col = column()
            .relative()
            .w_full()
            .gap_1()
            .items_center()
            .child(
                gpui_kit::canvas(
                    move |bounds, window, _| {
                        let mut stored = rail_probe_bounds.borrow_mut();
                        let was_none = stored.is_none();
                        let unchanged = stored.is_some_and(|prev| {
                            super::super::nav_indicator::within_deadband(
                                f32::from(prev.origin.x),
                                f32::from(bounds.origin.x),
                            ) && super::super::nav_indicator::within_deadband(
                                f32::from(prev.origin.y),
                                f32::from(bounds.origin.y),
                            ) && super::super::nav_indicator::within_deadband(
                                f32::from(prev.size.width),
                                f32::from(bounds.size.width),
                            ) && super::super::nav_indicator::within_deadband(
                                f32::from(prev.size.height),
                                f32::from(bounds.size.height),
                            )
                        });
                        if !unchanged {
                            *stored = Some(bounds);
                            if was_none {
                                window.refresh();
                            }
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_0(),
            )
            .when_some(indicator_bounds, |rail, (top, height)| {
                rail.child(
                    div()
                        .id("study-activity-rail-indicator")
                        .test_support()
                        .absolute()
                        .left(px(0.))
                        .top(px(top + 10. * (1. - indicator_reveal)))
                        .w(px(3.))
                        .h(px((height * indicator_reveal).max(1.))),
                )
            })
            .children(items.into_iter().enumerate().map({
                let item_bounds = item_bounds.clone();
                move |(index, (id, tab, icon, label, active, dot))| {
                    let view = view.clone();
                    let icon_el = Icon::new(icon).size(px(18.));
                    let glyph = match dot {
                        Some(color) => Badge::new()
                            .dot()
                            .color(color)
                            .child(icon_el)
                            .into_any_element(),
                        None => icon_el.into_any_element(),
                    };
                    let item_fg = super::super::motion::color(
                        format!("{id}-rail-fg"),
                        if active { primary } else { muted_fg },
                        super::super::motion::COLOR,
                        window,
                        cx,
                    );
                    super::super::nav_indicator::NavItemProbe::new(
                        index,
                        item_bounds.clone(),
                        Toggle::new(id)
                            .pressed(active)
                            .accessibility_id(id)
                            .accessibility_label(label)
                            .relative()
                            .w_full()
                            .h(px(54.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .bg(cx.theme().transparent)
                            .text_color(item_fg)
                            .hover(move |style| style.bg(secondary).text_color(fg))
                            .focus_visible(move |style| style.border_1().border_color(ring))
                            .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                            .child(column().gap_1().items_center().child(glyph).child(
                                div().text_size(px(12.)).child(match tab {
                                    CompanionTab::Transcript | CompanionTab::Meaning
                                        if outer_width < RAIL_OUTER_WIDTH =>
                                    {
                                        t("字幕", "Subtitles")
                                    }
                                    CompanionTab::Transcript | CompanionTab::Meaning => {
                                        t("字幕", "Transcript")
                                    }
                                    CompanionTab::Transcription if self.embedded_ai.is_some() => {
                                        t("AI依頼", "AI request")
                                    }
                                    CompanionTab::Transcription => t("文字起こし", "Transcribe"),
                                    CompanionTab::Suggestions if outer_width < RAIL_OUTER_WIDTH => {
                                        t("学ぶ場面", "Scenes")
                                    }
                                    CompanionTab::Suggestions => t("学ぶ場面", "Scenes"),
                                    CompanionTab::Tools => t("教材管理", "Tools"),
                                }),
                            ))
                            .on_mouse_down(gpui_kit::MouseButton::Left, |_, window, _| {
                                window.prevent_default();
                            })
                            .on_change(move |_, _, window, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.toggle_companion(tab, window, cx);
                                });
                            }),
                    )
                }
            }));
        column()
            .id("study-activity-rail")
            .test_support()
            .role(gpui_kit::accesskit::Role::Toolbar)
            .aria_label(t("サイドパネル切替", "Study side panels"))
            .relative()
            .w(px(outer_width - 8.))
            .h_full()
            .flex_shrink_0()
            .ml(px(8.))
            .py_2()
            .px(px(4.))
            .items_center()
            .rounded(px(12.))
            .border_1()
            .border_color(border)
            .bg(popover)
            .child(
                super::super::nav_indicator::NavIndicatorHost::vertical(
                    "study-activity-rail-nav",
                    items_col,
                    item_bounds,
                    subtitle_panel.then_some(rail_order),
                    primary,
                    spring_move,
                )
                .variant(
                    super::super::nav_indicator::NavIndicatorVariant::VerticalRail {
                        bar_width: 3.0,
                        bar_inset_y: 14.0,
                        bar_radius: 1.5,
                        active_bg: Some(accent),
                        bg_inset_x: 0.0,
                        bg_radius: 8.0,
                    },
                ),
            )
    }

    pub(super) fn transcription_panel(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t = |ja_text, en_text| if ja { ja_text } else { en_text };
        let snapshot = self.session.read(cx).snapshot.clone();
        let jobs = snapshot
            .as_deref()
            .map(|snapshot| {
                snapshot
                    .jobs
                    .iter()
                    .filter(|job| {
                        job.media_id.as_deref() == Some(self.media_id.as_str())
                            && (job.kind == "transcribe" || job.automatic_transcript)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        column()
            .id("study-transcription-panel")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .p_4()
            .gap_4()
            .child(muted(t(
                "音声から字幕を作成し、結果と区切りを確認します。",
                "Create subtitles from audio, then review the text and boundaries.",
            )))
            .child(
                button("ai-transcription")
                    .accessibility_id("ai-transcription")
                    .self_start()
                    .icon(IconName::AudioLines)
                    .label(t(
                        "文字起こしの音声を準備",
                        "Prepare audio for transcription",
                    ))
                    .disabled(self.sources.read(cx).frozen())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.request_ai(super::super::ai::AiKind::Transcription, window, cx)
                    })),
            )
            .child(
                button("transcript-saved-excerpts")
                    .self_start()
                    .label(t("教材に保存した抜粋", "Saved excerpts for this media"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session.update(cx, |session, cx| {
                            session.request_draft_study(this.media_id.clone(), cx)
                        });
                    })),
            )
            .when(jobs.is_empty(), |body| {
                body.child(
                    Empty::new().p_3().header(
                        EmptyHeader::new()
                            .media(
                                EmptyMedia::new()
                                    .with_variant(EmptyMediaVariant::Icon)
                                    .child(Icon::new(IconName::AudioLines)),
                            )
                            .description(EmptyDescription::new().child(t(
                                "この教材の文字起こし履歴はありません。",
                                "No transcription history for this media.",
                            ))),
                    ),
                )
            })
            .children(jobs.into_iter().map(|job| {
                let id = job.id.clone();
                let state = match job.status.as_str() {
                    "completed" => t("完了", "Completed"),
                    "running" => t("実行中", "Running"),
                    "queued" => t("待機中", "Queued"),
                    "paused" => t("一時停止", "Paused"),
                    "cancelled" => t("中止", "Cancelled"),
                    "failed" => t("失敗", "Failed"),
                    _ => t("確認が必要", "Needs review"),
                };
                let pct = (job.progress * 100.).clamp(0., 100.) as f32;
                let shown_pct = super::super::motion_controls::progress(
                    format!("transcript-job-progress-{id}"),
                    pct / 100.,
                    window,
                    cx,
                ) * 100.;
                column()
                    .gap_2()
                    .pb_4()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        row()
                            .justify_between()
                            .child(status_tag(state, job_status_tone(&job.status), cx))
                            .when(job.request_counts.total > 0, |row| {
                                row.child(
                                    muted(format!("{pct:.0}%"))
                                        .w(px(40.))
                                        .flex_shrink_0()
                                        .text_right()
                                        .font_features(tabular_numbers()),
                                )
                            }),
                    )
                    .when(job.request_counts.total > 0 && job.progress > 0., |body| {
                        body.child(
                            Progress::new(format!("transcript-job-meter-{id}"))
                                .value(shown_pct)
                                .xsmall()
                                .accessibility_label(state),
                        )
                    })
                    .child(muted(job.created_at.clone()))
                    .child(
                        compact_button(format!("transcript-job-{}", id))
                            .self_start()
                            .label(t("結果・処理を確認", "Review result and activity"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.session
                                    .update(cx, |_, cx| cx.emit(UiEvent::ShowAiJob(id.clone())))
                            })),
                    )
            }))
    }

    fn study_note(&self, index: usize, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t = |ja_text, en_text| if ja { ja_text } else { en_text };
        let playback_disabled = !self.playback_ready(cx) || self.sources.read(cx).frozen();
        let candidate = &self.candidates[index];
        let value = &candidate.value;
        let cue_ids: Vec<String> = candidate.cues.iter().map(|cue| cue.id.clone()).collect();
        column()
            .p_5()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .child(value.term.clone()),
            )
            .child(div().text_size(px(15.)).child(value.meaning.clone()))
            .child(
                div()
                    .pl_3()
                    .my_2()
                    .border_l_2()
                    .border_color(cx.theme().border)
                    .child(gpui_kit::base::SelectableText::new(
                        format!("suggestion-example-{}", value.id),
                        value.example.clone(),
                    )),
            )
            .when_some(value.translation.clone(), |body, text| {
                body.child(div().text_size(px(15.)).child(text))
            })
            .when_some(
                value
                    .scene
                    .as_ref()
                    .map(|n| n.quote.clone())
                    .filter(|s| !s.is_empty() && s != &value.term),
                |body, quote| body.child(muted(format!("「{quote}」"))),
            )
            .when(!value.explanation.is_empty(), |body| {
                body.child(muted(value.explanation.clone()))
            })
            .child(
                row()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        compact_button(format!("play-suggestion-{}", value.id))
                            .ghost()
                            .icon(IconName::Play)
                            .label(t("音声を確認", "Play clip"))
                            .disabled(playback_disabled || cue_ids.is_empty())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.play_cues(cue_ids.clone(), cx);
                            })),
                    )
                    .child(
                        self.captures.button(
                            compact_button(format!("save-suggestion-{}", value.id)).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.prepare_suggestion(index, cx)
                                }),
                            ),
                            self.captures
                                .target(&candidate.cues, Some(&value.term))
                                .as_ref(),
                            SaveStyle::Suggestion(index),
                            cx.weak_entity(),
                            ja,
                            self.sources.read(cx).frozen(),
                        ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn suggestions_panel(
        &self,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        column()
            .id("study-suggestions-panel")
            .flex_1()
            .min_h(px(0.))
            .gap_0()
            .child(self.scene_header(cx))
            .when_some(self.candidates_error.clone(), |body, error| {
                body.child(
                    div()
                        .px_3()
                        .pb_2()
                        .child(Alert::error("suggestions-error", error).small()),
                )
            })
            .child(
                column()
                    .id("study-suggestions-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .gap_0()
                    .child(self.scene_picks(cx))
                    .children(
                        self.candidates
                            .iter()
                            .enumerate()
                            .filter(|_| self.scene_browser.card_id.is_none())
                            .map(|(index, _)| self.study_note(index, cx)),
                    ),
            )
    }
}

fn candidate_matches(
    candidate: &BoundCandidate,
    cues: &[SubtitleSegment],
    term: &str,
    signature: &str,
) -> bool {
    let Some(first) = cues.first() else {
        return false;
    };
    candidate.media_signature == signature
        && (candidate.value.scene.is_some() || candidate.value.term == term)
        && candidate.value.media_id == first.media_id
        && candidate.value.segment_id == first.id
        && candidate.cues.len() == cues.len()
        && candidate.cues.iter().zip(cues).all(|(actual, expected)| {
            actual.id == expected.id
                && actual.media_id == expected.media_id
                && actual.start_ms == expected.start_ms
                && actual.end_ms == expected.end_ms
                && actual.text == expected.text
                && actual.status == expected.status
                && actual.timing_precision == expected.timing_precision
        })
}

#[cfg(test)]
mod projection_tests {
    use super::*;

    fn fixture() -> (Vec<SubtitleSegment>, BoundCandidate) {
        let cue = SubtitleSegment {
            id: "source".into(),
            media_id: "media".into(),
            start_ms: 100,
            end_ms: 900,
            text: "Keep the source context.".into(),
            translation: None,
            status: "confirmed".into(),
            reading: None,
            timing_precision: "cue".into(),
            review_issues: vec![],
        };
        let value = VocabularyCandidate {
            scene: None,
            id: "candidate".into(),
            media_id: cue.media_id.clone(),
            segment_id: cue.id.clone(),
            source_cue_ids: vec![cue.id.clone()],
            start_ms: cue.start_ms,
            end_ms: cue.end_ms,
            term: cue.text.clone(),
            meaning: "A saved definition".into(),
            example: cue.text.clone(),
            explanation: "A saved explanation".into(),
            translation: None,
        };
        (
            vec![cue.clone()],
            BoundCandidate {
                value,
                cues: vec![cue],
                media_signature: "original-audio-and-languages".into(),
            },
        )
    }

    #[test]
    fn meaning_result_projects_only_for_the_original_source_and_focus_term() {
        let (mut cues, candidate) = fixture();
        let term = cues[0].text.clone();
        let signature = "original-audio-and-languages";
        assert!(candidate_matches(&candidate, &cues, &term, signature));
        cues[0].translation = Some("A newly applied translation".into());
        assert!(
            candidate_matches(&candidate, &cues, &term, signature),
            "translation completion keeps source identity"
        );
        assert!(!candidate_matches(
            &candidate,
            &cues,
            "Different selected term",
            signature
        ));
        assert!(!candidate_matches(
            &candidate,
            &cues,
            &term,
            "replacement-audio"
        ));
        cues[0].start_ms += 1;
        assert!(!candidate_matches(&candidate, &cues, &term, signature));
    }

    #[test]
    fn same_ids_do_not_rebind_a_candidate_to_replaced_text_or_media() {
        let (mut cues, candidate) = fixture();
        let term = cues[0].text.clone();
        cues[0].text = "Replacement text with the same cue ID".into();
        assert!(!candidate_matches(
            &candidate,
            &cues,
            &term,
            &candidate.media_signature
        ));
        cues[0] = candidate.cues[0].clone();
        cues[0].media_id = "another-media".into();
        assert!(!candidate_matches(
            &candidate,
            &cues,
            &term,
            &candidate.media_signature
        ));
    }
}
