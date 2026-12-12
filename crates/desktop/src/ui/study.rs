// SPDX-License-Identifier: GPL-3.0-or-later
use super::keyboard::Slider;
use super::motion;
use super::motion_controls;
use super::source_editors::SourceEditors;
use super::{
    captions::{CaptionIndex, marked, transcript_rows},
    library::timestamp,
    session::{Session, UiEvent, run},
    style::*,
};
use crate::{application::changes::ChangeDomain, commands, player::Bounds};
use gpui_kit::Focusable;
use gpui_kit::assets::IconName;
use gpui_kit::base::{Disableable, TestSupportExt, TestTextExt};
use gpui_kit::component::{
    ActiveTheme, Icon, InteractiveElementExt as _, Sizable,
    alert::Alert,
    button::ButtonVariants,
    checkbox::Checkbox,
    empty::{
        Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant,
        EmptyTitle,
    },
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    progress::Progress,
    resizable::{HandleEdge, resize_handle},
    scroll::ScrollableElement as _,
    slider::{SliderEvent, SliderState, SliderValue},
};
use gpui_kit::{
    AppContext, Axis, Context, DragMoveEvent, Entity, FocusHandle, ListOffset, Subscription,
    Window, canvas, div, prelude::*, px, rgb,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use surtitle_core::SubtitleSegment;

mod controls;
mod panels;
pub(super) use controls::popover_occlusion_probe;
use controls::{PendingControl, WheelSteps};
use panels::{BoundCandidate, CompanionTab};

const RAIL_OUTER_WIDTH: f32 = 100.;
const COMPACT_RAIL_OUTER_WIDTH: f32 = 76.;
const WIDE_STUDY_WIDTH: f32 = 1400.;
const SHORT_STUDY_HEIGHT: f32 = 600.;
const COMPANION_MIN_WIDTH: f32 = 280.;
const COMPANION_MAX_WIDTH: f32 = 560.;
const FULL_FOLLOW_LABEL_WIDTH: f32 = 360.;

#[derive(Clone)]
struct CompanionResize;

struct CompanionResizeDrag;
impl gpui_kit::Render for CompanionResizeDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::Empty
    }
}

/// Bring a control row into the short Watch viewport when its first keyboard
/// or accessibility focus arrives. Mouse-wheel scrolling remains independent.
pub(super) fn reveal_focused_controls<
    T: gpui_kit::InteractiveElement + gpui_kit::ParentElement + gpui_kit::Styled,
