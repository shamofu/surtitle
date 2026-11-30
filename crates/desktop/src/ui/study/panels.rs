// SPDX-License-Identifier: GPL-3.0-or-later
//! Retained companion panels. A tab always presents its corresponding content;
//! an intentional edit/review action may open the existing owned dialog.
use super::*;
use crate::application::ai::VocabularyCandidate;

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

pub(super) const RAIL_SHIFT_PX: f32 = 12.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CompanionLayer {
    pub tab: CompanionTab,
    pub x_fraction: f32,
    pub y_px: f32,
    pub reveal: f32,
    pub from_bottom: bool,
}

pub(super) struct CompanionFrame {
    pub layers: Vec<CompanionLayer>,
    pub running: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct LayerPose {
    x_fraction: f32,
    y_px: f32,
    opacity: f32,
}

impl LayerPose {
    const REST: Self = Self {
        x_fraction: 0.,
        y_px: 0.,
        opacity: 1.,
    };

    fn lerp(self, target: Self, t: f32) -> Self {
        Self {
            x_fraction: self.x_fraction + (target.x_fraction - self.x_fraction) * t,
            y_px: self.y_px + (target.y_px - self.y_px) * t,
            opacity: self.opacity + (target.opacity - self.opacity) * t,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct LayerTrack {
    tab: CompanionTab,
    from: LayerPose,
    target: LayerPose,
    /// +1.0 when this layer entered from below (down the rail), -1.0 from above.
    vertical_dir: f32,
}

/// Hybrid companion transition controller:
/// - `Transcript <-> Meaning` uses horizontal push/pop to express drill-in depth.
/// - Sibling destinations along the vertical Activity Rail use a short vertical
///   micro-shift + fade aligned with the rail axis.
///
/// All mounted layers share a single clock so mid-flight reversals and 3-way
/// interruptions preserve every displayed pose without uncovered strips.
pub(super) struct CompanionMotion {
    selected: CompanionTab,
    tracks: Vec<LayerTrack>,
    started: Option<std::time::Instant>,
    duration: std::time::Duration,
}

impl CompanionMotion {
    pub(super) fn new(selected: CompanionTab) -> Self {
        Self {
            selected,
            tracks: vec![LayerTrack {
                tab: selected,
                from: LayerPose::REST,
                target: LayerPose::REST,
                vertical_dir: 1.,
            }],
            started: None,
            duration: std::time::Duration::ZERO,
        }
    }

    fn is_drill(a: CompanionTab, b: CompanionTab) -> bool {
        matches!(
            (a, b),
            (CompanionTab::Transcript, CompanionTab::Meaning)
                | (CompanionTab::Meaning, CompanionTab::Transcript)
        )
    }

    fn is_visible(pose: LayerPose) -> bool {
        pose.opacity > 0.001 && pose.x_fraction.abs() < 1.
    }

    fn sample(&self, now: std::time::Instant) -> (Vec<(CompanionTab, LayerPose, f32)>, bool) {
        let Some(started) = self.started else {
            return (
                self.tracks
                    .iter()
                    .map(|track| (track.tab, track.target, track.vertical_dir))
                    .collect(),
                false,
            );
        };
        if self.duration.is_zero() {
            return (
                self.tracks
                    .iter()
                    .map(|track| (track.tab, track.target, track.vertical_dir))
                    .collect(),
                false,
            );
        }
        let elapsed = now.saturating_duration_since(started);
        if elapsed >= self.duration {
            return (
                self.tracks
                    .iter()
                    .map(|track| (track.tab, track.target, track.vertical_dir))
                    .collect(),
                false,
            );
        }
        let raw = elapsed.as_secs_f32() / self.duration.as_secs_f32();
        let eased = motion::entering_easing().sample(raw);
        (
            self.tracks
                .iter()
                .map(|track| {
                    (
                        track.tab,
                        track.from.lerp(track.target, eased),
                        track.vertical_dir,
                    )
                })
                .collect(),
            true,
        )
    }

    pub(super) fn frame(
        &mut self,
        selected: CompanionTab,
        now: std::time::Instant,
        settle: bool,
    ) -> CompanionFrame {
        if settle {
            *self = Self::new(selected);
            return CompanionFrame {
                layers: vec![CompanionLayer {
                    tab: selected,
                    x_fraction: 0.,
                    y_px: 0.,
                    reveal: 1.,
                    from_bottom: false,
                }],
                running: false,
            };
        }

        if selected != self.selected {
            let previous = self.selected;
            let (mut current, _) = self.sample(now);
            current.retain(|(tab, pose, _)| *tab == previous || Self::is_visible(*pose));

            if let Some(selected_index) = current.iter().position(|(tab, _, _)| *tab == selected) {
                let selected_pose = current[selected_index].1;
                let mut h_frac = selected_pose.x_fraction.abs().clamp(0., 1.);
                let mut v_frac = (1. - selected_pose.opacity)
                    .max(selected_pose.y_px.abs() / RAIL_SHIFT_PX)
                    .clamp(0., 1.);
                let mut next_tracks = Vec::with_capacity(current.len());
                for (index, (tab, pose, vdir)) in current.into_iter().enumerate() {
                    let target = if index == selected_index {
                        LayerPose::REST
                    } else if Self::is_drill(tab, selected)
                        && pose.y_px.abs() < 0.01
                        && pose.opacity >= 0.999
                        && (selected_pose.x_fraction.abs() > 0.001 || pose.x_fraction.abs() > 0.001)
                    {
                        let exit_x = if pose.x_fraction >= selected_pose.x_fraction {
                            1.
                        } else {
                            -1.
                        };
                        h_frac = h_frac.max((exit_x - pose.x_fraction).abs().clamp(0., 1.));
                        LayerPose {
                            x_fraction: exit_x,
                            y_px: 0.,
                            opacity: 1.,
                        }
                    } else if index > selected_index {
                        v_frac = v_frac.max(pose.opacity.clamp(0., 1.));
                        LayerPose {
                            x_fraction: pose.x_fraction,
                            y_px: RAIL_SHIFT_PX * vdir,
                            opacity: 0.,
                        }
                    } else {
                        pose
                    };
                    next_tracks.push(LayerTrack {
                        tab,
                        from: pose,
                        target,
                        vertical_dir: vdir,
                    });
                }
                let duration = motion::PANEL
                    .mul_f32(h_frac)
                    .max(motion::PANEL_SWITCH.mul_f32(v_frac));
                self.tracks = next_tracks;
                self.duration = duration;
                self.started = (!duration.is_zero()).then_some(now);
            } else if Self::is_drill(previous, selected) {
                let enter_x = if selected == CompanionTab::Meaning {
                    1.
                } else {
                    -1.
                };
                let mut next_tracks: Vec<LayerTrack> = current
                    .into_iter()
                    .map(|(tab, pose, vdir)| {
                        let target = if tab == previous {
                            LayerPose {
                                x_fraction: -enter_x,
                                y_px: pose.y_px,
                                opacity: pose.opacity,
                            }
                        } else {
                            pose
                        };
                        LayerTrack {
                            tab,
                            from: pose,
                            target,
                            vertical_dir: vdir,
                        }
                    })
                    .collect();
                next_tracks.push(LayerTrack {
                    tab: selected,
                    from: LayerPose {
                        x_fraction: enter_x,
                        y_px: 0.,
                        opacity: 1.,
                    },
                    target: LayerPose::REST,
                    vertical_dir: 1.,
                });
                self.tracks = next_tracks;
                self.duration = motion::PANEL;
                self.started = Some(now);
            } else {
                let dir = if selected.rail_order() >= previous.rail_order() {
                    1.
                } else {
                    -1.
                };
                let mut next_tracks: Vec<LayerTrack> = current
                    .into_iter()
                    .map(|(tab, pose, vdir)| LayerTrack {
                        tab,
                        from: pose,
                        target: pose,
                        vertical_dir: vdir,
                    })
                    .collect();
                next_tracks.push(LayerTrack {
                    tab: selected,
                    from: LayerPose {
                        x_fraction: 0.,
                        y_px: RAIL_SHIFT_PX * dir,
                        opacity: 0.,
                    },
                    target: LayerPose::REST,
                    vertical_dir: dir,
                });
                self.tracks = next_tracks;
                self.duration = motion::PANEL_SWITCH;
                self.started = Some(now);
            }
            self.selected = selected;
        }

        let (sampled, running) = self.sample(now);
        if !running {
            *self = Self::new(self.selected);
            return CompanionFrame {
                layers: vec![CompanionLayer {
                    tab: self.selected,
                    x_fraction: 0.,
                    y_px: 0.,
                    reveal: 1.,
                    from_bottom: false,
                }],
                running: false,
            };
        }

        CompanionFrame {
            layers: sampled
                .into_iter()
                .filter(|(tab, pose, _)| *tab == self.selected || Self::is_visible(*pose))
                .map(|(tab, pose, vdir)| CompanionLayer {
                    tab,
                    x_fraction: pose.x_fraction,
                    y_px: pose.y_px,
                    reveal: pose.opacity.clamp(0., 1.),
                    from_bottom: vdir >= 0.,
                })
                .collect(),
            running: true,
        }
    }
}

pub(super) struct BoundCandidate {
    value: VocabularyCandidate,
    cues: Vec<SubtitleSegment>,
    media_signature: String,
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
            self.retained_selection = None;
            self.clear_retained_after_up = false;
            gpui_kit::base::TextSelection::clear(window, cx);
            if self.companion_has_focus(window, cx) {
                self.focus.focus(window, cx);
            }
        }
        self.companion_open = false;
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
                    "vocabulary" => t("語彙・解説", "Vocabulary / explanation").to_owned(),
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
                                    .update(cx, |_, cx| cx.emit(UiEvent::OpenAiJob(id.clone())))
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
        self.candidates.iter().position(|candidate| {
            candidate_matches(
                candidate,
                &self.meaning_cues,
                &term,
                &self.meaning_signature,
            )
        })
    }
    pub(super) fn refresh_meaning_projection(&mut self, cx: &gpui_kit::App) {
        if self.meaning_waiting
            && !self.meaning_stale(cx)
            && (self.meaning_candidate(cx).is_some()
                || self.meaning_cues.iter().any(|saved| {
                    self.segments
                        .iter()
                        .find(|cue| cue.id == saved.id)
                        .is_some_and(|cue| {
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
        let (cues, term) = if let Some((cue, text)) = self.selected_text(window, cx) {
            (vec![cue], Some(text))
        } else {
            let indices = if self.selected.is_empty() {
                self.current_caption(cx).into_iter().collect::<Vec<_>>()
            } else {
                self.selected.iter().copied().collect()
            };
            (
                indices
                    .into_iter()
                    .filter_map(|index| self.segments.get(index).cloned())
                    .collect(),
                None,
            )
        };
        if cues.is_empty() {
            return;
        }
        self.meaning_signature = self.current_media_signature(cx).unwrap_or_default();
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
            !self.segments.iter().any(|current| {
                saved.id == current.id
                    && saved.start_ms == current.start_ms
                    && saved.end_ms == current.end_ms
                    && saved.text == current.text
                    && saved.status == current.status
                    && saved.timing_precision == current.timing_precision
                    && saved.reading == current.reading
            })
        })
    }

    fn meaning_ai(&mut self, kind: super::super::ai::AiKind, cx: &mut Context<Self>) {
        if self.meaning_stale(cx) || self.meaning_cues.is_empty() || self.sources.read(cx).frozen()
        {
            return;
        }
        let cues = self.meaning_cues.clone();
        let focus_term = if kind == super::super::ai::AiKind::Explanation {
            Some(self.meaning_term.clone().unwrap_or_else(|| {
                self.meaning_cues
                    .iter()
                    .map(|cue| cue.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            }))
        } else {
            None
        };
        let intent = super::super::ai::AiIntent {
            media_id: self.media_id.clone(),
            kind,
            start_ms: cues.first().unwrap().start_ms,
            end_ms: cues.last().unwrap().end_ms,
            focus_term,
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
            let cues = self
                .meaning_cues
                .iter()
                .filter_map(|saved| self.segments.iter().find(|cue| cue.id == saved.id).cloned())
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
                self.segments
                    .iter()
                    .find(|cue| cue.id == saved.id)
                    .and_then(|cue| cue.translation.as_deref())
            })
            .collect::<Vec<_>>()
            .join(" ");
        let candidate = self
            .meaning_candidate(cx)
            .map(|index| &self.candidates[index].value);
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
                        && matches!(job.kind.as_str(), "translate" | "vocabulary")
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
        column().id("study-meaning-panel").flex_1().min_h(px(0.)).overflow_y_scroll().p_5().gap_4()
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
            .child(div().text_size(px(TEXT_HEADING)).line_height(gpui_kit::relative(1.55)).child(gpui_kit::base::SelectableText::new("meaning-source", source)))
            .when_some(self.meaning_term.clone(), |body, term| body.child(div().text_size(px(TEXT_SUBHEADING)).font_weight(gpui_kit::FontWeight::SEMIBOLD).pl_3().border_l_2().border_color(cx.theme().primary).text_color(cx.theme().primary).child(term)))
            .child(compact_button("toggle-meaning").self_start().ghost().label(if self.meaning_visible {t("意味を閉じる", "Hide meaning")} else {t("意味を見る", "Show meaning")})
                .on_click(cx.listener(|this, _, _, cx| {this.meaning_visible = !this.meaning_visible; cx.notify();})))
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
            .when(self.meaning_visible, |body| body.child(column().gap_3().text_size(px(15.)).line_height(gpui_kit::relative(1.8))
                .when(!meaning.is_empty(),|body|body.child(div().id("meaning-definition").test_support().role(gpui_kit::Role::Paragraph).aria_label(meaning.clone()).child(meaning)))
                .when(!translation.is_empty(),|body|body.child(div().id("meaning-translation").test_support().role(gpui_kit::Role::Paragraph).aria_label(translation.clone()).child(translation)))
                .when(!explanation.is_empty(),|body|body.child(div().id("meaning-explanation").test_support().role(gpui_kit::Role::Paragraph).aria_label(explanation.clone()).child(explanation)))
                .when(candidate.is_none() && self.meaning_cues.iter().all(|saved|self.segments.iter().find(|cue|cue.id==saved.id).is_none_or(|cue|cue.translation.as_ref().is_none_or(|text|text.is_empty()))), |body|body.child(div().child(t("訳や解説はまだありません。候補に残して意味を入力するか、AIに解説を依頼できます。", "No explanation yet. Save a candidate to add your own meaning, or ask AI to explain it."))))))
            .child(row().flex_wrap().gap_2()
                .child(compact_button("meaning-play-range").icon(IconName::Play).label(t("この区間を再生", "Play this passage")).disabled(playback_disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.play_cues(this.meaning_cues.iter().map(|cue| cue.id.clone()).collect(), cx))))
                .when_some(range, |body, (start,end)| body.child(muted(format!("{}.{:03}–{}.{:03}", timestamp(start), start % 1000, timestamp(end), end % 1000)).font_features(tabular_numbers())))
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
                }))
            .child(row().flex_wrap().gap_2()
                .child(compact_button("ai-explanation").ghost().icon(IconName::Sparkles).label(t("意味を調べる", "Explain this phrase")).disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.meaning_ai(super::super::ai::AiKind::Explanation, cx))))
                .child(compact_button("ai-translate").ghost().icon(IconName::Languages).label(t("翻訳する", "Translate")).disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.meaning_ai(super::super::ai::AiKind::Translation, cx))))
                .child(compact_button("edit-subtitle").ghost().icon(IconName::Pencil).label(t("字幕を編集", "Edit subtitle")).disabled(disabled || self.meaning_cues.len()!=1)
                    .on_click(cx.listener(|this, _, _, cx| this.edit_meaning("subtitle", cx)))))
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .mt_4()
                    .child(
                        button("save-meaning-phrase")
                            .primary()
                            .icon(IconName::BookmarkPlus)
                            .label(t("候補に保存", "Save as candidate"))
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, _, cx| this.edit_meaning("phrase", cx))),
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
            return;
        }
        self.candidates_loading = true;
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let media_id = self.media_id.clone();
        run(
            &backend,
            cx,
            async move {
                let before = commands::synchronization::get_change_checkpoint(&state)?;
                let snapshot = commands::ai::get_app_snapshot(&state)?;
                let media = snapshot
                    .media
                    .iter()
                    .find(|media| media.id == media_id)
                    .ok_or_else(|| {
                        if ja {
                            "元の教材が見つかりません。"
                        } else {
                            "The source media is missing."
                        }
                        .to_string()
                    })?;
                let media_signature = serde_json::to_string(&(
                    &media.path,
                    media.audio_stream_index,
                    &media.learning_language,
                    &media.explanation_language,
                ))
                .map_err(|error| error.to_string())?;
                // Capture source before reading candidates, then require one stable
                // checkpoint. Never bind an earlier candidate to replacement cues.
                let source = commands::subtitles::list_segments(&state, media_id.clone())?;
                let candidates = commands::ai::list_vocabulary_candidates(&state, media_id)?;
                if before != commands::synchronization::get_change_checkpoint(&state)? {
                    return Err(if ja {
                        "元のデータが更新されました。保存する前に候補を更新してください。"
                    } else {
                        "Source data changed; refresh suggestions before saving."
                    }
                    .into());
                }
                candidates
                    .into_iter()
                    .map(|value| {
                        let ids = if value.source_cue_ids.is_empty() {
                            vec![value.segment_id.clone()]
                        } else {
                            value.source_cue_ids.clone()
                        };
                        let cues = ids
                            .iter()
                            .map(|id| {
                                source.iter().find(|cue| &cue.id == id).cloned().ok_or_else(
                                    || {
                                        if ja {
                                            "候補の元になる字幕が見つかりません。候補を更新してください。"
                                        } else {
                                            "Candidate source is missing; refresh suggestions."
                                        }
                                        .to_string()
                                    },
                                )
                            })
                            .collect::<Result<Vec<_>, String>>()?;
                        Ok(BoundCandidate {
                            value,
                            cues,
                            media_signature: media_signature.clone(),
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()
            },
            |this, result, cx| {
                this.candidates_loading = false;
                match result {
                    Ok(candidates) => {
                        this.candidates = candidates;
                        this.candidates_error = None;
                    }
                    Err(error) => {
                        this.candidates.clear();
                        this.candidates_error = Some(error);
                    }
                }
                this.refresh_meaning_projection(cx);
            },
        );
    }

    #[cfg(test)]
    pub(in crate::ui) fn show_suggestion_fixture(
        &mut self,
        value: VocabularyCandidate,
        cues: Vec<SubtitleSegment>,
        cx: &mut Context<Self>,
    ) {
        self.candidates = vec![BoundCandidate {
            value,
            cues,
            media_signature: self.current_media_signature(cx).unwrap(),
        }];
        cx.notify();
    }

    fn prepare_suggestion(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.candidate_busy || self.sources.read(cx).frozen() {
            return;
        }
        let Some(candidate) = self.candidates.get(index) else {
            return;
        };
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let value = candidate.value.clone();
        let cues = candidate.cues.clone();
        let signature = candidate.media_signature.clone();
        self.candidate_busy = true;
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
                this.candidate_busy = false;
                match result {
                    Ok((view, created)) => {
                        this.candidates_error = None;
                        this.candidate_saved(view, created);
                    }
                    Err(error) => this.candidates_error = Some(error),
                }
                cx.notify();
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
                        .child(t("意味・解説", "Meaning")),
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
                        (IconName::Sparkles, t("AI の提案", "AI suggestions"))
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
        let indicator_target = 22. + self.companion_tab.rail_order() as f32 * 58.;
        let settle = resized || !window.is_visible();
        let indicator_top = if settle {
            gpui_kit::base::motion::spring(
                "study-activity-rail-indicator-top",
                indicator_target,
                gpui_kit::base::motion::Spring::new(std::time::Duration::ZERO),
                window,
                cx,
            )
        } else {
            gpui_kit::base::motion::spring(
                "study-activity-rail-indicator-top",
                indicator_target,
                spring_move,
                window,
                cx,
            )
        };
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
                t("AI の提案", "AI suggestions"),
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
        column()
            .id("study-activity-rail")
            .test_support()
            .role(gpui_kit::accesskit::Role::Toolbar)
            .aria_label(t("サイドパネル切替", "Study side panels"))
            .relative()
            .w(px(RAIL_OUTER_WIDTH - 8.))
            .h_full()
            .flex_shrink_0()
            .ml(px(8.))
            .py_2()
            .px(px(4.))
            .gap_1()
            .items_center()
            .rounded(px(12.))
            .border_1()
            .border_color(border)
            .bg(popover)
            .when(indicator_reveal > 0., |rail| {
                rail.child(
                    div()
                        .id("study-activity-rail-indicator")
                        .test_support()
                        .absolute()
                        .left(px(1.))
                        .top(px(indicator_top + 10. * (1. - indicator_reveal)))
                        .w(px(3.))
                        .h(px(20. * indicator_reveal))
                        .rounded_full()
                        .bg(primary)
                        .opacity(indicator_reveal),
                )
            })
            .children(
                items
                    .into_iter()
                    .map(move |(id, tab, icon, label, active, dot)| {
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
                        Toggle::new(id)
                            .pressed(active)
                            .accessibility_id(id)
                            .accessibility_label(label)
                            .relative()
                            .w_full()
                            .h(px(54.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .text_color(if active { primary } else { muted_fg })
                            .hover(move |style| style.bg(secondary).text_color(fg))
                            .styles(move |styles| {
                                styles.pressed(move |style| style.bg(accent).text_color(primary))
                            })
                            .focus_visible(move |style| style.border_1().border_color(ring))
                            .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                            .child(column().gap_1().items_center().child(glyph).child(
                                div().text_size(px(12.)).child(match tab {
                                    CompanionTab::Transcript | CompanionTab::Meaning => {
                                        t("字幕", "Transcript")
                                    }
                                    CompanionTab::Transcription if self.embedded_ai.is_some() => {
                                        t("AI依頼", "AI request")
                                    }
                                    CompanionTab::Transcription => t("文字起こし", "Transcribe"),
                                    CompanionTab::Suggestions => t("AIの提案", "Suggestions"),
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
                            })
                    }),
            )
    }

    pub(super) fn transcription_panel(
        &self,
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
                    .child(div().h(px(4.)).w_full().when(
                        job.request_counts.total > 0 && job.progress > 0.,
                        |slot| {
                            slot.child(
                                Progress::new(format!("transcript-job-meter-{id}"))
                                    .value(pct)
                                    .xsmall()
                                    .accessibility_label(state),
                            )
                        },
                    ))
                    .child(muted(job.created_at.clone()))
                    .child(
                        compact_button(format!("transcript-job-{}", id))
                            .self_start()
                            .label(t("結果・処理を確認", "Review result and activity"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.session
                                    .update(cx, |_, cx| cx.emit(UiEvent::OpenAiJob(id.clone())))
                            })),
                    )
            }))
    }

    pub(super) fn suggestions_panel(
        &self,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t = |ja_text, en_text| if ja { ja_text } else { en_text };
        let playback_disabled = !self.playback_ready(cx) || self.sources.read(cx).frozen();
        column().id("study-suggestions-panel").flex_1().min_h(px(0.)).gap_0()
            .child(row().p_3().gap_2().flex_wrap()
                .child(compact_button("ai-vocabulary").ghost().icon(IconName::Sparkles).label(t("語彙の提案を依頼", "Request suggestions"))
                    .disabled(self.sources.read(cx).frozen()).on_click(cx.listener(|this, _, window, cx| this.request_ai(super::super::ai::AiKind::Vocabulary, window, cx))))
                .child(icon_button("refresh-suggestions", IconName::RefreshCw, t("候補を更新", "Refresh suggestions"))
                    .disabled(self.candidates_loading).on_click(cx.listener(|this, _, _, cx| this.refresh_candidates(cx)))))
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
                    .when(self.candidates.is_empty(), |body| {
                        body.child(
                            Empty::new().p_5().header(
                                EmptyHeader::new()
                                    .media(
                                        EmptyMedia::new()
                                            .with_variant(EmptyMediaVariant::Icon)
                                            .child(Icon::new(IconName::Sparkles)),
                                    )
                                    .title(EmptyTitle::new().text_size(px(16.)).child(
                                        if self.candidates_loading {
                                            t("読み込み中…", "Loading…")
                                        } else {
                                            t("候補はまだありません", "No suggestions yet")
                                        },
                                    ))
                                    .description(EmptyDescription::new().child(t(
                                        "字幕から学びたい言葉やフレーズの候補を作成できます。",
                                        "Request vocabulary and phrase suggestions for these subtitles.",
                                    ))),
                            ),
                        )
                    })
                .children(self.candidates.iter().enumerate().map(|(index, candidate)| {
                    let value = &candidate.value;
                    let cue_ids: Vec<String> =
                        candidate.cues.iter().map(|cue| cue.id.clone()).collect();
                    column().p_5().gap_2().border_b_1().border_color(cx.theme().border)
                        .child(div().text_size(px(20.)).font_weight(gpui_kit::FontWeight::MEDIUM).child(value.term.clone()))
                        .child(div().text_size(px(15.)).child(value.meaning.clone()))
                        .child(div().pl_3().my_2().border_l_2().border_color(cx.theme().border)
                            .child(gpui_kit::base::SelectableText::new(format!("suggestion-example-{}", value.id), value.example.clone())))
                        .when(!value.explanation.is_empty(), |body| body.child(muted(value.explanation.clone())))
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
                                    compact_button(format!("save-suggestion-{}", value.id))
                                        .icon(IconName::BookmarkPlus)
                                        .label(t("候補に保存", "Save as candidate"))
                                        .disabled(self.candidate_busy || self.sources.read(cx).frozen())
                                        .on_click(cx.listener(move |this, _, _, cx| this.prepare_suggestion(index, cx))),
                                ),
                        )
                })))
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
        && candidate.value.term == term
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

#[cfg(test)]
mod companion_motion_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn rail_siblings_shift_vertically_in_rail_direction_and_reverse_without_jump() {
        let start = Instant::now();
        let mut motion = CompanionMotion::new(CompanionTab::Transcript);

        // Down the rail: Transcript (0) -> Tools (3) enters from below (+y).
        let frame0 = motion.frame(CompanionTab::Tools, start, false);
        assert!(frame0.running);
        assert_eq!(frame0.layers.len(), 2);
        assert_eq!(frame0.layers[0].tab, CompanionTab::Transcript);
        assert_eq!(frame0.layers[0].y_px, 0.);
        assert_eq!(frame0.layers[1].tab, CompanionTab::Tools);
        assert_eq!(frame0.layers[1].x_fraction, 0.);
        assert!((frame0.layers[1].y_px - RAIL_SHIFT_PX).abs() < 0.001);
        assert_eq!(frame0.layers[1].reveal, 0.);
        assert!(frame0.layers[1].from_bottom);

        let mid = start + Duration::from_millis(80);
        let before_rev = motion.frame(CompanionTab::Tools, mid, false);
        assert!(before_rev.running);
        assert!(before_rev.layers[1].y_px > 0. && before_rev.layers[1].y_px < RAIL_SHIFT_PX);
        assert!(before_rev.layers[1].reveal > 0. && before_rev.layers[1].reveal < 1.);
        assert!(before_rev.layers[1].from_bottom);

        // Mid-flight reversal back to Transcript keeps exact displayed poses.
        let after_rev = motion.frame(CompanionTab::Transcript, mid, false);
        assert_eq!(after_rev.layers, before_rev.layers);

        let settled = motion.frame(
            CompanionTab::Transcript,
            mid + Duration::from_millis(250),
            false,
        );
        assert!(!settled.running);
        assert_eq!(settled.layers.len(), 1);
        assert_eq!(settled.layers[0].tab, CompanionTab::Transcript);

        // Up the rail: Tools (3) -> Transcription (1) enters from above (-y).
        let mut up = CompanionMotion::new(CompanionTab::Tools);
        let up0 = up.frame(CompanionTab::Transcription, start, false);
        assert_eq!(up0.layers[1].tab, CompanionTab::Transcription);
        assert!((up0.layers[1].y_px + RAIL_SHIFT_PX).abs() < 0.001);
        assert_eq!(up0.layers[1].x_fraction, 0.);
        assert!(!up0.layers[1].from_bottom);
    }

    #[test]
    fn meaning_drill_in_slides_horizontally_and_cross_mode_retargets_keep_poses() {
        let start = Instant::now();
        let mut motion = CompanionMotion::new(CompanionTab::Transcript);

        let drill0 = motion.frame(CompanionTab::Meaning, start, false);
        assert!(drill0.running);
        assert_eq!(drill0.layers[0].tab, CompanionTab::Transcript);
        assert_eq!(drill0.layers[0].x_fraction, 0.);
        assert_eq!(drill0.layers[1].tab, CompanionTab::Meaning);
        assert_eq!(drill0.layers[1].x_fraction, 1.);

        let t1 = start + Duration::from_millis(90);
        let drill_mid = motion.frame(CompanionTab::Meaning, t1, false);
        assert!(drill_mid.layers[0].x_fraction < 0.);
        assert!(drill_mid.layers[1].x_fraction > 0.);
        assert!(
            (drill_mid.layers[1].x_fraction - drill_mid.layers[0].x_fraction - 1.).abs() < 0.001
        );

        // Interrupt horizontal drill-in with vertical rail Tools: both horizontal layers keep exact poses.
        let to_tools = motion.frame(CompanionTab::Tools, t1, false);
        assert_eq!(to_tools.layers[0], drill_mid.layers[0]);
        assert_eq!(to_tools.layers[1], drill_mid.layers[1]);
        assert_eq!(to_tools.layers[2].tab, CompanionTab::Tools);

        // Retarget back to Transcript while Tools is fading in: no duplicate tabs and no pose jump.
        let t2 = t1 + Duration::from_millis(60);
        let before_back = motion.frame(CompanionTab::Tools, t2, false);
        let after_back = motion.frame(CompanionTab::Transcript, t2, false);
        assert_eq!(after_back.layers, before_back.layers);

        // Reduce-motion settle clears motion immediately without replay.
        let settled = motion.frame(
            CompanionTab::Transcript,
            t2 + Duration::from_millis(10),
            true,
        );
        assert!(!settled.running);
        assert_eq!(settled.layers.len(), 1);
        assert_eq!(settled.layers[0].tab, CompanionTab::Transcript);
        assert!(
            !motion
                .frame(
                    CompanionTab::Transcript,
                    t2 + Duration::from_millis(20),
                    false
                )
                .running
        );
    }
}
