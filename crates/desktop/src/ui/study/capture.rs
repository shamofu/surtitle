// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use gpui_kit::component::popover::Popover;
use gpui_kit::{Anchor, AnyElement, WeakEntity};
use surtitle_core::{CaptureResult, EditorDraftVersion, store::subtitle_capture_key};

#[derive(Clone)]
pub(super) struct Target {
    key: String,
    term: String,
    start: u64,
    end: u64,
}

#[derive(Clone, Default)]
pub(super) struct Captures {
    track: Option<u32>,
    saved: Arc<BTreeSet<String>>,
    pending: Option<String>,
    failure: Option<(String, String)>,
    undo: Option<(String, EditorDraftVersion)>,
    open: Option<(SaveStyle, String)>,
    pub(super) footprint: Arc<std::sync::Mutex<Option<crate::player::SurfaceRect>>>,
}

impl Captures {
    pub(super) fn sync(&mut self, media: &str, snapshot: &crate::application::ai::AppSnapshot) {
        self.track = snapshot
            .media
            .iter()
            .find(|m| m.id == media)
            .and_then(|m| m.audio_stream_index);
        let mut saved = BTreeSet::new();
        for item in &snapshot.candidates {
            let draft = &item.draft;
            if draft.media_id == media && !item.stale {
                saved.insert(draft.source_key.clone());
            }
        }
        saved.extend(
            snapshot
                .cards
                .iter()
                .flat_map(|card| &card.examples)
                .filter(|example| example.media_id == media)
                .map(|example| example.capture_key.clone()),
        );
        if self
            .open
            .as_ref()
            .is_some_and(|(_, key)| !saved.contains(key))
        {
            self.close_menu();
        }
        self.saved = Arc::new(saved);
        if let Some((key, reference)) = &self.undo
            && !snapshot.candidates.iter().any(|item| {
                !item.stale
                    && item.draft.source_key == *key
                    && item.draft.id == reference.id
                    && item.draft.version == reference.version
            })
        {
            self.undo = None;
        }
    }