>(
    row: T,
    id: &'static str,
    scroll: &gpui_kit::ScrollHandle,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> T {
    use std::{cell::RefCell, rc::Rc};
    let state = window.use_keyed_state(id, cx, |_, cx| {
        (
            cx.focus_handle(),
            Rc::new(RefCell::new(None::<gpui_kit::FocusHandle>)),
        )
    });
    let (focus, previous) = state.read(cx).clone();
    let scroll = scroll.clone();
    row.track_focus(&focus).relative().child(
        canvas(
            move |rect, window, cx| {
                let current = window
                    .focused(cx)
                    .filter(|_| focus.contains_focused(window, cx));
                if previous.replace(current.clone()) == current || current.is_none() {
                    return;
                }
                let viewport = scroll.bounds();
                let delta = if rect.top() < viewport.top() {
                    viewport.top() - rect.top()
                } else if rect.bottom() > viewport.bottom() {
                    viewport.bottom() - rect.bottom()
                } else {
                    return;
                };
                let mut offset = scroll.offset();
                offset.y += delta;
                scroll.set_offset(offset);
                window.request_animation_frame();
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
    )
}

#[derive(Clone)]
struct CueFocus {
    row: FocusHandle,
    selection: FocusHandle,
}

pub(crate) struct StudyView {
    #[cfg(windows)]
    video_view: Option<gpui_kit::NativeView>,
    pub media_id: String,
    session: Entity<Session>,
    sources: Entity<SourceEditors>,
    editors: Entity<super::editors::EditorRegistry>,
    segments: Arc<Vec<SubtitleSegment>>,
    cue_indices: BTreeMap<String, usize>,
    cue_focus: Arc<Vec<CueFocus>>,
    captions: CaptionIndex,
    selected: Arc<BTreeSet<usize>>,
    selection_anchor: Option<usize>,
    escape_had_preedit: bool,
    show_translation: bool,
    loading: bool,
    reload: bool,
    pub(crate) error: Option<String>,
    seek: Entity<SliderState>,
    seek_target: Option<u64>,
    seek_control: PendingControl,
    volume: Entity<SliderState>,
    volume_control: PendingControl,
    last_nonzero_volume: f64,
    video_wheel: WheelSteps,
    volume_wheel: WheelSteps,
    rate: Entity<SliderState>,
    focus: gpui_kit::FocusHandle,
    companion_header_focus: gpui_kit::FocusHandle,
    companion_focus: [gpui_kit::FocusHandle; 5],
    companion_visible: bool,
    narrow_reading: bool,
    watch_scroll: gpui_kit::ScrollHandle,
    caption_reading_scroll: gpui_kit::ScrollHandle,
    caption_translation_scroll: gpui_kit::ScrollHandle,
    caption_reading_source: Option<String>,
    pub(super) companion_custom_width: Option<f32>,
    looping: Option<(u64, u64)>,
    selection_source: Option<String>,
    retained_selection: Option<(String, String)>,
    clear_retained_after_up: bool,
    follow: bool,
    last_caption: Option<usize>,
    list: gpui_kit::ListState,
    #[cfg(test)]
    rendered_rows: std::rc::Rc<std::cell::Cell<usize>>,
    rebind_request: Option<String>,
    search: Entity<InputState>,
    marked_only: bool,
    visible: Arc<Vec<usize>>,
    segments_loaded: bool,
    applied_scroll_target: Option<super::session::StudyTarget>,
    load_succeeded: bool,
    capturing: bool,
    captured: Option<surtitle_core::EditorDraftVersion>,
    already_captured: bool,
    embedded_ai: Option<Entity<super::ai::AiView>>,
    extracting_subtitles: bool,
    embedded_tracks: Option<(String, Vec<crate::application::media_tools::MediaStream>)>,
    load_error: Option<String>,
    dismissed_player_error: Option<String>,
    has_marked: bool,
    loop_source: Option<Vec<SubtitleSegment>>,
    loop_revision: u64,
    empty_issues: Vec<surtitle_core::TranscriptIssueRecord>,
    companion_open: bool,
    activity_visible: bool,
    companion_tab: CompanionTab,
    companion_tab_generation: u64,
    viewport_size: Option<gpui_kit::Size<gpui_kit::Pixels>>,
    candidates: Vec<BoundCandidate>,
    candidates_loading: bool,
    candidates_error: Option<String>,
    candidate_busy: bool,
    rate_footprint: Arc<std::sync::Mutex<Option<crate::player::SurfaceRect>>>,
    settings_footprint: Arc<std::sync::Mutex<Option<crate::player::SurfaceRect>>>,
    shortcuts_footprint: Arc<std::sync::Mutex<Option<crate::player::SurfaceRect>>>,
    notifications_footprint: Arc<std::sync::Mutex<Option<crate::player::SurfaceRect>>>,
    rate_open: bool,
    rate_open_generation: u64,
    settings_open: bool,
    settings_open_generation: u64,
    shortcuts_open: bool,
    shortcuts_open_generation: u64,
    meaning_cues: Vec<SubtitleSegment>,
    meaning_term: Option<String>,
    meaning_resume: u64,
    meaning_visible: bool,
    meaning_signature: String,
    meaning_waiting: bool,
    _subscriptions: Vec<Subscription>,
}

impl StudyView {
    pub fn new(
        media_id: String,
        session: Entity<Session>,
        editors: Entity<super::editors::EditorRegistry>,
        sources: Entity<SourceEditors>,
        notifications: &Entity<super::toasts::Notifications>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let memo = session
            .read(cx)
            .study_memo
            .as_ref()
            .filter(|memo| memo.media_id == media_id)
            .cloned();
        let search_placeholder = session.read(cx).text("字幕を検索", "Search subtitles");
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(search_placeholder));
        if let Some(memo) = &memo
            && !memo.search.is_empty()
        {
            let initial_search = memo.search.clone();
            search.update(cx, |search, cx| {
                search.set_value(initial_search, window, cx)
            });
        }
        let search_events = cx.subscribe_in(
            &search,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.follow = false;
                    this.filter_from_user(window, cx);
                }
            },
        );
        let seek = cx.new(|_| SliderState::new().min(0.).max(10000.).step(1.));
        let volume = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(80.)
        });
        let rate = cx.new(|_| {
            SliderState::new()
                .min(0.25)
                .max(3.)
                .step(0.05)
                .default_value(1.)
        });
        let seek_events = cx.subscribe(&seek, |this, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(SliderValue::Single(fraction)) = event {
                let duration = this.session.read(cx).player.duration_ms;
                if duration > 0 {
                    let position = (duration as f64 * f64::from(*fraction) / 10000.) as u64;
                    this.seek_target = Some(position);
                    this.control("seek", Some(position as f64), cx);
                }
            }
        });
        let volume_events = cx.subscribe(&volume, |this, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(SliderValue::Single(value)) = event {
                let value = f64::from(*value);
                if value > 0. {
                    this.last_nonzero_volume = value;
                }
                this.control("volume", Some(value), cx);
            }
        });
        let rate_events = cx.subscribe(&rate, |this, _, event: &SliderEvent, cx| {
            if let SliderEvent::Change(SliderValue::Single(value)) = event {
                // Slider values are f32; send exact 0.05 increments to playback.
                this.control("rate", Some((f64::from(*value) * 20.).round() / 20.), cx);
                cx.notify();
            }
        });
        let notifications_changed = cx.observe(notifications, |_, _, cx| cx.notify());
        let changes =
            cx.subscribe_in(
                &session,
                window,
                |this, _, event: &UiEvent, window, cx| match event {
                    UiEvent::Changed(change)
                        if matches!(
                            change.domain,
                            ChangeDomain::Subtitles | ChangeDomain::Restore
                        ) && change
                            .entity_id
                            .as_ref()
                            .is_none_or(|id| id == &this.media_id) =>
                    {
                        this.refresh(cx);
                        this.refresh_candidates(cx);
                    }
                    UiEvent::Playback => {
                        if !this.load_succeeded
                            || this.session.read(cx).player.media_id.as_deref()
                                != Some(this.media_id.as_str())
                        {
                            cx.notify();
                            return;
                        }
                        let state = &this.session.read(cx).player;
                        let position = state.position_ms;
                        let duration = state.duration_ms;
                        let volume = this.volume_control.target.unwrap_or(state.volume);
                        if volume > 0. {
                            this.last_nonzero_volume = volume;
                        }
                        let rate = state.rate;
                        if this
                            .seek_target
                            .is_some_and(|target| position.abs_diff(target) < 300)
                            || state.error.is_some()
                        {
                            this.seek_target = None;
                        }
                        if this.seek_target.is_none() && duration > 0 {
                            this.seek.update(cx, |slider, cx| {
                                slider.set_value(
                                    (position as f64 / duration as f64 * 10000.) as f32,
                                    window,
                                    cx,
                                )
                            });
                        }
                        this.volume
                            .update(cx, |slider, cx| slider.set_value(volume as f32, window, cx));
                        this.rate
                            .update(cx, |slider, cx| slider.set_value(rate as f32, window, cx));
                        this.apply_pending_study_target(Some(window), cx);
                        let current = this.current_caption(cx);
                        if this.follow
                            && this.seek_target.is_none()
                            && this.session.read(cx).pending_study_target.is_none()
                            && current != this.last_caption
                            && let Some(index) =
                                current.and_then(|index| this.visible.binary_search(&index).ok())
                        {
                            this.list.scroll_to_reveal_item(index);
                        }
                        this.last_caption = current;
                        cx.notify();
                    }
                    UiEvent::Navigate(super::session::Route::Study(id)) if id == &this.media_id => {
                        this.apply_pending_study_target(Some(window), cx);
                    }
                    UiEvent::SurfaceClick => {
                        this.surface_click(window, cx);
                    }
                    UiEvent::CloseStudyAi if this.embedded_ai.is_some() => {
                        let was_visible = this.ai_visible();
                        this.embedded_ai = None;
                        if was_visible {
                            this.select_companion(CompanionTab::Transcript, window, cx);
                        } else {
                            cx.notify();
                        }
                    }
                    UiEvent::Snapshot => {
                        let placeholder =
                            this.session.read(cx).text("字幕を検索", "Search subtitles");
                        this.search.update(cx, |search, cx| {
                            search.set_placeholder(placeholder, window, cx)
                        });
                        cx.notify();
                    }
                    UiEvent::Changed(change) if change.domain == ChangeDomain::Review => {
                        this.refresh_candidates(cx);
                    }
                    _ => {}
                },
            );
        let services = session.read(cx).backend.state.clone();
        cx.on_release(move |_, _| {
            let _ = services.hide_player_surface();
        })
        .detach();
        #[cfg(windows)]
        // SAFETY: Study runs on the GPUI Windows backend or GPUI's stock test window.
        let (video_view, video_error) =
            match unsafe { gpui_windows::composition_video_view(window, cx) } {
                Ok(view) => (Some(view), None),
                Err(error) => (None, Some(error.to_string())),
            };
        let mut this = Self {
            #[cfg(windows)]
            video_view,
            media_id,
            session,
            sources,
            editors,
            segments: Arc::new(vec![]),
            cue_indices: BTreeMap::new(),
            cue_focus: Arc::new(vec![]),
            captions: CaptionIndex::new(&[]),
            selected: Arc::default(),
            selection_anchor: None,
            escape_had_preedit: false,
            show_translation: memo.as_ref().is_some_and(|memo| memo.show_translation),
            loading: false,
            reload: false,
            #[cfg(windows)]
            error: video_error,
            #[cfg(not(windows))]
            error: None,
            seek,
            seek_target: None,
            seek_control: Default::default(),
            volume,
            volume_control: Default::default(),
            last_nonzero_volume: 80.,
            video_wheel: Default::default(),
            volume_wheel: Default::default(),
            rate,
            focus,
            companion_header_focus: cx.focus_handle(),
            companion_focus: std::array::from_fn(|_| cx.focus_handle()),
            companion_visible: memo.as_ref().is_none_or(|memo| memo.companion_open),
            companion_custom_width: memo
                .as_ref()
                .and_then(|memo| memo.companion_width)
                .map(|width| width as f32),
            looping: None,
            selection_source: None,
            retained_selection: None,
            clear_retained_after_up: false,
            follow: memo.as_ref().is_none_or(|memo| memo.follow),
            last_caption: None,
            list: gpui_kit::ListState::new(0, gpui_kit::ListAlignment::Top, px(600.)),
            #[cfg(test)]
            rendered_rows: Default::default(),
            rebind_request: None,
            search,
            marked_only: memo.as_ref().is_some_and(|memo| memo.marked_only),
            visible: Arc::new(vec![]),
            segments_loaded: false,
            applied_scroll_target: None,
            load_succeeded: false,
            capturing: false,
            captured: None,
            already_captured: false,
            embedded_ai: None,
            extracting_subtitles: false,
            embedded_tracks: None,
            load_error: None,
            dismissed_player_error: None,
            has_marked: false,
            loop_source: None,
            loop_revision: 0,
            empty_issues: vec![],
            activity_visible: false,
            companion_open: memo
                .as_ref()
                .map_or(window.viewport_size().width >= px(980.), |memo| {
                    memo.companion_open
                }),
            narrow_reading: false,
            watch_scroll: Default::default(),
            caption_reading_scroll: Default::default(),
            caption_translation_scroll: Default::default(),
            caption_reading_source: None,
            companion_tab: CompanionTab::Transcript,
            companion_tab_generation: 0,
            viewport_size: None,
            candidates: vec![],
            candidates_loading: false,
            candidates_error: None,
            candidate_busy: false,
            rate_footprint: Default::default(),
            settings_footprint: Default::default(),
            shortcuts_footprint: Default::default(),
            notifications_footprint: notifications.read(cx).footprint.clone(),
            rate_open: false,
            rate_open_generation: 0,
            settings_open: false,
            settings_open_generation: 0,
            shortcuts_open: false,
            shortcuts_open_generation: 0,
            meaning_cues: vec![],
            meaning_term: None,
            meaning_resume: 0,
            meaning_visible: true,
            meaning_signature: String::new(),
            meaning_waiting: false,
            _subscriptions: vec![
                notifications_changed,
                seek_events,
                volume_events,
                rate_events,
                changes,
                search_events,
            ],
        };
        this.load_media(cx);
        this.refresh(cx);
        this.refresh_candidates(cx);
        this
    }
    fn load_media(&mut self, cx: &mut Context<Self>) {
        self.seek_control.reset();
        self.volume_control.reset();
        self.seek_target = None;
        self.load_succeeded = false;
        self.load_error = None;
        self.dismissed_player_error = None;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let host = backend.host.clone();
        let media = self.media_id.clone();
        let task = commands::playback::load_media(host, &state, media);
        run(&backend, cx, task, |this, result, cx| {
            this.load_succeeded = result.is_ok();
            this.load_error = result.err();
            this.apply_pending_study_target(None, cx);
        });
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            self.reload = true;
            return;
        }
        self.loading = true;
        self.reload = false;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let media = self.media_id.clone();
        run(
            &backend,
            cx,
            async move {
                let segments = commands::subtitles::list_segments(&state, media.clone())?;
                let issues = commands::ai::list_transcript_issues(&state, media)?;
                Ok((segments, issues))
            },
            |this, result, cx| {
                this.loading = false;
                match result {
                    Ok((segments, issues)) => {
                        this.empty_issues = issues
                            .into_iter()
                            .filter(|issue| {
                                issue.active
                                    && !segments.iter().any(|cue| {
                                        cue.start_ms < issue.end_ms && cue.end_ms > issue.start_ms
                                    })
                            })
                            .collect();
                        if this.loop_source.as_ref().is_some_and(|source| {
                            source.iter().any(|old| {
                                !segments.iter().any(|new| {
                                    old.id == new.id
                                        && old.start_ms == new.start_ms
                                        && old.end_ms == new.end_ms
                                        && old.text == new.text
                                        && old.status == new.status
                                        && old.timing_precision == new.timing_precision
                                        && old.reading == new.reading
                                })
                            })
                        }) {
                            this.set_loop(None, cx);
                        }
                        this.replace_transcript(segments, cx);
                        this.segments_loaded = true;
                        this.refresh_meaning_projection(cx);
                        this.apply_pending_study_target(None, cx);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
                if this.reload {
                    this.refresh(cx);
                }
            },
        );
    }
    fn playback_ready(&self, cx: &gpui_kit::App) -> bool {
        let player = &self.session.read(cx).player;
        self.load_succeeded
            && player.ready
            && player.media_id.as_deref() == Some(self.media_id.as_str())
    }

    pub(super) fn show_ai(
        &mut self,
        ai: Entity<super::ai::AiView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ai.read(cx).panel_media(cx).as_deref() == Some(self.media_id.as_str()) {
            if window.is_fullscreen() {
                self.control("fullscreen", Some(0.), cx);
            }
            self.select_companion(CompanionTab::Transcription, window, cx);
            self.embedded_ai = Some(ai);
            cx.notify();
        }
    }

    pub(super) fn ai_visible(&self) -> bool {
        self.embedded_ai.is_some()
            && self.companion_open
            && self.companion_tab == CompanionTab::Transcription
            && !self.activity_visible
    }
    #[cfg(test)]
    pub(super) fn mark_load_succeeded_for_test(&mut self, cx: &mut Context<Self>) {
        self.load_succeeded = true;
        cx.notify();
    }

    #[cfg(test)]
    pub(super) fn settings_footprint_for_test(&self) -> Option<crate::player::SurfaceRect> {
        self.settings_footprint.lock().unwrap().clone()
    }

    #[cfg(test)]
    pub(super) fn transcript_list_for_test(&self) -> (&gpui_kit::ListState, usize) {
        (&self.list, self.rendered_rows.get())
    }

    fn cue_by_id(&self, id: &str) -> Option<&SubtitleSegment> {
        self.cue_indices.get(id).map(|index| &self.segments[*index])
    }

    fn replace_transcript(&mut self, segments: Vec<SubtitleSegment>, cx: &mut Context<Self>) {
        let cue_indices: BTreeMap<_, _> = segments
            .iter()
            .enumerate()
            .map(|(index, cue)| (cue.id.clone(), index))
            .collect();
        let remap = |old: usize| cue_indices.get(&self.segments[old].id).copied();
        self.selected = Arc::new(
            self.selected
                .iter()
                .filter_map(|index| remap(*index))
                .collect(),
        );
        self.selection_anchor = self.selection_anchor.and_then(remap);

        let top = self.list.logical_scroll_top();
        let next = transcript_rows(
            &segments,
            self.search.read(cx).value().as_ref(),
            self.marked_only,
        );
        let anchor = self
            .visible
            .iter()
            .enumerate()
            .skip(top.item_ix)
            .chain(self.visible.iter().enumerate().take(top.item_ix).rev())
            .find_map(|(old_row, source)| {
                let item_ix = next.binary_search(&remap(*source)?).ok()?;
                Some(ListOffset {
                    item_ix,
                    offset_in_item: if old_row == top.item_ix {
                        top.offset_in_item
                    } else {
                        px(0.)
                    },
                })
            });

        self.cue_focus = Arc::new(
            segments
                .iter()
                .map(|cue| {
                    self.cue_indices.get(&cue.id).map_or_else(
                        || CueFocus {
                            row: cx.focus_handle(),
                            selection: cx.focus_handle(),
                        },
                        |index| self.cue_focus[*index].clone(),
                    )
                })
                .collect(),
        );
        self.captions = CaptionIndex::new(&segments);
        self.has_marked = segments.iter().any(marked);
        self.segments = Arc::new(segments);
        self.cue_indices = cue_indices;
        self.set_visible_rows(next, anchor);
    }

    fn projected_rows(&self, cx: &gpui_kit::App) -> Vec<usize> {
        transcript_rows(
            &self.segments,
            self.search.read(cx).value().as_ref(),
            self.marked_only,
        )
    }

    fn set_visible_rows(&mut self, next: Vec<usize>, anchor: Option<ListOffset>) {
        self.list.splice_focusable(
            0..self.list.item_count(),
            next.iter()
                .map(|index| Some(self.cue_focus[*index].row.clone())),
        );
        self.visible = Arc::new(next);
        self.list.scroll_to(anchor.unwrap_or_default());
    }

    fn filter(&mut self, cx: &mut Context<Self>) {
        let next = self.projected_rows(cx);
        if next != *self.visible {
            self.set_visible_rows(next, None);
        }
        cx.notify();
    }
    fn filter_from_user(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.follow = false;
        let next = self.projected_rows(cx);
        if next != *self.visible {
            let top = self.list.logical_scroll_top();
            let anchor = self
                .visible
                .get(top.item_ix)
                .filter(|_| !next.is_empty())
                .map(|source| {
                    // The projection is sorted by source index. Fall forward to the
                    // next matching cue, or backward if it is the last match.
                    let (item_ix, offset_in_item) = match next.binary_search(source) {
                        Ok(index) => (index, top.offset_in_item),
                        Err(index) => (index.min(next.len() - 1), px(0.)),
                    };
                    ListOffset {
                        item_ix,
                        offset_in_item,
                    }
                });
            self.set_visible_rows(next, anchor);
        }
        self.save_study_memo(cx);
        cx.notify();
    }

    fn move_cue_focus(
        &mut self,
        row: usize,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let last = self.visible.len().saturating_sub(1);
        let target = match key {
            "up" => row.saturating_sub(1),
            "down" => (row + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        let Some(&index) = self.visible.get(target) else {
            return;
        };
        if matches!(key, "home" | "end") || self.list.bounds_for_item(target).is_none() {
            self.list.scroll_to(ListOffset {
                item_ix: target,
                offset_in_item: px(0.),
            });
        } else {
            self.list.scroll_to_reveal_item(target);
        }
        self.cue_focus[index].selection.focus(window, cx);
        self.follow = false;
        self.save_study_memo(cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn follow_playback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.current_caption(cx) {
            if self.visible.binary_search(&index).is_err() {
                self.marked_only = false;
                self.search
                    .update(cx, |search, cx| search.set_value("", window, cx));
                self.filter(cx);
            }
            if let Ok(row) = self.visible.binary_search(&index) {
                self.list.scroll_to(gpui_kit::ListOffset {
                    item_ix: row,
                    offset_in_item: px(0.),
                });
            }
        }
        self.follow = true;
        self.save_study_memo(cx);
        cx.notify();
    }
    fn save_study_memo(&self, cx: &mut Context<Self>) {
        let memo = super::session::StudyUiMemo {
            media_id: self.media_id.clone(),
            companion_open: self.companion_open,
            companion_width: self.companion_custom_width.map(|w| w.round() as u32),
            search: self.search.read(cx).value().to_string(),
            marked_only: self.marked_only,
            show_translation: self.show_translation,
            follow: self.follow,
        };
        self.session.update(cx, |session, _| {
            session.study_memo = Some(memo);
        });
    }
    fn apply_pending_study_target(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(target) = self.session.read(cx).pending_study_target.clone() else {
            self.applied_scroll_target = None;
            return;
        };
        if target.media_id != self.media_id || !self.segments_loaded {
            return;
        }
        let cue_index = target
            .cue_id
            .as_ref()
            .and_then(|id| self.cue_indices.get(id).copied())
            .or_else(|| {
                target.position_ms.and_then(|pos| {
                    let frame = self.captions.at(pos);
                    frame.active.or(frame.next).or(frame.previous)
                })
            });
        let seek_ms = target
            .cue_id
            .as_ref()
            .and_then(|id| self.cue_by_id(id))
            .map(|cue| cue.start_ms)
            .or(target.position_ms);
        if self.applied_scroll_target.as_ref() != Some(&target) {
            if let Some(index) = cue_index {
                if self.visible.binary_search(&index).is_err() {
                    if let Some(window) = window {
                        self.marked_only = false;
                        self.search
                            .update(cx, |search, cx| search.set_value("", window, cx));
                        self.filter(cx);
                        self.save_study_memo(cx);
                    } else {
                        cx.notify();
                        return;
                    }
                }
                if let Ok(row) = self.visible.binary_search(&index) {
                    self.list.scroll_to(gpui_kit::ListOffset {
                        item_ix: row,
                        offset_in_item: px(0.),
                    });
                }
            }
            self.applied_scroll_target = Some(target.clone());
        }
        if self.playback_ready(cx) {
            if let Some(ms) = seek_ms {
                self.control("seek", Some(ms as f64), cx);
            }
            self.session
                .update(cx, |session, _| session.pending_study_target = None);
            self.applied_scroll_target = None;
        } else if self.load_error.is_some() {
            self.session
                .update(cx, |session, _| session.pending_study_target = None);
            self.applied_scroll_target = None;
        }
    }
    fn restore_surface_focus_on_mouse(
        &self,
        event: &gpui_kit::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, gpui_kit::ClickEvent::Mouse(_)) {
            self.focus.focus(window, cx);
        }
    }
    fn surface_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Both native notifications and GPUI pointer routing leave an editor
        // before returning playback shortcuts to the Study surface. `control`
        // preserves the current media-readiness and frozen-source guards.
        self.focus.focus(window, cx);
        self.control("toggle-pause", None, cx);
    }
    fn control(&mut self, action: &str, value: Option<f64>, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() || (action != "fullscreen" && !self.playback_ready(cx)) {
            return;
        }
        let value = if action == "seek" {
            value.map(|value| value.clamp(0., self.session.read(cx).player.duration_ms as f64))
        } else {
            value
        };
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let host = backend.host.clone();
        let media = self.media_id.clone();
        let request = crate::player::Control {
            action: action.into(),
            value,
            start_ms: None,
            end_ms: None,
            bounds: None,
            track_kind: None,
        };
        if request.action == "fullscreen" {
            run(
                &backend,
                cx,
                async move { commands::playback::player_control(host, &state, request).await },
                |this, result, _| this.error = result.err(),
            );
            return;
        }
        let task = commands::playback::player_control_for_media(host, &state, media, request);
        let clears_loop = action == "seek";
        if clears_loop {
            self.loop_revision += 1;
            self.loop_source = None;
            self.looping = None;
        }
        if let Some(value) = value {
            if action == "seek" {
                self.seek_target = Some(value as u64);
                self.seek_control.enqueue(value, Box::pin(task));
                self.start_pending_control("seek", cx);
                cx.notify();
                return;
            }
            if action == "volume" {
                self.volume_control.enqueue(value, Box::pin(task));
                self.start_pending_control("volume", cx);
                cx.notify();
                return;
            }
        }
        run(&backend, cx, task, move |this, result, _| {
            if result.is_ok() && clears_loop {
                this.looping = None;
                this.loop_source = None;
            }
            this.error = result.err()
        });
    }
    fn loop_selection(&mut self, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() || !self.playback_ready(cx) {
            return;
        }
        let range = if self.looping.is_some() {
            None
        } else {
            let current = self
                .captions
                .at(self.session.read(cx).player.position_ms)
                .active;
            let selected: Vec<_> = if self.selected.is_empty() {
                current.into_iter().collect()
            } else {
                self.selected.iter().copied().collect()
            };
            let cues: Vec<_> = selected
                .into_iter()
                .filter_map(|index| self.segments.get(index))
                .filter(|cue| cue.end_ms > cue.start_ms)
                .collect();
            let Some(start) = cues.iter().map(|cue| cue.start_ms).min() else {
                let message = self.session.read(cx).text(
                    "繰り返す字幕を選んでください。",
                    "Select subtitles to loop.",
                );
                self.error = Some(message.into());
                cx.notify();
                return;
            };
            self.loop_source = Some(cues.iter().map(|cue| (*cue).clone()).collect());
            if let [cue] = cues.as_slice() {
                let [from, to] = cue.listen_range();
                Some((from, to))
            } else {
                Some((start, cues.iter().map(|cue| cue.end_ms).max().unwrap()))
            }
        };
        self.set_loop(range, cx);
    }
    pub(super) fn set_activity_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.activity_visible = visible;
        cx.notify();
    }

    fn set_loop(&mut self, range: Option<(u64, u64)>, cx: &mut Context<Self>) {
        self.loop_revision += 1;
        let revision = self.loop_revision;
        if range.is_none() {
            self.loop_source = None;
            self.looping = None;
        }
        let request = crate::player::Control {
            action: "source-loop".into(),
            value: None,
            start_ms: range.map(|range| range.0),
            end_ms: range.map(|range| range.1),
            bounds: None,
            track_kind: None,
        };
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let host = backend.host.clone();
        let media = self.media_id.clone();
        let task = commands::playback::player_control_for_media(host, &state, media, request);
        self.queue_position_control(
            task,
            move |this, result, _| {
                if this.loop_revision != revision {
                    return;
                }
                match result {
                    Ok(()) => this.looping = range,
                    Err(error) => {
                        this.loop_source = None;
                        this.error = Some(error);
                    }
                }
            },
            cx,
        );
    }
    fn play_cues(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() || !self.playback_ready(cx) {
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        self.loop_revision += 1;
        self.loop_source = None;
        self.looping = None;
        let state = backend.state.clone();
        let host = backend.host.clone();
        let media = self.media_id.clone();
        let task = commands::playback::play_source_range(host, &state, media, ids);
        self.queue_position_control(
            task,
            |this, result, _| {
                if result.is_ok() {
                    this.looping = None;
                    this.loop_source = None;
                }
                this.error = result.err();
            },
            cx,
        );
    }
    fn import_subtitles(&mut self, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() {
            return;
        }
        if !self.segments.is_empty() {
            let id = self.media_id.clone();
            self.session
                .update(cx, |session, cx| session.manage_media(id, cx));
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let media = self.media_id.clone();
        // Native use case rejects replacement until the user has explicitly confirmed it.
        run(
            &backend,
            cx,
            async move { commands::subtitles::import_subtitles(&state, media, Some(false)).await },
            |this, result, cx| match result {
                Ok(true) => this.refresh(cx),
                Ok(false) => {}
                Err(error) => this.error = Some(error),
            },
        );
    }
    fn choose_embedded(&mut self, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() || self.extracting_subtitles || !self.segments.is_empty()
        {
            return;
        }
        let Some(signature) = self.current_media_signature(cx) else {
            return;
        };
        self.extracting_subtitles = true;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let media = self.media_id.clone();
        run(
            &backend,
            cx,
            async move { commands::media_tools::list_media_streams(&state, media, None).await },
            move |this, result, cx| {
                this.extracting_subtitles = false;
                if this.current_media_signature(cx).as_ref() != Some(&signature) {
                    return;
                }
                match result {
                    Ok(streams) => {
                        let tracks: Vec<_> = streams
                            .into_iter()
                            .filter(|track| track.kind == "subtitle" && track.supported_text)
                            .collect();
                        let single = (tracks.len() == 1).then(|| tracks[0].index);
                        this.embedded_tracks = Some((signature, tracks));
                        if let Some(index) = single {
                            this.import_embedded(index, cx);
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }

    fn import_embedded(&mut self, index: u32, cx: &mut Context<Self>) {
        if self.extracting_subtitles || !self.segments.is_empty() || self.sources.read(cx).frozen()
        {
            return;
        }
        let Some((signature, tracks)) = &self.embedded_tracks else {
            return;
        };
        if self.current_media_signature(cx).as_ref() != Some(signature)
            || !tracks.iter().any(|track| track.index == index)
        {
            return;
        }
        self.extracting_subtitles = true;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let media = self.media_id.clone();
        run(
            &backend,
            cx,
            async move {
                commands::media_tools::extract_embedded_subtitles(
                    &state,
                    media,
                    index,
                    Some(false),
                    None,
                )
                .await
            },
            |this, result, cx| {
                this.extracting_subtitles = false;
                match result {
                    Ok(()) => {
                        this.embedded_tracks = None;
                        this.refresh(cx);
                    }
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
    fn listen_issue(&mut self, start: u64, end: u64, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() || !self.playback_ready(cx) {
            return;
        }
        self.loop_revision += 1;
        self.loop_source = None;
        self.looping = None;
        let backend = self.session.read(cx).backend.clone();
        let request = crate::player::Control {
            action: "source-seek".into(),
            value: None,
            start_ms: Some(start),
            end_ms: Some(end),
            bounds: None,
            track_kind: None,
        };
        let task = commands::playback::player_control_for_media(
            backend.host.clone(),
            &backend.state,
            self.media_id.clone(),
            request,
        );
        self.queue_position_control(task, |this, result, _| this.error = result.err(), cx);
    }
    fn selected_text(
        &self,
        window: &mut Window,
        cx: &mut gpui_kit::App,
    ) -> Option<(SubtitleSegment, String)> {
        let live = gpui_kit::base::TextSelection::selected_text(window, cx)
            .trim()
            .to_owned();
        let (source_id, text) = if !live.is_empty() {
            (self.selection_source.as_deref()?, live)
        } else if let Some((id, cached)) = &self.retained_selection {
            (id.as_str(), cached.clone())
        } else {
            return None;
        };
        self.cue_by_id(source_id)
            .filter(|cue| cue.text.contains(&text))
            .map(|cue| (cue.clone(), text))
    }
    fn begin_text_selection(&mut self, id: Option<String>) {
        self.selection_source = id;
        self.retained_selection = None;
        self.clear_retained_after_up = false;
    }
    fn select_text_source(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.begin_text_selection(id);
        self.follow = false;
        self.save_study_memo(cx);
        self.control("pause", None, cx);
    }
    fn phrase_selection(
        &self,
        window: &mut Window,
        cx: &mut gpui_kit::App,
    ) -> (Vec<SubtitleSegment>, Option<String>) {
        let current = self.current_caption(cx);
        let selected: Vec<_> = if self.selected.is_empty() {
            current.into_iter().collect()
        } else {
            self.selected.iter().copied().collect()
        };
        let mut cues: Vec<_> = selected
            .into_iter()
            .filter_map(|index| self.segments.get(index).cloned())
            .collect();
        let term = if let Some((cue, text)) = self.selected_text(window, cx) {
            cues = vec![cue];
            Some(text)
        } else {
            None
        };
        (cues, term)
    }
    fn edit_source(&mut self, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() {
            return;
        }
        let (cues, term) = self.phrase_selection(window, cx);
        if let Err(error) = super::source_form::open_with_term(
            self.session.clone(),
            self.sources.clone(),
            kind,
            cues,
            term,
            cx,
        ) {
            self.error = Some(error.to_string());
            cx.notify();
        }
    }
    fn capture_phrase(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (cues, term) = self.phrase_selection(window, cx);
        self.capture(cues, term, cx);
    }

    fn capture(
        &mut self,
        cues: Vec<SubtitleSegment>,
        term: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.capturing || self.sources.read(cx).frozen() || cues.is_empty() {
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.capturing = true;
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
            |this, result, cx| {
                this.capturing = false;
                match result {
                    Ok(result) => this.candidate_saved(result),
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            },
        );
    }

    fn candidate_saved(&mut self, result: surtitle_core::CaptureResult) {
        let surtitle_core::CaptureResult::Candidate { view, created } = result else {
            self.already_captured = true;
            self.captured = None;
            self.error = None;
            return;
        };
        self.already_captured = !created;
        self.captured = created.then_some(surtitle_core::EditorDraftVersion {
            id: view.draft.id,
            version: view.draft.version,
        });
        self.error = None;
    }

    fn undo_capture(&mut self, cx: &mut Context<Self>) {
        if self.capturing || self.sources.read(cx).frozen() {
            return;
        }
        let Some(reference) = self.captured.clone() else {
            return;
        };
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.capturing = true;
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
            |this, result, _| {
                this.capturing = false;
                match result {
                    Ok(()) => {
                        this.captured = None;
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
    fn current_caption(&self, cx: &gpui_kit::App) -> Option<usize> {
        let session = self.session.read(cx);
        let frame = self.captions.at(session.player.position_ms);
        frame.active.or(
            if session
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.settings.caption_gap_mode == "preview")
            {
                frame.next
            } else {
                frame.previous
            },
        )
    }
    pub fn rebind_ai(&mut self, id: String, cx: &mut Context<Self>) {
        self.rebind_request = Some(id);
        Arc::make_mut(&mut self.selected).clear();
        cx.notify();
    }
    fn confirm_ai_source(&mut self, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() {
            return;
        }
        let Some(id) = self.rebind_request.clone() else {
            return;
        };
        let cues: Vec<_> = self
            .selected
            .iter()
            .filter_map(|index| self.segments.get(*index).cloned())
            .collect();
        if cues.is_empty() {
            return;
        }
        self.session
            .update(cx, |session, cx| session.confirm_ai_source(id, cues, cx));
    }
    fn request_ai(&mut self, kind: super::ai::AiKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.sources.read(cx).frozen() {
            return;
        }
        let mut selected: Vec<_> = self
            .selected
            .iter()
            .filter_map(|index| self.segments.get(*index).cloned())
            .collect();
        let focus_term = if let Some((cue, text)) = self.selected_text(window, cx) {
            selected = vec![cue];
            Some(text)
        } else {
            None
        };
        let start_ms = selected.iter().map(|cue| cue.start_ms).min().unwrap_or(0);
        let end_ms = selected
            .iter()
            .map(|cue| cue.end_ms)
            .max()
            .unwrap_or_else(|| {
                self.session
                    .read(cx)
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| {
                        snapshot
                            .media
                            .iter()
                            .find(|media| media.id == self.media_id)
                    })
                    .map(|media| media.duration_ms)
                    .unwrap_or(0)
            });
        let intent = super::ai::AiIntent {
            media_id: self.media_id.clone(),
            kind,
            start_ms,
            end_ms,
            focus_term,
        };
        self.session
            .update(cx, |session, cx| session.request_ai(intent, selected, cx));
    }
}

impl Render for StudyView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let viewport_w = f32::from(viewport.width);
        let compact_rail = viewport_w < WIDE_STUDY_WIDTH;
        let compact_height = f32::from(viewport.height) < 800.;
        let resized = self
            .viewport_size
            .is_some_and(|previous| previous != viewport);
        self.viewport_size = Some(viewport);
        self.apply_pending_study_target(Some(window), cx);
        let subtitle_panel =
            self.companion_open && !self.activity_visible && !window.is_fullscreen();
        let short = viewport.height < px(SHORT_STUDY_HEIGHT) && !window.is_fullscreen();
        let narrow = (viewport.width < px(980.) || short) && !window.is_fullscreen();
        let reading_only = narrow && subtitle_panel;
        let scroll_watch = short && !reading_only;
        if reading_only && !self.narrow_reading {
            let _ = self.session.read(cx).backend.state.hide_player_surface();
        }
        self.narrow_reading = reading_only;
        // Layout, rather than a transform on the video ancestor, owns this
        // reveal. The native canvas consequently receives its real bounds in
        // the same frame's prepaint, including every intermediate width.
        let companion_progress = motion::reveal(
            "study-companion-width",
            subtitle_panel,
            if window.is_fullscreen() || resized || narrow {
                std::time::Duration::ZERO
            } else if subtitle_panel {
                motion::ENTER
            } else {
                motion::EXIT
            },
            motion::resizing_easing(),
            window,
            cx,
        );
        let translation_progress = motion::reveal(
            "study-caption-translation",
            self.show_translation,
            if resized {
                std::time::Duration::ZERO
            } else if self.show_translation {
                motion::DISCLOSE_ENTER
            } else {
                motion::DISCLOSE_EXIT
            },
            motion::resizing_easing(),
            window,
            cx,
        );
        if self.companion_visible && !subtitle_panel {
            // Fullscreen can hide the panel independently of its toggle. Retire
            // its copy selection and focus before removing its controls.
            self.retained_selection = None;
            self.clear_retained_after_up = false;
            gpui_kit::base::TextSelection::clear(window, cx);
            if self.companion_has_focus(window, cx) {
                self.focus.focus(window, cx);
            }
        }
        let live_selected = gpui_kit::base::TextSelection::selected_text(window, cx)
            .trim()
            .to_owned();
        if !live_selected.is_empty()
            && let Some(id) = self.selection_source.clone()
        {
            self.retained_selection = Some((id, live_selected));
            self.clear_retained_after_up = false;
        }
        self.companion_visible = subtitle_panel;
        let session = self.session.read(cx);
        let japanese = session.text("ja", "en") == "ja";
        let t = move |ja: &'static str, en: &'static str| if japanese { ja } else { en };
        let media_record = session.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .media
                .iter()
                .find(|media| media.id == self.media_id)
        });
        let title_text = media_record
            .map(|media| media.title.clone())
            .unwrap_or_else(|| session.text("読み込み中", "Loading").to_owned());
        let is_audio_only = media_record.is_some_and(|media| media.kind == "audio");
        let modal_open = session.modal_open;
        let surfaces = surfaces(cx);
        let player = if self.load_succeeded
            && session.player.media_id.as_deref() == Some(self.media_id.as_str())
        {
            session.player.clone()
        } else {
            crate::player::PlayerState::default()
        };
        let playback_disabled = !self.playback_ready(cx) || self.sources.read(cx).frozen();
        let backend = session.backend.clone();
        let frame = self.captions.at(player.position_ms);
        let preview = session
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.settings.caption_gap_mode == "preview");
        let current = frame
            .active
            .or(if preview { frame.next } else { frame.previous });
        let caption = current.and_then(|index| self.segments.get(index)).cloned();
        let caption_source = caption.as_ref().map(|cue| cue.id.clone());
        if self.caption_reading_source != caption_source {
            self.caption_reading_source.clone_from(&caption_source);
            self.caption_reading_scroll.set_offset(Default::default());
            self.caption_translation_scroll
                .set_offset(Default::default());
        }
        let surface_services = backend.state.clone();
        let rate_footprint = self.rate_footprint.clone();
        let settings_footprint = self.settings_footprint.clone();
        let shortcuts_footprint = self.shortcuts_footprint.clone();
        let notifications_footprint = self.notifications_footprint.clone();
        let show_surface = self.playback_ready(cx);
        let video = div()
            .relative()
            .w_full()
            .when(scroll_watch, |v| v.flex_none().h(px(128.)))
            .when(!scroll_watch, |v| v.flex_1().min_h(px(100.)))
            .child(
                canvas(
                    move |rect, window, _| {
                        if !show_surface {
                            let _ = surface_services.hide_player_surface();
                            return;
                        }
                        let mut occlusions = Vec::new();
                        if modal_open {
                            occlusions.push(crate::player::SurfaceOcclusion {
                                rect: crate::player::SurfaceRect {
                                    x: f32::from(rect.origin.x) as f64,
                                    y: f32::from(rect.origin.y) as f64,
                                    width: f32::from(rect.size.width) as f64,
                                    height: f32::from(rect.size.height) as f64,
                                },
                                border_radius: 0.,
                            });
                        }
                        for footprint in [
                            &rate_footprint,
                            &settings_footprint,
                            &shortcuts_footprint,
                            &notifications_footprint,
                        ] {
                            if let Some(rect) = footprint.lock().unwrap().clone() {
                                occlusions.push(crate::player::SurfaceOcclusion {
                                    rect,
                                    border_radius: RADIUS_LG as f64,
                                });
                            }
                        }
                        let visible = rect.intersect(&window.content_mask().bounds);
                        if visible.size.width <= px(0.) || visible.size.height <= px(0.) {
                            let _ = surface_services.hide_player_surface();
                            return;
                        }
                        let clip = (visible != rect).then_some(crate::player::SurfaceRect {
                            x: f32::from(visible.left()) as f64,
                            y: f32::from(visible.top()) as f64,
                            width: f32::from(visible.size.width) as f64,
                            height: f32::from(visible.size.height) as f64,
                        });
                        let _ = surface_services.set_player_bounds(Bounds {
                            x: f32::from(rect.origin.x) as f64,
                            y: f32::from(rect.origin.y) as f64,
                            width: f32::from(rect.size.width) as f64,
                            height: f32::from(rect.size.height) as f64,
                            scale_factor: window.scale_factor() as f64,
                            clip,
                            occlusions,
                            input_blocked: modal_open,
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        #[cfg(windows)]
        let video = video.when(show_surface, |video| {
            video.children(self.video_view.clone())
        });
        let video = video.when(!show_surface || is_audio_only, |video| {
            let icon = if is_audio_only && show_surface {
                IconName::AudioLines
            } else if is_audio_only {
                IconName::Headphones
            } else {
                IconName::FileVideoCamera
            };
            let status_note = if is_audio_only {
                t("音声再生", "Audio playback")
            } else if self.loading {
                t("読み込み中…", "Loading…")
            } else {
                t("映像プレビュー待機中", "Waiting for video")
            };
            let placeholder_title = div()
                .id("player-placeholder-title")
                .test_support()
                .role(gpui_kit::Role::Label)
                .aria_value(title_text.clone())
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(cx.theme().foreground)
                .child(title_text.clone());
            video.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(surfaces.card)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(if scroll_watch {
                        row()
                            .max_w(px(520.))
                            .px_4()
                            .gap_3()
                            .items_center()
                            .child(
                                div()
                                    .size(px(34.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(surfaces.control_face)
                                    .border_1()
                                    .border_color(surfaces.card_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(icon)
                                            .size(px(16.))
                                            .text_color(cx.theme().primary),
                                    ),
                            )
                            .child(
                                placeholder_title
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .text_size(px(TEXT_LABEL)),
                            )
                            .into_any_element()
                    } else {
                        column()
                            .max_w(px(420.))
                            .px_6()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .size(px(52.))
                                    .rounded_full()
                                    .bg(surfaces.control_face)
                                    .border_1()
                                    .border_color(surfaces.card_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(icon)
                                            .size(px(22.))
                                            .text_color(cx.theme().primary),
                                    ),
                            )
                            .child(
                                placeholder_title
                                    .text_center()
                                    .text_size(px(TEXT_SUBHEADING))
                                    .whitespace_normal(),
                            )
                            .child(muted(status_note).text_center())
                            .into_any_element()
                    }),
            )
        });
        // A native view blocks earlier hitboxes. Keep Study's input surface
        // above the video and below any later popup or drawer.
        let video = video.child(
            div()
                .id("player-viewport")
                .test_support()
                .role(gpui_kit::accesskit::Role::Group)
                .accessibility_id("player-viewport")
                .aria_label(t("映像", "Video"))
                .absolute()
                .inset_0()
                .on_click(cx.listener(|this, _, window, cx| this.surface_click(window, cx)))
                .on_scroll(cx.listener(|this, event, _, cx| this.scroll_video(event, cx))),
        );
        let initial = self.captions.at(0);
        let has_timed_cues = initial.active.or(initial.next).is_some();
        let caption_text = if let Some(cue) = caption.as_ref() {
            cue.text.clone()
        } else if self.loading {
            t("読み込み中…", "Loading…").to_owned()
        } else if self.segments.is_empty() {
            t(
                "字幕を追加すると、ここに表示します。",
                "Add subtitles to display them here.",
            )
            .to_owned()
        } else if !has_timed_cues {
            t(
                "時間付き字幕はありません。右の字幕一覧で全文を確認できます。",
                "No timed captions. Read the full text in Transcript.",
            )
            .to_owned()
        } else {
            String::new()
        };
        let translation = caption
            .as_ref()
            .and_then(|cue| cue.translation.clone())
            .unwrap_or_default();
        let selected = self.selected.clone();
        let show_translations = self.show_translation;
        let frozen = self.sources.read(cx).frozen();
        let segments = self.segments.clone();
        let visible = self.visible.clone();
        let cue_focus = self.cue_focus.clone();
        let view = cx.entity().downgrade();

        let transport = div()
            .id("study-chrome-transport")
            .test_support()
            .when(scroll_watch, |row| {
                reveal_focused_controls(
                    row,
                    "watch-focus-transport",
                    &self.watch_scroll,
                    window,
                    cx,
                )
            })
            .flex_shrink_0()
            .child(self.transport(
                &player,
                playback_disabled,
                window.is_fullscreen(),
                scroll_watch,
                cx,
            ));
        #[cfg(test)]
        let rendered_rows = {
            self.rendered_rows.set(0);
            self.rendered_rows.clone()
        };
        let rows = gpui_kit::list(self.list.clone(), {
            let visible = visible.clone();
            move |visible_row, window, cx| {
                #[cfg(test)]
                rendered_rows.set(rendered_rows.get() + 1);
                let index = visible[visible_row];
                let cue = &segments[index];
                let select_view = view.clone();
                let play_view = view.clone();
                let time_play_view = view.clone();
                let meaning_view = view.clone();
                let inspect_view = view.clone();
                let save_view = view.clone();
                let selection_view = view.clone();
                let id = cue.id.clone();
                let time_id = id.clone();
                let selection_id = id.clone();
                let is_current = current == Some(index);
                let is_selected = selected.contains(&index);
                let target_bg = if is_selected {
                    cx.theme().accent
                } else if is_current {
                    cx.theme().primary.opacity(0.08)
                } else {
                    cx.theme().popover
                };
                let row_bg = motion::color(
                    format!("cue-row-bg-{}", cue.id),
                    target_bg,
                    motion::COLOR,
                    window,
                    cx,
                );
                let active_bar = motion::reveal(
                    format!("cue-row-active-{}", cue.id),
                    is_current,
                    if is_current {
                        motion::CONTROL_HOVER
                    } else {
                        motion::CONTROL_RELEASE
                    },
                    motion::entering_easing(),
                    window,
                    cx,
                );
                div()
                    .id(format!("cue-row-{}", cue.id))
                    .test_support()
                    .track_focus(&cue_focus[index].row)
                    .role(gpui_kit::Role::Group)
                    .aria_label(cue.text.clone())
                    .relative()
                    .w_full()
                    .min_w(px(0.))
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(row_bg)
                    .when(active_bar > 0.01, |row| {
                        row.child(
                            div()
                                .id(format!("cue-active-marker-{}", cue.id))
                                .test_support()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(3. * active_bar))
                                .bg(cx.theme().primary),
                        )
                    })
                    .child(
                        row()
                            .w_full()
                            .items_start()
                            .gap(px(if compact_rail { 8. } else { 12. }))
                            .px_3()
                            .py_2p5()
                                .child(
                                    column()
                                        .w(px(if compact_rail { 40. } else { 46. }))
                                        .flex_shrink_0()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            icon_button(
                                                format!("cue-play-{}", cue.id),
                                                if is_current {
                                                    IconName::AudioLines
                                                } else {
                                                    IconName::Play
                                                },
                                                if cue.timing_precision == "cue" { t("再生", "Play") } else if cue.reading.is_some_and(|r| r.listen_range_ms.is_some()) { t("この付近を聴く", "Listen nearby") } else { t("元音声を聴く", "Play source audio") },
                                            )
                                            .accessibility_id(format!("cue-play-{}", cue.id))
                                            .w(px(32.))
                                            .h(px(28.))
                                            .disabled(playback_disabled)
                                            .on_click(
                                                move |_, _, cx| {
                                                    let _ = play_view.update(cx, |this, cx| {
                                                        this.play_cues(vec![id.clone()], cx)
                                                    });
                                                },
                                            ),
                                        )
                                        .child(
                                            div()
                                                .id(format!("cue-time-{}", cue.id))
                                                .test_support()
                                                .px_1()
                                                .rounded(px(RADIUS_SM))
                                                .text_size(px(TEXT_CAPTION))
                                                .text_color(cx.theme().muted_foreground)
                                                .font_features(tabular_numbers())
                                                .when(!playback_disabled, |this| {
                                                    this.cursor_pointer()
                                                        .hover(|style| {
                                                            style.bg(cx.theme().secondary)
                                                        })
                                                        .on_click(move |_, _, cx| {
                                                            let _ = time_play_view.update(
                                                                cx,
                                                                |this, cx| {
                                                                    this.play_cues(
                                                                        vec![time_id.clone()],
                                                                        cx,
                                                                    )
                                                                },
                                                            );
                                                        })
                                                })
                                                .child(if cue.timing_precision == "cue" { timestamp(cue.start_ms) } else { t("時刻未確定", "Untimed").into() }),
                                        ),
                                )
                                .child(
                                    column()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .gap_1()
                                        .child(
                                            div()
                                                .id(format!("cue-scroll-{}", cue.id))
                                                .test_support()
                                                .role(gpui_kit::accesskit::Role::Group)
                                                .accessibility_id(format!("cue-scroll-{}", cue.id))
                                                .aria_label(t("字幕本文", "Subtitle text"))
                                                .w_full()
                                                .min_w(px(0.))
                                                .whitespace_normal()
                                                .on_click(move |event, window, cx| {
                                                    let dragged = matches!(
                                                        event,
                                                        gpui_kit::ClickEvent::Mouse(mouse)
                                                            if (f32::from(mouse.up.position.x)
                                                                - f32::from(mouse.down.position.x))
                                                            .hypot(
                                                                f32::from(mouse.up.position.y)
                                                                    - f32::from(mouse.down.position.y),
                                                            ) >= 3.0
                                                    );
                                                    let _ = inspect_view.update(cx, |this, cx| {
                                                        let live_selection =
                                                            gpui_kit::base::TextSelection::selected_text(
                                                                window, cx,
                                                            );
                                                        let has_selection =
                                                            !live_selection.trim().is_empty()
                                                                && this.selection_source.as_deref()
                                                                    == this
                                                                        .segments
                                                                        .get(index)
                                                                        .map(|c| c.id.as_str());
                                                        Arc::make_mut(&mut this.selected).clear();
                                                        Arc::make_mut(&mut this.selected).insert(index);
                                                        this.selection_anchor = Some(index);
                                                        if dragged || has_selection {
                                                            this.follow = false;
                                                            this.save_study_memo(cx);
                                                            this.control("pause", None, cx);
                                                            cx.notify();
                                                        } else {
                                                            this.open_meaning(window, cx);
                                                        }
                                                    });
                                                })
                                                .capture_any_mouse_down(move |event, _, cx| {
                                                    if event.button == gpui_kit::MouseButton::Left {
                                                        let _ = selection_view.update(cx, |this, _| {
                                                            this.begin_text_selection(Some(
                                                                selection_id.clone(),
                                                            ));
                                                        });
                                                    }
                                                })
                                                .child(
                                                    column()
                                                        .id(format!("cue-content-{}", cue.id))
                                                        .test_support()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .id(format!(
                                                                    "cue-accessible-text-{}",
                                                                    cue.id
                                                                ))
                                                                .test_support()
                                                                .role(gpui_kit::accesskit::Role::Label)
                                                                .accessibility_id(format!(
                                                                    "cue-accessible-text-{}",
                                                                    cue.id
                                                                ))
                                                                .aria_value(cue.text.clone())
                                                                .text_size(px(16.))
                                                                .line_height(gpui_kit::relative(1.7))
                                                                .child(
                                                                    gpui_kit::base::SelectableText::new(
                                                                        format!("cue-text-{}", cue.id),
                                                                        cue.text.clone(),
                                                                    ),
                                                                ),
                                                        )
                                                        .when(show_translations, |body| {
                                                            body.when_some(
                                                                cue.translation.clone(),
                                                                |body, translation| {
                                                                    body.child(
                                                                        div()
                                                                            .id(format!(
                                                                                "cue-translation-{}",
                                                                                cue.id
                                                                            ))
                                                                            .test_support()
                                                                            .role(
                                                                                gpui_kit::accesskit::Role::Label,
                                                                            )
                                                                            .accessibility_id(format!(
                                                                                "cue-translation-{}",
                                                                                cue.id
                                                                            ))
                                                                            .aria_value(translation.clone())
                                                                            .text_size(px(14.))
                                                                            .line_height(
                                                                                gpui_kit::relative(1.7),
                                                                            )
                                                                            .child(
                                                                                gpui_kit::base::SelectableText::new(
                                                                                    format!(
                                                                                        "cue-translation-text-{}",
                                                                                        cue.id
                                                                                    ),
                                                                                    translation,
                                                                                ),
                                                                            ),
                                                                    )
                                                                },
                                                            )
                                                        }),
                                                ),
                                        )
                                        .child(
                                            row()
                                                .justify_end()
                                                .gap_1()
                                                .when(marked(cue), |body| {
                                                    body.child(status_tag(
                                                        t("要確認", "Review"),
                                                        StatusTone::Warning,
                                                        cx,
                                                    ))
                                                })
                                                .child(
                                                    icon_button(
                                                        format!("cue-select-{}", cue.id),
                                                        if is_selected {
                                                            IconName::SquareCheck
                                                        } else {
                                                            IconName::Square
                                                        },
                                                        if is_selected {
                                                            t("選択解除", "Deselect")
                                                        } else {
                                                            t("選択", "Select")
                                                        },
                                                    )
                                                    .tooltip(if is_selected {
                                                        t(
                                                            "選択解除 (↑↓で移動、Shift+クリックで範囲選択)",
                                                            "Deselect (↑/↓ to move, Shift+Click for range)",
                                                        )
                                                    } else {
                                                        t(
                                                            "選択 (↑↓で移動、Shift+クリックで範囲選択)",
                                                            "Select (↑/↓ to move, Shift+Click for range)",
                                                        )
                                                    })
                                                    .accessibility_id(format!(
                                                        "cue-select-{}",
                                                        cue.id
                                                    ))
                                                    .track_focus(&cue_focus[index].selection)
                                                    .on_key_down({
                                                        let owner = view.clone();
                                                        let focus = cue_focus[index].selection.clone();
                                                        move |event, window, cx| {
                                                            let key = event.keystroke.key.as_str();
                                                            if matches!(key, "up" | "down" | "home" | "end")
                                                                && super::keyboard::page_shortcut(event, &[&focus], window)
                                                            {
                                                                let _ = owner.update(cx, |this, cx| {
                                                                    this.move_cue_focus(visible_row, key, window, cx);
                                                                });
                                                            }
                                                        }
                                                    })
                                                    .w(px(28.))
                                                    .h(px(28.))
                                                    .on_click(move |event, _, cx| {
                                                        let _ = select_view.update(cx, |this, cx| {
                                                            if event.modifiers().shift
                                                                && let Some(anchor) =
                                                                    this.selection_anchor
                                                                && let Ok(anchor_row) =
                                                                    this.visible.binary_search(&anchor)
                                                            {
                                                                let (lo, hi) = if visible_row
                                                                    >= anchor_row
                                                                {
                                                                    (
                                                                        visible_row
                                                                            .saturating_sub(63)
                                                                            .max(anchor_row),
                                                                        visible_row,
                                                                    )
                                                                } else {
                                                                    (
                                                                        visible_row,
                                                                        anchor_row.min(
                                                                            visible_row
                                                                                .saturating_add(63),
                                                                        ),
                                                                    )
                                                                };
                                                                Arc::make_mut(&mut this.selected).clear();
                                                                for &seg_index in
                                                                    &this.visible[lo..=hi]
                                                                {
                                                                    Arc::make_mut(&mut this.selected).insert(seg_index);
                                                                }
                                                            } else if !Arc::make_mut(&mut this.selected).remove(&index)
                                                            {
                                                                Arc::make_mut(&mut this.selected).insert(index);
                                                                this.selection_anchor = Some(index);
                                                            } else if this.selection_anchor
                                                                == Some(index)
                                                            {
                                                                this.selection_anchor = this
                                                                    .selected
                                                                    .iter()
                                                                    .next_back()
                                                                    .copied();
                                                            }
                                                            cx.notify();
                                                        });
                                                    }),
                                                )
                                                .child(
                                                    icon_button(
                                                        format!("cue-save-{}", cue.id),
                                                        IconName::BookmarkPlus,
                                                        t(
                                                            "候補に残す",
                                                            "Save as candidate",
                                                        ),
                                                    )
                                                    .w(px(28.))
                                                    .h(px(28.))
                                                    .disabled(frozen)
                                                    .on_click(
                                                        move |_, window, cx| {
                                                            let _ = save_view.update(cx, |this, cx| {
                                                                if !this.selected.contains(&index) {
                                                                    Arc::make_mut(&mut this.selected).clear();
                                                                    Arc::make_mut(&mut this.selected).insert(index);
                                                                    this.selection_anchor =
                                                                        Some(index);
                                                                }
                                                                this.capture_phrase(window, cx);
                                                            });
                                                        },
                                                    ),
                                                )
                                                .child(
                                                    icon_button(
                                                        format!("cue-more-{}", cue.id),
                                                        IconName::Ellipsis,
                                                        t("字幕の操作", "Subtitle actions"),
                                                    )
                                                    .w(px(28.))
                                                    .h(px(28.))
                                                    .dropdown_menu(move |menu, _, _| {
                                                        let edit_view = meaning_view.clone();
                                                        let replay_view = meaning_view.clone();
                                                        let inspect_view = meaning_view.clone();
                                                        menu.item(
                                                            PopupMenuItem::new(t(
                                                                "字幕を編集",
                                                                "Edit subtitle",
                                                            ))
                                                            .on_click(move |_, window, cx| {
                                                                let _ = edit_view.update(cx, |this, cx| {
                                                                    Arc::make_mut(&mut this.selected).clear();
                                                                    Arc::make_mut(&mut this.selected).insert(index);
                                                                    this.edit_source(
                                                                        "subtitle", window, cx,
                                                                    );
                                                                });
                                                            }),
                                                        )
                                                        .item(
                                                            PopupMenuItem::new(t(
                                                                "この字幕をもう一度",
                                                                "Replay this subtitle",
                                                            ))
                                                            .on_click(move |_, _, cx| {
                                                                let _ = replay_view.update(
                                                                    cx,
                                                                    |this, cx| {
                                                                        if let Some(cue) =
                                                                            this.segments.get(index)
                                                                        {
                                                                            this.play_cues(
                                                                                vec![cue.id.clone()],
                                                                                cx,
                                                                            );
                                                                        }
                                                                    },
                                                                );
                                                            }),
                                                        )
                                                        .item(
                                                            PopupMenuItem::new(t(
                                                                "意味とフレーズ",
                                                                "Meaning and phrases",
                                                            ))
                                                            .on_click(move |_, window, cx| {
                                                                let _ = inspect_view.update(
                                                                    cx,
                                                                    |this, cx| {
                                                                        Arc::make_mut(&mut this.selected).clear();
                                                                        Arc::make_mut(&mut this.selected).insert(index);
                                                                        this.open_meaning(
                                                                            window, cx,
                                                                        );
                                                                    },
                                                                );
                                                            }),
                                                        )
                                                    }),
                                                ),
                                        ),
                                ),
                        )
                        .into_any_element()
            }
        })
        .w_full()
        .min_w(px(0.))
        .flex_1()
        .min_h(px(0.));
        let query_empty = self.search.read(cx).value().is_empty();
        let transcript_filters = column()
            .flex_shrink_0()
            .child(
                row()
                    .px_3()
                    .pt_3()
                    .pb_2()
                    .gap_2()
                    .items_center()
                    .child(
                        div().flex_1().min_w(px(0.)).child(
                            Input::new(&self.search)
                                .id("subtitle-search")
                                .aria_label(t("字幕を検索", "Search subtitles"))
                                .prefix(
                                    gpui_kit::component::Icon::new(IconName::Search).size(px(16.)),
                                )
                                .when(!query_empty, |input| {
                                    input.suffix(
                                        icon_button(
                                            "clear-subtitle-search",
                                            IconName::X,
                                            t("検索をクリア", "Clear search"),
                                        )
                                        .w(px(30.))
                                        .h(px(30.))
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.search.update(cx, |search, cx| {
                                                    search.set_value("", window, cx)
                                                });
                                                this.search
                                                    .read(cx)
                                                    .focus_handle(cx)
                                                    .focus(window, cx);
                                                this.filter_from_user(window, cx);
                                            }),
                                        ),
                                    )
                                }),
                        ),
                    )
                    .child(
                        icon_button(
                            "import-subtitles",
                            IconName::Captions,
                            t("字幕を追加・切り替え", "Add or switch subtitles"),
                        )
                        .w(px(34.))
                        .h(px(34.))
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, _, cx| this.import_subtitles(cx))),
                    ),
            )
            .child(
                row()
                    .px_3()
                    .pb_2()
                    .h(px(28.))
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        Checkbox::new("marked-subtitles")
                            .label(t("注意のある箇所だけ表示", "Show marked passages only"))
                            .checked(self.marked_only)
                            .disabled(!self.marked_only && !self.has_marked)
                            .text_size(px(TEXT_CAPTION))
                            .on_change(cx.listener(|this, checked: &bool, window, cx| {
                                this.marked_only = *checked;
                                this.follow = false;
                                this.filter_from_user(window, cx);
                            })),
                    )
                    .when(self.marked_only || !query_empty, |bar| {
                        bar.child(
                            compact_button("reset-subtitle-filters")
                                .ghost()
                                .h(px(26.))
                                .px(px(6.))
                                .text_size(px(TEXT_CAPTION))
                                .label(t("リセット", "Reset"))
                                .accessibility_label(t("絞り込みをリセット", "Reset filters"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.marked_only = false;
                                    this.search
                                        .update(cx, |search, cx| search.set_value("", window, cx));
                                    this.filter_from_user(window, cx);
                                })),
                        )
                    }),
            );
        let rail_outer_width = if compact_rail {
            COMPACT_RAIL_OUTER_WIDTH
        } else {
            RAIL_OUTER_WIDTH
        };
        let default_companion_width = if self.ai_visible() {
            512.
        } else if compact_rail {
            348.
        } else {
            360.
        };
        let max_companion_width = (viewport_w - 560.).clamp(320., COMPANION_MAX_WIDTH);
        let companion_width = if narrow {
            (viewport_w - if compact_height { 32. } else { 48. }).max(1.)
        } else {
            self.companion_custom_width
                .map(|width| width.clamp(COMPANION_MIN_WIDTH, max_companion_width))
                .unwrap_or(default_companion_width)
                .min(max_companion_width)
        };
        let follow_names = [
            t("再生位置に戻る", "Follow playback"),
            t("自動追従中", "Following playback"),
        ];
        let follow_labels = if !japanese && companion_width < FULL_FOLLOW_LABEL_WIDTH {
            ["Follow", "Following"]
        } else {
            follow_names
        };
        let follow_state = usize::from(self.follow);
        let follow_label = follow_labels[follow_state];
        let transcript = column()
            .flex_1()
            .min_h(px(0.))
            .when(!self.segments.is_empty(), |body| body.child(transcript_filters))
            .when(!self.empty_issues.is_empty(), |body| {
                body.child(
                    column()
                        .id("empty-transcript-issues")
                        .max_h(px(140.))
                        .overflow_y_scroll()
                        .p_3()
                        .gap_1()
                        .child(muted(t(
                            "字幕がない要確認区間",
                            "Passages without subtitles to check",
                        )))
                        .children(self.empty_issues.iter().enumerate().map(|(index, issue)| {
                            let (start, end) = (issue.start_ms, issue.end_ms);
                            column()
                                .gap_1()
                                .child(
                                    compact_button(("listen-empty-issue", index))
                                        .ghost()
                                        .icon(IconName::Play)
                                        .label(format!("{}–{}", timestamp(start), timestamp(end)))
                                        .disabled(playback_disabled)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.listen_issue(start, end, cx)
                                        })),
                                )
                                .children(issue.alternatives.iter().map(|alternative| {
                                    muted(format!(
                                        "{}–{} {}",
                                        timestamp(alternative.start_ms),
                                        timestamp(alternative.end_ms),
                                        alternative.text
                                    ))
                                }))
                        })),
                )
            })
            .when(visible.is_empty(), |body| {
                if self.loading && self.segments.is_empty() {
                    body.child(
                        column()
                            .id("transcript-loading-state")
                            .flex_1()
                            .min_h(px(0.))
                            .p_4()
                            .child(muted(t("読み込み中…", "Loading…"))),
                    )
                } else if self.segments.is_empty() {
                    body.child(
                        column()
                            .id("transcript-empty-state")
                            .test_support()
                            .flex_1()
                            .min_h(px(0.))
                            .overflow_y_scroll()
                            .child(
                                Empty::new()
                                    .p_4()
                                    .when(short, |empty| empty.p_2().gap_2())
                                    .header(
                                        EmptyHeader::new()
                                            .when(!short, |header| header.media(
                                                EmptyMedia::new()
                                                    .with_variant(EmptyMediaVariant::Icon)
                                                    .child(Icon::new(IconName::Captions)),
                                            ))
                                            .title(
                                                EmptyTitle::new().text_size(px(16.)).child(t(
                                                    "字幕がまだありません",
                                                    "No subtitles yet",
                                                )),
                                            )
                                            .description(EmptyDescription::new().child(t(
                                                "SRT / VTT ファイルを取り込むか、埋め込み字幕または AI 文字起こしを選べます。",
                                                "Import an SRT/VTT file, use embedded text subtitles, or create subtitles with AI transcription.",
                                            ))),
                                    )
                                    .content(
                                        EmptyContent::new()
                                            .max_w(px(260.))
                                            .child(
                                                button("empty-import-subtitles")
                                                    .icon(IconName::Captions)
                                                    .label(t(
                                                        "SRT / VTT を読み込む",
                                                        "Import SRT / VTT",
                                                    ))
                                                    .w_full()
                                                    .disabled(frozen)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.import_subtitles(cx)
                                                    })),
                                            )
                                            .child(
                                                button("empty-manage-media")
                                                    .icon(IconName::Captions)
                                                    .label(if self.extracting_subtitles {t("字幕を確認中…","Checking subtitles…")} else {t("埋め込み字幕を使う","Use embedded subtitles")})
                                                    .w_full()
                                                    .disabled(frozen || self.extracting_subtitles)
                                                    .on_click(cx.listener(|this, _, _, cx|this.choose_embedded(cx))),
                                            )
                                            .when_some(self.embedded_tracks.as_ref().filter(|(sig,_)|self.current_media_signature(cx).as_ref()==Some(sig)), |body,(_,tracks)| {
                                                body.when(tracks.is_empty(), |body|body.child(muted(t("取り込めるテキスト字幕がありません", "No supported text subtitles found"))))
                                                    .children(tracks.iter().map(|track| {
                                                        let index=track.index;
                                                        let name = track.title.as_deref().or(track.language.as_deref()).unwrap_or_else(|| t("字幕", "Subtitles"));
                                                        button(("empty-embedded-track",index as usize)).label(format!("#{index} · {name}")).disabled(frozen || self.extracting_subtitles)
                                                            .on_click(cx.listener(move |this,_,_,cx|this.import_embedded(index,cx)))
                                                    }))
                                            })
                                            .child(
                                                button("empty-ai-transcription")
                                                    .accessibility_id("empty-ai-transcription")
                                                    .icon(IconName::AudioLines)
                                                    .label(t(
                                                        "文字起こしの音声を準備",
                                                        "Prepare audio for transcription",
                                                    ))
                                                    .w_full()
                                                    .disabled(frozen)
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.request_ai(
                                                                super::ai::AiKind::Transcription,
                                                                window,
                                                                cx,
                                                            )
                                                        },
                                                    )),
                                            ),
                                    ),
                            ),
                    )
                } else {
                    body.child(
                        column()
                            .id("transcript-filter-empty")
                            .test_support()
                            .flex_1()
                            .min_h(px(0.))
                            .child(
                                Empty::new()
                                    .p_4()
                                    .header(
                                        EmptyHeader::new()
                                            .media(
                                                EmptyMedia::new()
                                                    .with_variant(EmptyMediaVariant::Icon)
                                                    .child(Icon::new(IconName::Search)),
                                            )
                                            .description(EmptyDescription::new().child(t(
                                                "条件に一致する字幕はありません。",
                                                "No subtitles match the current filter.",
                                            ))),
                                    )
                                    .content(
                                        EmptyContent::new().child(
                                            compact_button("empty-reset-filters")
                                                .label(t("条件をリセット", "Reset filters"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.marked_only = false;
                                                    this.search.update(cx, |search, cx| {
                                                        search.set_value("", window, cx)
                                                    });
                                                    this.filter_from_user(window, cx);
                                                })),
                                        ),
                                    ),
                            ),
                    )
                }
            })
            .when(!visible.is_empty(), |body| {
                body.child(
                    column()
                        .id("transcript-reading-list")
                        .test_support()
                        .relative()
                        .w_full()
                        .flex_1()
                        .min_h(px(0.))
                        .child(rows.size_full())
                        .child(
                            super::scrollbar::Scrollbar::vertical_list(
                                "study-transcript-scrollbar",
                                &self.list,
                            )
                            .view(cx.entity_id()),
                        ),
                )
            })
            .children(motion_controls::collapsible_reveal(
                "transcript-selection-bar-reveal",
                (!self.selected.is_empty()).then(|| {
                    let count = self.selected.len();
                    row()
                        .id("transcript-selection-bar")
                        .test_support()
                        .px_3()
                        .py_1()
                        .justify_between()
                        .items_center()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().accent)
                        .child(
                            div()
                                .text_size(px(TEXT_CAPTION))
                                .font_features(tabular_numbers())
                                .child(if japanese {
                                    format!("{count} 件選択中")
                                } else {
                                    format!("{count} selected")
                                }),
                        )
                        .child(
                            compact_button("clear-cue-selection")
                                .ghost()
                                .h(px(26.))
                                .label(t("選択解除", "Clear selection"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    Arc::make_mut(&mut this.selected).clear();
                                    this.selection_anchor = None;
                                    cx.notify();
                                })),
                        )
                        .into_any_element()
                }),
                resized,
                window,
                cx,
            ))
            .child(
                row()
                    .px_3()
                    .py_2()
                    .justify_between()
                    .gap_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(TEXT_CAPTION))
                            .text_color(cx.theme().muted_foreground)
                            .child(t(
                                "時刻から再生",
                                "Play from a timestamp",
                            )),
                    )
                    .child(
                        compact_button("follow-subtitles")
                            .ghost()
                            .icon(IconName::Crosshair)
                            .flex_shrink_0()
                            .text_color(if self.follow {
                                cx.theme().primary
                            } else {
                                cx.theme().muted_foreground
                            })
                            .accessibility_label(follow_names[follow_state])
                            .child(state_label(follow_label, &follow_labels).test_text(follow_label))
                            .text_size(px(TEXT_CAPTION))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.follow_playback(window, cx)),
                            ),
                    ),
            );
        let page = subtitle_panel.then(|| {
            let tab = self.companion_tab;
            let tab_enter = if self.companion_tab_generation == 0 || resized {
                1.
            } else {
                motion::enter_once(
                    (
                        "study-companion-tab-enter",
                        self.companion_tab_generation as usize,
                    ),
                    motion::ENTRANCE,
                    motion::entering_easing(),
                    window,
                    cx,
                )
            };
            let panel = match tab {
                CompanionTab::Transcript => transcript.into_any_element(),
                CompanionTab::Transcription => {
                    if let Some(ai) = self.embedded_ai.as_ref().filter(|ai| {
                        ai.read(cx).panel_media(cx).as_deref() == Some(self.media_id.as_str())
                    }) {
                        ai.clone().into_any_element()
                    } else {
                        self.transcription_panel(window, cx).into_any_element()
                    }
                }
                CompanionTab::Suggestions => self.suggestions_panel(cx).into_any_element(),
                CompanionTab::Meaning => self.meaning_panel(cx).into_any_element(),
                CompanionTab::Tools => self.tools_panel(cx).into_any_element(),
            };
            let content = column()
                .track_focus(&self.companion_focus[tab.order()])
                .tab_group()
                .size_full()
                .min_h(px(0.))
                .gap_0()
                .when(tab_enter < 1., |el| {
                    el.relative().top(px(6. * (1. - tab_enter)))
                })
                .child(panel);
            div()
                .id(format!("study-page-{}", tab.key()))
                .test_support()
                .size_full()
                .bg(cx.theme().popover)
                .occlude()
                .child(motion_controls::reveal_vertical(content, tab_enter))
        });
        let companion = div()
            .id("study-companion-reveal")
            .w(px(
                (companion_width + if narrow { 0. } else { 12. }) * companion_progress
            ))
            .h_full()
            .flex_shrink_0()
            .min_h(px(0.))
            .overflow_hidden()
            .child(
                column()
                    .id("subtitle-panel")
                    .test_support()
                    .relative()
                    .ml(px(if narrow { 0. } else { 12. * companion_progress }))
                    .w(px(companion_width))
                    .h_full()
                    .flex_shrink_0()
                    .min_h(px(0.))
                    .gap_0()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .overflow_hidden()
                    .when(
                        subtitle_panel && (!short || self.companion_tab == CompanionTab::Meaning),
                        |panel| panel.child(self.companion_header(cx)),
                    )
                    .child(
                        div()
                            .id("study-companion-body")
                            .relative()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .overflow_hidden()
                            .children(page),
                    )
                    .when(subtitle_panel && !narrow, |panel| {
                        let grip_hover =
                            window
                                .use_keyed_state("study-companion-resize-hover", cx, |_, _| false);
                        let hovered = *grip_hover.read(cx);
                        let grip_color = motion::color(
                            "study-companion-resize-grip-color",
                            if hovered {
                                cx.theme().primary.opacity(0.85)
                            } else {
                                cx.theme().border.opacity(0.55)
                            },
                            motion::CONTROL_HOVER,
                            window,
                            cx,
                        );
                        panel.child(
                            div()
                                .id("study-companion-resize-grip")
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(10.))
                                .flex()
                                .items_center()
                                .justify_start()
                                .pl(px(2.))
                                .on_hover(move |is_hovered, window, cx| {
                                    grip_hover.update(cx, |state, _| *state = *is_hovered);
                                    window.refresh();
                                })
                                .child(div().w(px(3.)).h(px(36.)).rounded_full().bg(grip_color))
                                .child(
                                    resize_handle(
                                        "study-companion-resize-handle",
                                        Axis::Horizontal,
                                    )
                                    .inside(HandleEdge::Leading)
                                    .on_drag(CompanionResize, |_, _, _, cx| {
                                        cx.new(|_| CompanionResizeDrag)
                                    })
                                    .on_double_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.companion_custom_width = None;
                                            this.save_study_memo(cx);
                                            cx.notify();
                                        }),
                                    ),
                                ),
                        )
                    }),
            );
        let caption_reserved_height = if compact_height { 90. } else { 120. };
        let caption_reading_height = 44.;
        let caption_original_height = 44. - 4. * translation_progress;
        let caption_translation_height = 46. * translation_progress;
        let isolate_caption_scroll = |scroll: &gpui_kit::ScrollHandle| {
            let scroll = scroll.clone();
            move |_: &gpui_kit::ScrollEvent, _: &mut Window, cx: &mut gpui_kit::App| {
                if scroll.max_offset().y > px(0.) {
                    cx.stop_propagation();
                }
            }
        };
        let translation_labels = if scroll_watch {
            [t("訳", "Translation"); 2]
        } else {
            [
                t("訳を表示", "Show translation"),
                t("訳を隠す", "Hide translation"),
            ]
        };
        let content = row()
            .id("study-main-content")
            .when(scroll_watch, |body| body.flex_none().h_auto())
            .when(!scroll_watch, |body| body.flex_1())
            .min_h(px(0.))
            .items_stretch()
            .gap_0()
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<CompanionResize>, window, cx| {
                    let panel_right = f32::from(event.bounds.right()) - rail_outer_width;
                    let max_width = (f32::from(window.viewport_size().width) - 560.)
                        .clamp(320., COMPANION_MAX_WIDTH);
                    let next = (panel_right - f32::from(event.event.position.x))
                        .clamp(COMPANION_MIN_WIDTH, max_width);
                    if this
                        .companion_custom_width
                        .is_none_or(|prev| (prev - next).abs() >= 0.5)
                    {
                        this.companion_custom_width = Some(next);
                        this.save_study_memo(cx);
                        cx.notify();
                    }
                },
            ))
            .when(!reading_only, |body| body.child(
                column()
                    .flex_1()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .gap_0()
                    .child(
                        column()
                            .when(scroll_watch, |stack| stack.flex_none().h_auto())
                            .when(!scroll_watch, |stack| stack.flex_1().min_h(if compact_height { px(140.) } else { px(180.) }))
                            .gap_0()
                            .rounded(px(8.))
                            .overflow_hidden()
                            .bg(rgb(0x000000))
                            .child(video)
                            .child(transport),
                    )
                    .child(
                        column()
                            .flex_shrink_0()
                            .gap_0()
                            .pt(if compact_height { px(8.) } else { px(12.) })
                            .child(
                                column()
                                    .id("study-caption-reading")
                                    .test_support()
                                    .h(px(caption_reading_height))
                                    .flex_shrink_0()
                                    .relative()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.caption_reading_scroll)
                                    .vertical_scrollbar(&self.caption_reading_scroll)
                                    .when(scroll_watch, |pane| pane.on_scroll(isolate_caption_scroll(&self.caption_reading_scroll)))
                                    .child(
                                        div()
                                            .id("caption-selection")
                                            .test_support()
                                            .role(gpui_kit::accesskit::Role::Group)
                                            .accessibility_id("caption-selection")
                                            .aria_label(t("現在の字幕", "Current subtitle"))
                                            .flex_shrink_0()
                                            .min_h(px(caption_original_height))
                                            .px_1()
                                            .capture_any_mouse_down(cx.listener(
                                                move |this, event: &gpui_kit::MouseDownEvent, _, cx| {
                                                    if event.button == gpui_kit::MouseButton::Left {
                                                        this.select_text_source(
                                                            caption_source.clone(),
                                                            cx,
                                                        );
                                                    }
                                                },
                                            ))
                                            .text_size(px(28.))
                                            .line_height(gpui_kit::relative(1.4))
                                            .child(
                                                div()
                                                    .id("caption-accessible-text")
                                                    .test_support()
                                                    .role(gpui_kit::accesskit::Role::Label)
                                                    .accessibility_id("caption-accessible-text")
                                                    .aria_value(caption_text.clone())
                                                    .child(gpui_kit::base::SelectableText::new(
                                                        "caption-text",
                                                        caption_text,
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                row()
                                    .mt(px(10.))
                                    .when(scroll_watch, |row| reveal_focused_controls(row, "watch-focus-captions", &self.watch_scroll, window, cx))
                                    .justify_between()
                                    .items_end()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        row()
                                            .id("subtitle-cue-navigation")
                                            .test_support()
                                            .gap_1()
                                            .child(
                                                column()
                                                    .gap_0()
                                                    .items_center()
                                                    .child(muted(
                                                        frame
                                                            .previous
                                                            .and_then(|index| {
                                                                self.segments.get(index)
                                                            })
                                                            .map(|cue| timestamp(cue.start_ms))
                                                            .unwrap_or_else(|| "—".into()),
                                                    ))
                                                    .child(
                                                        compact_button("previous-cue")
                                                            .ghost()
                                                            .icon(IconName::ChevronLeft)
                                                            .label(t("前の字幕", "Previous"))
                                                            .tooltip(t(
                                                                "前の字幕 (P)",
                                                                "Previous subtitle (P)",
                                                            ))
                                                            .disabled(
                                                                playback_disabled
                                                                    || frame.previous.is_none(),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, event, window, cx| {
                                                                    this.restore_surface_focus_on_mouse(
                                                                        event, window, cx,
                                                                    );
                                                                    if let Some(cue) = frame
                                                                        .previous
                                                                        .and_then(|index| {
                                                                            this.segments.get(index)
                                                                        })
                                                                    {
                                                                        this.play_cues(
                                                                            vec![cue.id.clone()],
                                                                            cx,
                                                                        );
                                                                    }
                                                                },
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                button("replay-cue")
                                                    .icon(IconName::RotateCcw)
                                                    .label(if scroll_watch {
                                                        t("もう一度", "Replay")
                                                    } else {
                                                        t("この字幕をもう一度", "Replay subtitle")
                                                    })
                                                    .accessibility_label(t("この字幕をもう一度", "Replay subtitle"))
                                                    .when(scroll_watch, |button| button.h(px(32.)).px(px(9.)))
                                                    .tooltip(t(
                                                        "この字幕をもう一度 (R)",
                                                        "Replay subtitle (R)",
                                                    ))
                                                    .disabled(
                                                        playback_disabled || current.is_none(),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, event, window, cx| {
                                                            this.restore_surface_focus_on_mouse(
                                                                event, window, cx,
                                                            );
                                                            if let Some(cue) =
                                                                current.and_then(|index| {
                                                                    this.segments.get(index)
                                                                })
                                                            {
                                                                this.play_cues(
                                                                    vec![cue.id.clone()],
                                                                    cx,
                                                                );
                                                            }
                                                        },
                                                    )),
                                            )
                                            .child(
                                                column()
                                                    .gap_0()
                                                    .items_center()
                                                    .child(muted(
                                                        frame
                                                            .next
                                                            .and_then(|index| {
                                                                self.segments.get(index)
                                                            })
                                                            .map(|cue| timestamp(cue.start_ms))
                                                            .unwrap_or_else(|| "—".into()),
                                                    ))
                                                    .child(
                                                        compact_button("next-cue")
                                                            .ghost()
                                                            .icon(IconName::ChevronRight)
                                                            .label(t("次の字幕", "Next"))
                                                            .tooltip(t(
                                                                "次の字幕 (N)",
                                                                "Next subtitle (N)",
                                                            ))
                                                            .disabled(
                                                                playback_disabled
                                                                    || frame.next.is_none(),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, event, window, cx| {
                                                                    this.restore_surface_focus_on_mouse(
                                                                        event, window, cx,
                                                                    );
                                                                    if let Some(cue) = frame
                                                                        .next
                                                                        .and_then(|index| {
                                                                            this.segments.get(index)
                                                                        })
                                                                    {
                                                                        this.play_cues(
                                                                            vec![cue.id.clone()],
                                                                            cx,
                                                                        );
                                                                    }
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        row()
                                            .gap_1()
                                            .child(
                                                compact_button("caption-translation")
                                                    .ghost()
                                                    .toggled(self.show_translation)
                                                    .icon(IconName::Languages)
                                                    .accessibility_label(if self.show_translation {
                                                        t("訳を隠す", "Hide translation")
                                                    } else {
                                                        t("訳を表示", "Show translation")
                                                    })
                                                    .tooltip(if self.show_translation {
                                                        t("訳を隠す (T)", "Hide translation (T)")
                                                    } else {
                                                        t("訳を表示 (T)", "Show translation (T)")
                                                    })
                                                    .child(state_label(
                                                        translation_labels[usize::from(self.show_translation)],
                                                        &translation_labels,
                                                    ))
                                                    .on_click(cx.listener(|this, event, window, cx| {
                                                        this.restore_surface_focus_on_mouse(
                                                            event, window, cx,
                                                        );
                                                        this.show_translation =
                                                            !this.show_translation;
                                                        this.list.remeasure();
                                                        this.save_study_memo(cx);
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                button("explore-meaning")
                                                    .label(if scroll_watch { t("意味", "Meaning") } else { t("意味を調べる", "Explore meaning") })
                                                    .accessibility_label(t("意味を調べる", "Explore meaning"))
                                                    .when(scroll_watch, |button| button.h(px(32.)).px(px(9.)))
                                                    .tooltip(t(
                                                        "意味を調べる (M)",
                                                        "Explore meaning (M)",
                                                    ))
                                                    .disabled(
                                                        caption.is_none()
                                                            || self.sources.read(cx).frozen(),
                                                    )
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.open_meaning(window, cx)
                                                        },
                                                    )),
                                            )
                                            .child(
                                                button("save-phrase")
                                                    .primary()
                                                    .icon(IconName::BookmarkPlus)
                                                    .label(if scroll_watch { t("候補に残す", "Save candidate") } else { t("候補に残す", "Save as candidate") })
                                                    .accessibility_label(t("候補に残す", "Save as candidate"))
                                                    .when(scroll_watch, |button| button.h(px(32.)).px(px(9.)))
                                                    .tooltip(t(
                                                        "字幕や選んだ語句を候補に残す (S)",
                                                        "Save the subtitle or selected words as a candidate (S)",
                                                    ))
                                                    .disabled(
                                                        caption.is_none()
                                                            || self.sources.read(cx).frozen(),
                                                    )
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.capture_phrase(window, cx)
                                                        },
                                                    )),
                                            ),
                                    ),
                            )
                            .when(translation_progress > 0., |body| {
                                let row = div()
                                    .min_h(px(38. * translation_progress))
                                    .px_1()
                                    .pt(px(8. * translation_progress))
                                    .border_t_1()
                                    .border_color(cx.theme().border.opacity(translation_progress))
                                    .text_size(px(15.))
                                    .line_height(gpui_kit::relative(1.7));
                                let row = if self.show_translation {
                                    row.id("caption-translation-text")
                                        .test_support()
                                        .role(gpui_kit::accesskit::Role::Label)
                                        .accessibility_id("caption-translation-text")
                                        .aria_value(translation.clone())
                                        .child(gpui_kit::base::SelectableText::new(
                                            "caption-translation-selectable",
                                            translation,
                                        ))
                                        .into_any_element()
                                } else {
                                    // Keep wrapped text's intrinsic height while the
                                    // caption area closes; its semantic label is unmounted.
                                    row.child(translation).invisible().into_any_element()
                                };
                                body.child(div()
                                    .id("study-translation-reading")
                                    .test_support()
                                    .h(px(caption_translation_height))
                                    .flex_shrink_0()
                                    .relative()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.caption_translation_scroll)
                                    .vertical_scrollbar(&self.caption_translation_scroll)
                                    .when(scroll_watch, |pane| pane.on_scroll(isolate_caption_scroll(&self.caption_translation_scroll)))
                                    .child(row))
                            })
                            .when(!scroll_watch, |stack| stack.child(
                                div().flex_shrink_0().h(px(caption_reserved_height - caption_reading_height - caption_translation_height)),
                            )),
                    ),
            ))
            .when(companion_progress > 0., |body| body.child(companion))
            .when(!narrow && !window.is_fullscreen(), |body| {
                body.child(self.activity_rail(subtitle_panel, resized, rail_outer_width, window, cx))
            });
        let mut heading = Some(
            row()
                .id("study-chrome-heading")
                .test_support()
                .when(scroll_watch, |row| {
                    reveal_focused_controls(
                        row,
                        "watch-focus-heading",
                        &self.watch_scroll,
                        window,
                        cx,
                    )
                })
                .min_h(px(if short { 32. } else { 44. }))
                .flex_shrink_0()
                .gap(px(if short { 6. } else { 12. }))
                .when(short, |row| {
                    row.w(px((viewport_w - 560.).clamp(128., 320.)))
                })
                .child(
                    icon_button(
                        "study-back",
                        IconName::ArrowLeft,
                        t("ライブラリへ", "Back to library"),
                    )
                    .when(short, |button| button.w(px(30.)).h(px(30.)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session.update(cx, |session, cx| {
                            session.navigate(super::session::Route::Library, cx)
                        })
                    })),
                )
                .child(
                    column()
                        .flex_1()
                        .min_w(px(0.))
                        .gap_0()
                        .child(
                            div()
                                .id("study-media-title")
                                .test_support()
                                .role(gpui_kit::Role::Label)
                                .aria_value(title_text.clone())
                                .text_size(px(if short { TEXT_SUBHEADING } else { TEXT_HEADING }))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .when(short, |title| title.truncate())
                                .when(!short, |title| title.whitespace_normal())
                                .child(title_text),
                        )
                        .when(!short, |heading| {
                            heading.child(
                                div()
                                    .id("player-metadata")
                                    .test_support()
                                    .role(gpui_kit::accesskit::Role::Label)
                                    .accessibility_id("player-metadata")
                                    .aria_value(format!(
                                        "{} · {} × {}",
                                        timestamp(player.duration_ms),
                                        player.video_width,
                                        player.video_height
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(TEXT_CAPTION))
                                            .text_color(cx.theme().muted_foreground)
                                            .font_features(tabular_numbers())
                                            .child(format!(
                                                "{} / {}",
                                                language_name(
                                                    self.session
                                                        .read(cx)
                                                        .snapshot
                                                        .as_ref()
                                                        .and_then(|s| s
                                                            .media
                                                            .iter()
                                                            .find(|m| m.id == self.media_id))
                                                        .map(|m| m.learning_language.as_str())
                                                        .unwrap_or("en"),
                                                    japanese
                                                ),
                                                timestamp(player.duration_ms)
                                            )),
                                    ),
                            )
                        }),
                ),
        );
        column().id("study-watch-scroll").test_support().key_context("SurtitleStudy").track_focus(&self.focus).tab_group()
            .capture_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                if this.clear_retained_after_up
                    && gpui_kit::base::TextSelection::selected_text(window, cx)
                        .trim()
                        .is_empty()
                {
                    this.clear_retained_after_up = false;
                    this.retained_selection = None;
                }
                if event.keystroke.key == "escape" {
                    use gpui_kit::EntityInputHandler;
                    this.escape_had_preedit |= event.prefer_character_input
                        || this.search.update(cx, |input, cx| {
                            input.marked_text_range(window, cx).is_some()
                        });
                } else {
                    this.escape_had_preedit = false;
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui_kit::base::input::Escape, window, cx| {
                use gpui_kit::EntityInputHandler;
                this.escape_had_preedit |= this.search.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                });
                cx.propagate();
            }))
            .capture_key_up(cx.listener(|this, event: &gpui_kit::KeyUpEvent, _, _| {
                if event.keystroke.key == "escape" {
                    this.escape_had_preedit = false;
                }
            }))
            .on_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    let had_preedit = if event.keystroke.key == "escape" {
                        std::mem::take(&mut this.escape_had_preedit)
                    } else {
                        false
                    };
                    // Fullscreen belongs to the Study window, including when a
                    // transport control holds focus. Keep editor/IME Escape
                    // and the rate popover's first dismissal with their owners.
                    if event.keystroke.key == "escape"
                        && event.keystroke.modifiers == Default::default()
                        && !event.prefer_character_input
                        && window.is_fullscreen()
                        && !this.rate_open
                        && !this.settings_open
                        && !this.shortcuts_open
                        && !this.search.read(cx).focus_handle(cx).is_focused(window)
                    {
                        this.control("fullscreen", Some(0.), cx);
                        cx.stop_propagation();
                        return;
                    }
                    if event.keystroke.key == "escape"
                        && !event.is_held
                        && event.keystroke.modifiers == Default::default()
                        && !event.prefer_character_input
                        && !window.is_fullscreen()
                        && !this.rate_open
                        && !this.settings_open
                        && !this.shortcuts_open
                        && gpui_kit::base::active_focus_trap(window, cx).is_none()
                    {
                        use gpui_kit::EntityInputHandler;
                        let search_composing = this.search.update(cx, |input, cx| {
                            input.marked_text_range(window, cx).is_some()
                        });
                        if !had_preedit
                            && !search_composing
                            && !this.focus.is_focused(window)
                            && !this.companion_focus[this.companion_tab.order()].is_focused(window)
                        {
                            this.focus.focus(window, cx);
                            cx.stop_propagation();
                            return;
                        }
                    }
                    if !super::keyboard::page_shortcut(event, &[&this.focus, &this.companion_focus[this.companion_tab.order()]], window) {
                        return;
                    }
                    let position = this.session.read(cx).player.position_ms;
                    match event.keystroke.key.as_str() {
                        "space" if !event.is_held => {
                            this.control("toggle-pause", None, cx);
                        }
                        "left" => {
                            this.control("seek", Some(position.saturating_sub(5000) as f64), cx)
                        }
                        "right" => {
                            this.control("seek", Some(position.saturating_add(5000) as f64), cx)
                        }
                        "r" if !event.is_held => {
                            if let Some(cue) = this
                                .current_caption(cx)
                                .and_then(|index| this.segments.get(index))
                            {
                                this.play_cues(vec![cue.id.clone()], cx);
                            } else {
                                return;
                            }
                        }
                        "p" if !event.is_held => {
                            let frame = this.captions.at(position);
                            if let Some(cue) = frame
                                .previous
                                .and_then(|index| this.segments.get(index))
                            {
                                this.play_cues(vec![cue.id.clone()], cx);
                            } else {
                                return;
                            }
                        }
                        "n" if !event.is_held => {
                            let frame = this.captions.at(position);
                            if let Some(cue) = frame
                                .next
                                .and_then(|index| this.segments.get(index))
                            {
                                this.play_cues(vec![cue.id.clone()], cx);
                            } else {
                                return;
                            }
                        }
                        "l" if !event.is_held => {
                            this.loop_selection(cx);
                        }
                        "t" if !event.is_held => {
                            this.show_translation = !this.show_translation;
                            this.list.remeasure();
                            this.save_study_memo(cx);
                            cx.notify();
                        }
                        "m" if !event.is_held => {
                            if this.current_caption(cx).is_some() || !this.selected.is_empty() {
                                this.open_meaning(window, cx);
                            } else {
                                return;
                            }
                        }
                        "s" if !event.is_held => {
                            if this.current_caption(cx).is_some() || !this.selected.is_empty() {
                                if this.companion_open && this.companion_tab == CompanionTab::Meaning {
                                    this.edit_meaning("phrase", cx);
                                } else {
                                    this.capture_phrase(window, cx);
                                }
                            } else {
                                return;
                            }
                        }
                        "b" if !event.is_held => this.session.update(cx, |session,cx|session.navigate(super::session::Route::Cards,cx)),
                        "[" => this.step_rate(-0.05, window, cx),
                        "]" => this.step_rate(0.05, window, cx),
                        "f" if !event.is_held
                            && this.playback_ready(cx)
                            && !this.sources.read(cx).frozen() =>
                        {
                            this.control("fullscreen", None, cx);
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }),
            )
            .size_full()
            .when(scroll_watch, |body| body.relative().overflow_y_scroll().track_scroll(&self.watch_scroll).vertical_scrollbar(&self.watch_scroll))
            .when(compact_height, |root| root.px_4().pt_2().pb_2().gap_2())
            .when(!compact_height, |root| root.px_6().pt_3().pb_4().gap_4())
            .bg(cx.theme().background)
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
                                            this.retained_selection =
                                                this.selection_source.clone().map(|id| (id, live));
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
                                            this.retained_selection =
                                                this.selection_source.clone().map(|id| (id, live));
                                            this.clear_retained_after_up = false;
                                            if this.selection_source.is_some() {
                                                if this.follow {
                                                    this.follow = false;
                                                    this.save_study_memo(cx);
                                                }
                                                if !this.session.read(cx).player.paused {
                                                    this.control("pause", None, cx);
                                                }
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
                                    let _ = up_entity.update(cx, |this, _| {
                                        if !live.is_empty() {
                                            this.retained_selection =
                                                this.selection_source.clone().map(|id| (id, live));
                                            this.clear_retained_after_up = false;
                                        } else if this.retained_selection.is_some() {
                                            this.clear_retained_after_up = true;
                                        }
                                    });
                                } else {
                                    let _ = up_entity.update(cx, |this, _| {
                                        if !live.is_empty() {
                                            this.retained_selection =
                                                this.selection_source.clone().map(|id| (id, live));
                                            this.clear_retained_after_up = false;
                                        } else if this.clear_retained_after_up {
                                            this.clear_retained_after_up = false;
                                            this.retained_selection = None;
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
            .when(self.rebind_request.is_some(),|body|body.child(row().p_3().flex_wrap()
                .child(div().flex_1().child(t("AI依頼の新しい出典を選んでください。モデル設定と入力は保持されています。","Select new source subtitles for the saved AI request.")))
                .child(button("confirm-ai-source").primary().label(t("選択した字幕を使う","Use selected subtitles")).disabled(self.selected.is_empty()||self.sources.read(cx).frozen()).on_click(cx.listener(|this,_,_,cx|this.confirm_ai_source(cx))))
                .child(button("cancel-ai-rebind").label(t("選び直しを終了","Cancel reselection")).on_click(cx.listener(|this,_,_,cx|{this.rebind_request=None;cx.notify();})))))
            .when(!short || self.activity_visible, |body| body.child(heading.take().unwrap()))
            .children(motion_controls::collapsible_reveal(
                "study-captured-bar-reveal",
                (self.captured.is_some() || self.already_captured).then(|| {
                    row()
                        .flex_none()
                        .flex_wrap()
                        .gap_2()
                        .when(scroll_watch, |row| {
                            reveal_focused_controls(
                                row,
                                "watch-focus-feedback",
                                &self.watch_scroll,
                                window,
                                cx,
                            )
                        })
                        .child(muted(if self.already_captured {
                            t("保存済み", "Already saved")
                        } else {
                            t("候補に残しました", "Candidate saved")
                        }))
                        .child(
                            compact_button("open-candidate-notebook")
                                .ghost()
                                .label(t("学習ノートを開く (B)", "Open notebook (B)"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.session.update(cx, |session, cx| {
                                        session.navigate(super::session::Route::Cards, cx)
                                    })
                                })),
                        )
                        .when(self.captured.is_some(), |actions| {
                            actions.child(
                                compact_button("undo-save-candidate")
                                    .label(t("取り消す", "Undo"))
                                    .disabled(self.capturing || self.sources.read(cx).frozen())
                                    .on_click(cx.listener(|this, _, _, cx| this.undo_capture(cx))),
                            )
                        })
                        .into_any_element()
                }),
                resized,
                window,
                cx,
            ))
            .when(narrow && !self.activity_visible, |body| body.child(row().flex_none().items_center().gap_2()
                .when(viewport_w < 720., |row| row.flex_wrap())
                .when(scroll_watch, |row| reveal_focused_controls(row, "watch-focus-tabs", &self.watch_scroll, window, cx))
                .when(short, |row| row.child(heading.take().unwrap()))
                .child(row().gap_1().flex_wrap()
                .child(compact_button("study-narrow-watch").toggled(!reading_only).when(!reading_only, |button| button.primary()).label(t("視聴", "Watch"))
                    .on_click(cx.listener(|this,_,window,cx| this.close_companion(window,cx))))
                .children([
                    ("study-rail-transcript", CompanionTab::Transcript, t("字幕", "Transcript")),
                    ("study-rail-transcription", CompanionTab::Transcription, if self.embedded_ai.is_some() { t("AI依頼", "AI request") } else { t("文字起こし", "Transcription") }),
                    ("study-rail-suggestions", CompanionTab::Suggestions, t("AIの提案", "Suggestions")),
                    ("study-rail-tools", CompanionTab::Tools, t("教材管理", "Tools")),
                ].into_iter().map(|(id,tab,label)|compact_button(id).accessibility_id(id).toggled(reading_only && self.companion_tab == tab).when(reading_only && self.companion_tab == tab, |button| button.primary()).label(label)
                    .on_click(cx.listener(move|this,_,window,cx|this.select_companion(tab,window,cx))))))))
            .child(content)
            .when_some(
                self.load_error
                    .clone()
                    .filter(|_| !(short && reading_only)),
                |body, error| {
                    body.child(
                        row()
                            .id("study-load-error")
                            .test_support()
                            .when(scroll_watch, |row| {
                                reveal_focused_controls(
                                    row,
                                    "watch-focus-load-error",
                                    &self.watch_scroll,
                                    window,
                                    cx,
                                )
                            })
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div().flex_1().min_w(px(0.)).child(
                                    Alert::error("study-load-error-alert", error).small(),
                                ),
                            )
                            .child(
                                button("reselect-media-file")
                                    .label(t("ファイルを再指定", "Reselect file"))
                                    .disabled(self.sources.read(cx).frozen())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let id = this.media_id.clone();
                                        this.session
                                            .update(cx, |session, cx| session.manage_media(id, cx));
                                    })),
                            )
                            .child(
                                button("retry-media-load")
                                    .label(t("読み込みを再試行", "Retry loading"))
                                    .disabled(self.sources.read(cx).frozen())
                                    .on_click(cx.listener(|this, _, _, cx| this.load_media(cx))),
                            ),
                    )
                },
            )
            .when_some(
                self.error.clone().or_else(|| {
                    player
                        .error
                        .clone()
                        .filter(|err| self.dismissed_player_error.as_ref() != Some(err))
                }),
                |body, error| {
                    let dismiss_player = self.error.is_none().then(|| error.clone());
                    body.child(
                        row()
                            .id("study-error-banner")
                            .test_support()
                            .when(scroll_watch, |row| {
                                reveal_focused_controls(
                                    row,
                                    "watch-focus-error",
                                    &self.watch_scroll,
                                    window,
                                    cx,
                                )
                            })
                            .items_center()
                            .gap_2()
                            .child(
                                div().flex_1().min_w(px(0.)).child(
                                    Alert::error("study-error-alert", error).small(),
                                ),
                            )
                            .child(
                                icon_button(
                                    "dismiss-study-error",
                                    IconName::X,
                                    t("閉じる", "Dismiss"),
                                )
                                .w(px(30.))
                                .h(px(30.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.error = None;
                                    if let Some(player_err) = &dismiss_player {
                                        this.dismissed_player_error = Some(player_err.clone());
                                    }
                                    cx.notify();
                                })),
                            ),
                    )
                },
            )
    }
}
