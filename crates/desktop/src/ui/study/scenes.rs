// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::application::ai::scenes::{ReviewedExample, SceneList};
use crate::ui::ai::{AiIntent, AiKind};
use crate::ui::session::SceneDestination;
use surtitle_ai::StudyScene;

#[derive(Default)]
pub(super) struct Browser {
    pub(super) card_id: Option<String>,
    pub(super) refresh_pending: bool,
    list: SceneList,
    selected: Vec<StudyScene>,
    saving: bool,
    limit: usize,
}

impl Browser {
    pub(super) fn sync(&mut self, list: SceneList) {
        if list.media_signature != self.list.media_signature {
            self.selected.clear();
        }
        self.selected
            .retain(|scene| list.picks.iter().any(|p| p.scene == *scene));
        self.list = list;
        self.limit = self.limit.max(12);
    }
}

impl StudyView {
    pub(in crate::ui) fn show_scenes(
        &mut self,
        destination: SceneDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.embedded_ai = None;
        let card_id = match destination {
            SceneDestination::Examples(card_id) => Some(card_id),
            // A paid study step on an untranslated match must return to that
            // match for confirmation. It never appends an example by itself.
            SceneDestination::Notes(ids)
                if self
                    .scene_browser
                    .list
                    .picks
                    .iter()
                    .any(|pick| pick.scene.cues.iter().map(|cue| &cue.id).eq(&ids)) =>
            {
                self.scene_browser.card_id.clone()
            }
            _ => None,
        };
        if self.scene_browser.card_id != card_id {
            self.scene_browser = Browser {
                card_id,
                ..Default::default()
            };
        }
        self.select_companion(CompanionTab::Suggestions, window, cx);
    }