    pub(super) fn target<'a>(
        &self,
        cues: impl IntoIterator<Item = &'a SubtitleSegment>,
        selection: Option<&str>,
    ) -> Option<Target> {
        let cues: Vec<_> = cues.into_iter().collect();
        let first = cues.first()?;
        let term = selection
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                cues.iter()
                    .map(|c| c.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            });
        let ids: Vec<_> = cues.iter().map(|c| c.id.as_str()).collect();
        let mut key = subtitle_capture_key(&first.media_id, self.track, &ids, &term).ok()?;
        if self.track.is_some() && !self.saved.is_empty() && !self.saved.contains(&key) {
            let unresolved = subtitle_capture_key(&first.media_id, None, &ids, &term).ok()?;
            if self.saved.contains(&unresolved) {
                key = unresolved;
            }
        }
        Some(Target {
            key,
            term,
            start: cues.iter().map(|cue| cue.start_ms).min()?,
            end: cues.iter().map(|cue| cue.end_ms).max()?,
        })
    }

    pub(super) fn begin(&mut self, cues: &[SubtitleSegment], term: Option<&str>) -> bool {
        let Some(target) = self.target(cues, term) else {
            return false;
        };
        if self.pending.is_some() || self.saved.contains(&target.key) {
            return false;
        }
        self.failure = None;
        self.pending = Some(target.key);
        true
    }

    pub(super) fn close_menu(&mut self) {
        if self.open.take().is_some() {
            *self.footprint.lock().unwrap() = None;
        }
    }

    pub(super) fn sync_menu(
        &mut self,
        caption: Option<&Target>,
        visible: &[usize],
        list: &gpui_kit::ListState,
    ) {
        let Some((style, key)) = &self.open else {
            return;
        };
        let still_visible = match style {
            SaveStyle::Caption(_) => caption.is_some_and(|current| current.key == *key),
            SaveStyle::Row(index) => visible
                .binary_search(index)
                .ok()
                .and_then(|row| list.bounds_for_item(row))
                .is_some_and(|bounds| list.viewport_bounds().intersects(&bounds)),
            _ => true,
        };
        if !still_visible {
            self.close_menu();
        }
    }

    pub(super) fn menu_open(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn button(
        &self,
        button: Button,
        target: Option<&Target>,
        style: SaveStyle,
        owner: WeakEntity<StudyView>,
        ja: bool,
        disabled: bool,
    ) -> AnyElement {
        let t = move |jp: &'static str, en: &'static str| if ja { jp } else { en };
        let saved = target.filter(|target| self.saved.contains(&target.key));
        let saving = target.is_some_and(|target| self.pending.as_ref() == Some(&target.key));
        let save = match style {
            SaveStyle::Caption(true) => t("候補に残す", "Save candidate"),
            SaveStyle::Meaning | SaveStyle::Suggestion(_) => t("候補に保存", "Save as candidate"),
            _ => t("候補に残す", "Save as candidate"),
        };
        let saved_label = t("保存済み ▾", "Saved ▾");
        let saving_label = t("保存中", "Saving");
        let (icon, label, accessible) = if saved.is_some() {
            (IconName::Check, saved_label, t("保存済み", "Saved"))
        } else if saving {
            (IconName::BookmarkPlus, saving_label, saving_label)
        } else {
            (
                IconName::BookmarkPlus,
                save,
                t("候補に残す", "Save as candidate"),
            )
        };
        let disabled = disabled || self.pending.is_some() || target.is_none();
        let failure = self
            .failure
            .as_ref()
            .filter(|(key, _)| target.is_some_and(|current| current.key == *key));
        let button = button
            .icon(icon)
            .accessibility_label(accessible)
            .when(saved.is_some(), |button| {
                button.tooltip(t("保存した候補の操作", "Saved candidate actions"))
            })
            .when_some(failure, |button, (_, error)| {
                button
                    .icon(IconName::TriangleAlert)
                    .tooltip(error.clone())
                    .accessibility_label(format!("{accessible} · {error}"))
            })
            .disabled(disabled)
            .when(!matches!(style, SaveStyle::Row(_)), |button| {
                button.child(state_label(label, &[save, saving_label, saved_label]))
            });
        let Some(saved) = saved.filter(|_| !disabled) else {
            return button.into_any_element();
        };
        let id = match style {
            SaveStyle::Caption(_) => ("saved-caption", 0),
            SaveStyle::Meaning => ("saved-meaning", 0),
            SaveStyle::Row(i) => ("saved-row", i),
            SaveStyle::Suggestion(i) => ("saved-suggestion", i),
        };
        let menu = (style, saved.key.clone());
        let open = self.open.as_ref() == Some(&menu);
        let opening = owner.clone();
        let keyboard = owner.clone();
        let keyboard_menu = menu.clone();
        let key = saved.key.clone();
        let term = saved.term.clone();
        let time = format!("{}–{}", timestamp(saved.start), timestamp(saved.end));
        let can_undo = self.undo.as_ref().is_some_and(|(k, _)| k == &key);
        let footprint = self.footprint.clone();
        Popover::new(id)
            .anchor(Anchor::BottomRight)
            .open(open)
            .on_open_change(move |open, _, cx| {
                let _ = opening.update(cx, |this, cx| {
                    if *open {
                        this.captures.open = Some(menu.clone());
                    } else if this.captures.open.as_ref() == Some(&menu) {
                        this.captures.close_menu();
                    }
                    cx.notify();
                });
            })
            .trigger(button.aria_expanded(open).on_click(move |event, _, cx| {
                if !matches!(event, gpui_kit::ClickEvent::Mouse(_)) {
                    let _ = keyboard.update(cx, |this, cx| {
                        if open {
                            this.captures.close_menu();
                        } else {
                            this.captures.open = Some(keyboard_menu.clone());
                        }
                        cx.notify();
                    });
                }
            }))
            .content(move |_, _, cx| {
                let notebook = owner.clone();
                let undo = owner.clone();
                let key = key.clone();
                column()
                    .w(px(236.))
                    .gap_1()
                    .child(
                        div()
                            .id("saved-candidate-term")
                            .test_support()
                            .truncate()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(term.clone())
                            .test_text(term.clone()),
                    )
                    .child(
                        div()
                            .id("saved-candidate-time")
                            .test_support()
                            .child(muted(time.clone()))
                            .test_text(time.clone()),
                    )
                    .child(
                        compact_button("open-candidate-notebook")
                            .ghost()
                            .w_full()
                            .label(t("学習ノートを開く (B)", "Open notebook (B)"))
                            .on_click(cx.listener(move |state, _, window, cx| {
                                state.dismiss(window, cx);
                                let _ = notebook.update(cx, |this, cx| {
                                    this.session.update(cx, |session, cx| {
                                        session.navigate(super::super::session::Route::Cards, cx)
                                    })
                                });
                            })),
                    )
                    .when(can_undo, |body| {
                        body.child(
                            compact_button("undo-save-candidate")
                                .w_full()
                                .label(t("取り消す", "Undo"))
                                .on_click(cx.listener(move |state, _, window, cx| {
                                    state.dismiss(window, cx);
                                    let _ = undo.update(cx, |this, cx| this.undo_capture(&key, cx));
                                })),
                        )
                    })
                    .child(popover_occlusion_probe(footprint.clone(), owner.clone()))
            })
            .into_any_element()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveStyle {
    Caption(bool),
    Meaning,
    Row(usize),
    Suggestion(usize),
}

impl StudyView {
    pub(super) fn capture_phrase(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (cues, term) = self.phrase_selection(window, cx);
        self.capture(cues, term, cx);
    }

    pub(super) fn capture(
        &mut self,
        cues: Vec<SubtitleSegment>,
        term: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.sources.read(cx).frozen() || !self.captures.begin(&cues, term.as_deref()) {
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        cx.notify();
        run(
            &backend,
            cx,
            async move {
                tokio::task::spawn_blocking(move || {
                    commands::editor_drafts::capture_candidate(&state, cues, term)
                })
                .await
                .map_err(|error| error.to_string())?
            },
            Self::finish_capture,
        );
    }

    pub(super) fn finish_capture(
        &mut self,
        result: Result<CaptureResult, String>,
        cx: &mut Context<Self>,
    ) {
        let pending = self.captures.pending.take().expect("a save is in progress");
        let key = match result {
            Err(error) => return self.capture_error(pending, error, cx),
            Ok(CaptureResult::AlreadySaved { .. }) => pending,
            Ok(CaptureResult::Candidate { view, created }) => {
                if view.stale {
                    let message = self.session.read(cx).text(
                        "保存済みの候補の字幕が変更されています。学習ノートで出典を確認してください。",
                        "The subtitles for this candidate have changed. Review its source in the notebook.",
                    );
                    return self.capture_error(pending, message.into(), cx);
                }
                let draft = view.draft;
                if created {
                    self.captures.undo = Some((
                        draft.source_key.clone(),
                        EditorDraftVersion {
                            id: draft.id,
                            version: draft.version,
                        },
                    ));
                }
                draft.source_key
            }
        };
        Arc::make_mut(&mut self.captures.saved).insert(key);
        cx.notify();
    }

    fn capture_error(&mut self, key: String, error: String, cx: &mut Context<Self>) {
        self.captures.failure = Some((key, error.clone()));
        self.session.update(cx, |session, cx| {
            session.toast(super::super::toasts::ToastKind::Error, None, error, cx)
        });
        cx.notify();
    }

    fn undo_capture(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() || self.captures.pending.is_some() {
            return;
        }
        let Some((key, reference)) = self.captures.undo.take_if(|(last, _)| last == key) else {
            return;
        };
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.captures.pending = Some(key.clone());
        cx.notify();
        run(
            &backend,
            cx,
            async move {
                tokio::task::spawn_blocking(move || {
                    commands::editor_drafts::delete_editor_draft(&state, reference)
                })
                .await
                .map_err(|error| error.to_string())?
            },
            move |this, result, cx| {
                this.captures.pending = None;
                match result {
                    Ok(()) => {
                        Arc::make_mut(&mut this.captures.saved).remove(&key);
                        this.captures.failure = None;
                    }
                    Err(error) => {
                        this.capture_error(key, error, cx);
                        this.session.update(cx, |session, cx| session.refresh(cx));
                    }
                }
                cx.notify();
            },
        );
    }
}