    fn check_scenes(&self, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen()
            || self.candidates_loading
            || self.scene_browser.list.remaining == 0
        {
            return;
        }
        let end_ms = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|s| s.media.iter().find(|m| m.id == self.media_id))
            .map(|m| m.duration_ms)
            .unwrap_or_default();
        let kind = self
            .scene_browser
            .card_id
            .clone()
            .map_or(AiKind::Recommend, AiKind::Examples);
        let intent = AiIntent {
            media_id: self.media_id.clone(),
            kind,
            start_ms: 0,
            end_ms,
            focus_term: None,
        };
        self.session
            .update(cx, |s, cx| s.request_ai(intent, vec![], cx));
    }

    fn study_selected(&mut self, example: Option<usize>, cx: &mut Context<Self>) {
        let selection = match example {
            Some(index) => {
                let Some(pick) = self.scene_browser.list.picks.get(index) else {
                    return;
                };
                std::slice::from_ref(&pick.scene)
            }
            None => self.scene_browser.selected.as_slice(),
        };
        if self.sources.read(cx).frozen()
            || self.candidates_loading
            || !(1..=4).contains(&selection.len())
        {
            return;
        }
        let selected = selection.iter().flat_map(|scene| &scene.cues);
        let Some(cues) = selected
            .map(|source| {
                self.cue_by_id(&source.id)
                    .filter(|cue| {
                        cue.text == source.text
                            && cue.start_ms == source.start_ms
                            && cue.end_ms == source.end_ms
                    })
                    .cloned()
            })
            .collect::<Option<Vec<_>>>()
        else {
            self.refresh_candidates(cx);
            return;
        };
        let intent = AiIntent {
            media_id: self.media_id.clone(),
            kind: AiKind::Study,
            focus_term: None,
            start_ms: cues.iter().map(|c| c.start_ms).min().unwrap(),
            end_ms: cues.iter().map(|c| c.end_ms).max().unwrap(),
        };
        self.session
            .update(cx, |s, cx| s.request_ai(intent, cues, cx));
    }

    fn add_example(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.scene_browser.saving || self.sources.read(cx).frozen() || self.candidates_loading {
            return;
        }
        let list = &self.scene_browser.list;
        let (Some(card), Some(pick)) = (&list.card, list.picks.get(index)) else {
            return;
        };
        let example = ReviewedExample {
            media_id: self.media_id.clone(),
            media_signature: list.media_signature.clone(),
            card: card.clone(),
            pick: pick.clone(),
        };
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.scene_browser.saving = true;
        self.candidates_error = None;
        cx.notify();
        run(
            &backend,
            cx,
            async move { commands::cards::add_reviewed_example(&state, example).await },
            |this, result, cx| {
                this.scene_browser.saving = false;
                match result {
                    Ok(()) => {
                        this.session.update(cx, |session, cx| {
                            let msg = session
                                .text("用例をカードに追加しました。", "Example added to the card.");
                            session.toast(crate::ui::toasts::ToastKind::Success, None, msg, cx);
                        });
                        this.refresh_candidates(cx);
                    }
                    Err(error) => this.candidates_error = Some(error),
                }
            },
        );
    }

    pub(super) fn scene_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session.read(cx);
        let ja = session.text("ja", "en") == "ja";
        let t = |j, e| if ja { j } else { e };
        let browser = &self.scene_browser;
        let list = &browser.list;
        let examples = browser.card_id.is_some();
        let frozen = self.sources.read(cx).frozen() || self.candidates_loading || browser.saving;
        let n = browser.selected.len();
        let level = session
            .snapshot
            .as_ref()
            .map(|s| s.settings.proficiency.as_str())
            .unwrap_or_default();
        column()
            .gap_2()
            .p_3()
            .flex_shrink_0()
            .when(examples, |body| {
                body.child(
                    compact_button("scene-exit-examples")
                        .ghost()
                        .self_start()
                        .label(t("学ぶ場面に戻る", "Back to scenes"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show_scenes(SceneDestination::Recommendations, window, cx)
                        })),
                )
            })
            .when_some(list.card.as_ref(), |body, card| {
                body.child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .whitespace_normal()
                        .child(format!("{} · {}", card.term, card.meaning)),
                )
            })
            .when(!examples, |body| {
                body.child(muted(if ja {
                    format!("{level} · 原文と音声を確認し、最大4場面を選択")
                } else {
                    format!("{level} · Preview and select up to four scenes")
                }))
            })
            .child(
                row()
                    .gap_2()
                    .flex_wrap()
                    .when(list.remaining > 0 || list.classified == 0, |r| {
                        r.child(
                            compact_button("ai-vocabulary")
                                .accessibility_id("ai-vocabulary")
                                .icon(IconName::Sparkles)
                                .disabled(frozen || list.remaining == 0)
                                .label(if examples {
                                    t("別の用例を探す", "Find other examples")
                                } else if list.classified > 0 {
                                    t("未判定の場面を探す", "Check new scenes")
                                } else {
                                    t("学ぶ場面を探す", "Find scenes to study")
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.check_scenes(cx))),
                        )
                    })
                    .when(!examples && !list.picks.is_empty(), |r| {
                        r.child(
                            compact_button("study-selected-scenes")
                                .accessibility_id("study-selected-scenes")
                                .primary()
                                .disabled(frozen || n == 0)
                                .label(if ja {
                                    format!("選んだ場面を学ぶ（{n}）")
                                } else {
                                    format!("Study selected ({n})")
                                })
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.study_selected(None, cx)),
                                ),
                        )
                    })
                    .child(
                        icon_button(
                            "refresh-suggestions",
                            IconName::RefreshCw,
                            t("候補を更新", "Refresh scenes"),
                        )
                        .disabled(frozen)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_candidates(cx))),
                    ),
            )
    }

    pub(super) fn scene_picks(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session.read(cx);
        let ja = session.text("ja", "en") == "ja";
        let t = |j, e| if ja { j } else { e };
        let browser = &self.scene_browser;
        let list = &browser.list;
        let examples = browser.card_id.is_some();
        let frozen = self.sources.read(cx).frozen() || self.candidates_loading || browser.saving;
        let language = session
            .snapshot
            .as_ref()
            .and_then(|s| s.media.iter().find(|m| m.id == self.media_id))
            .map(|m| m.learning_language.as_str())
            .unwrap_or_default();
        let empty = if self.candidates_loading {
            t("読み込み中…", "Loading…")
        } else if list.remaining > 0 && list.classified == 0 {
            if examples {
                t(
                    "同じ意味で使われた表現をこの教材から探します。",
                    "Find uses with the same meaning in this material.",
                )
            } else {
                t(
                    "字幕からレベルに合う場面を探します。字幕を直接選んで学ぶこともできます。",
                    "Find scenes at your level or choose a subtitle directly.",
                )
            }
        } else if examples {
            t(
                "一致する新しい用例はありません。",
                "No new matching examples.",
            )
        } else {
            t(
                "今のレベルに合う新しい場面はありません。字幕から直接選べます。",
                "No new scenes at this level. You can choose a subtitle directly.",
            )
        };
        column()
            .gap_0()
            .flex_shrink_0()
            .when(
                list.picks.is_empty()
                    && (examples || self.candidates.is_empty())
                    && self.candidates_error.is_none(),
                |body| body.child(div().px_3().py_2().child(muted(empty))),
            )
            .children(
                list.picks
                    .iter()
                    .take(browser.limit)
                    .enumerate()
                    .map(|(index, pick)| {
                        let scene = &pick.scene;
                        let ids: Vec<_> = scene.cues.iter().map(|c| c.id.clone()).collect();
                        let selected = browser.selected.contains(scene);
                        let start = timestamp(scene.cues[0].start_ms);
                        let text = scene.text(language);
                        let info = if examples {
                            let confidence = (pick.confidence * 100.).floor() as u32;
                            let label = if pick.confidence >= 0.90 {
                                t("一致", "Match")
                            } else {
                                t("要確認", "Check sense")
                            };
                            format!("{start} · {label} {confidence}%")
                        } else {
                            start
                        };
                        column()
                            .gap_2()
                            .p_3()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .when(selected, |b| b.bg(cx.theme().secondary))
                            .child(muted(info))
                            .child(gpui_kit::base::SelectableText::new(
                                format!("scene-source-{index}"),
                                text,
                            ))
                            .when_some(pick.translation.clone(), |body, translation| {
                                body.child(muted(translation))
                            })
                            .when(examples && pick.translation.is_none(), |body| {
                                body.child(muted(t(
                                    "訳なし · このまま追加できます",
                                    "No translation · Can be added as is",
                                )))
                            })
                            .child(
                                row()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        compact_button(("scene-play", index))
                                            .accessibility_id(format!("scene-play-{index}"))
                                            .ghost()
                                            .icon(IconName::Play)
                                            .label(t("再生", "Play"))
                                            .disabled(frozen || !self.playback_ready(cx))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.play_cues(ids.clone(), cx)
                                            })),
                                    )
                                    .when(!examples, |r| {
                                        r.child(
                                            Checkbox::new(("scene-select", index))
                                                .label(t("選択", "Select"))
                                                .checked(selected)
                                                .disabled(
                                                    frozen
                                                        || !selected && browser.selected.len() >= 4,
                                                )
                                                .on_change(cx.listener(
                                                    move |this, checked: &bool, _, cx| {
                                                        let browser = &mut this.scene_browser;
                                                        if let Some(pick) =
                                                            browser.list.picks.get(index)
                                                        {
                                                            browser
                                                                .selected
                                                                .retain(|s| s != &pick.scene);
                                                            if *checked
                                                                && browser.selected.len() < 4
                                                            {
                                                                browser
                                                                    .selected
                                                                    .push(pick.scene.clone());
                                                            }
                                                            cx.notify();
                                                        }
                                                    },
                                                )),
                                        )
                                    })
                                    .when(examples && pick.translation.is_none(), |r| {
                                        r.child(
                                            compact_button(("study-example", index))
                                                .ghost()
                                                .label(t("この場面を学ぶ", "Study this scene"))
                                                .disabled(frozen)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.study_selected(Some(index), cx)
                                                })),
                                        )
                                    })
                                    .when(examples, |r| {
                                        r.child(
                                            compact_button(("add-scene-example", index))
                                                .accessibility_id(format!(
                                                    "add-scene-example-{index}"
                                                ))
                                                .label(t("このカードに追加", "Add to this card"))
                                                .disabled(frozen)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.add_example(index, cx)
                                                })),
                                        )
                                    }),
                            )
                    }),
            )
            .when(browser.limit < list.picks.len(), |body| {
                body.child(
                    compact_button("more-scene-examples")
                        .label(t("さらに表示", "Show more"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.scene_browser.limit += 12;
                            cx.notify();
                        })),
                )
            })
            .when(!examples && !self.candidates.is_empty(), |body| {
                body.child(
                    div()
                        .p_3()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(t("生成済みの学習内容", "Study notes")),
                )
            })
    }
}
