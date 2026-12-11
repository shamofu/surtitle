// SPDX-License-Identifier: GPL-3.0-or-later
use super::{
    editors::FlushFuture,
    import::{self, ImportWorkspace},
    session::{Route, Session, UiEvent},
    style::*,
};
use crate::application::ai::AppSnapshot;
use gpui_kit::Focusable;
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
    input::{Input, InputEvent, InputState},
    popover::Popover,
    progress::Progress,
};
use gpui_kit::{
    Anchor, AppContext, Context, Entity, ExternalPaths, FocusHandle, FontWeight, MouseButton,
    Pixels, SharedString, Subscription, TextRun, Window, canvas, div, prelude::*, px,
};
use std::{collections::HashMap, sync::Arc};

const LIBRARY_PADDING: f32 = 24.;
const LIBRARY_BORDER: f32 = 2.;
const DIRECT_ACTIONS_MIN_VIEWPORT: f32 = 850.;
const HEADER_GAP: f32 = 16.;
const HEADER_LEAD_MIN_WIDTH: f32 = 210.;
const ACTION_GAP: f32 = 8.;
const SEARCH_WIDTH: f32 = 238.;
const FILTER_CONTROLS_WIDTH: f32 = 500.;
const FILTER_CONTROLS_WRAP_WIDTH: f32 = 360.;
const MAX_RESUME_CARDS: usize = 3;
const DROP_HINT: [&str; 2] = [
    "Drop video or audio files here to add them.",
    "動画・音声ファイルをここへドロップして追加できます。",
];
const OPEN_MEDIA: [&str; 2] = ["Open video or audio", "動画・音声を開く"];

#[derive(Clone, Copy)]
enum ToolbarAction {
    Backups,
    Import,
}

enum ToolbarModal {
    Requested(ToolbarAction),
    Open(ToolbarAction),
}

impl ToolbarAction {
    const ALL: [Self; 2] = [Self::Backups, Self::Import];

    fn labels(self) -> [&'static str; 2] {
        match self {
            Self::Backups => ["Backups & export", "バックアップ・書き出し"],
            Self::Import => ["Import options", "取り込み設定・一括追加"],
        }
    }

    fn button(self, ja: bool) -> Button {
        let (id, accessibility_id, icon) = match self {
            Self::Backups => (
                "library-transfer",
                "library-your-data",
                IconName::ArrowDownToLine,
            ),
            Self::Import => ("open-import", "library-add-media", IconName::Plus),
        };
        button(id)
            .ghost()
            .icon(icon)
            .label(self.labels()[usize::from(ja)])
            .accessibility_id(accessibility_id)
    }
}

fn direct_toolbar_width(window: &Window, has_open_action: bool) -> Pixels {
    let font = window.text_style().font();
    let measure = |label: &'static str, font_size, weight| {
        window
            .text_system()
            .layout_line(
                label,
                font_size,
                &[TextRun {
                    len: label.len(),
                    font: gpui_kit::Font {
                        weight,
                        ..font.clone()
                    },
                    ..Default::default()
                }],
                None,
            )
            .width
            .ceil()
    };
    // Kit's medium Button uses a 0.875rem label, a 1rem icon and a 0.5rem gap.
    let action_width = |label| {
        measure(label, window.rem_size() * 0.875, FontWeight::MEDIUM)
            + window.rem_size() * 1.5
            + px(28.)
    };
    (0..DROP_HINT.len())
        .map(|locale| {
            let hint =
                measure(DROP_HINT[locale], px(TEXT_CAPTION), FontWeight::NORMAL) + px(14. + 8.);
            let secondary = ToolbarAction::ALL
                .into_iter()
                .map(|action| action_width(action.labels()[locale]))
                .sum::<Pixels>();
            let primary = if has_open_action {
                px(ACTION_GAP) + action_width(OPEN_MEDIA[locale])
            } else {
                px(0.)
            };
            hint + px(HEADER_GAP + ACTION_GAP) + secondary + primary
        })
        .max()
        .unwrap_or_default()
}

struct LibraryProjection {
    snapshot: Arc<AppSnapshot>,
    search_titles: Vec<String>,
    focus: Arc<[FocusHandle]>,
    resume: Vec<usize>,
    broken: Vec<usize>,
}

impl LibraryProjection {
    fn new(snapshot: Arc<AppSnapshot>, previous: Option<&Self>, cx: &gpui_kit::App) -> Self {
        let previous_focus: HashMap<_, _> = previous
            .into_iter()
            .flat_map(|projection| {
                projection
                    .snapshot
                    .media
                    .iter()
                    .zip(projection.focus.iter())
            })
            .map(|(media, focus)| (media.id.as_str(), focus))
            .collect();
        let mut search_titles = Vec::with_capacity(snapshot.media.len());
        let mut focus = Vec::with_capacity(snapshot.media.len());
        let mut resume = Vec::new();
        let mut broken = Vec::new();
        for (index, media) in snapshot.media.iter().enumerate() {
            search_titles.push(media.title.to_lowercase());
            focus.push(
                previous_focus
                    .get(media.id.as_str())
                    .map_or_else(|| cx.focus_handle(), |handle| (*handle).clone()),
            );
            if matches!(media.status.as_str(), "missing" | "error") {
                broken.push(index);
            }
            if media.status == "ready"
                && media.last_position_ms > 0
                && (media.duration_ms == 0 || media.last_position_ms < media.duration_ms)
            {
                resume.push(index);
            }
        }
        let recent: HashMap<_, _> = snapshot
            .recently_watched
            .iter()
            .enumerate()
            .map(|(rank, id)| (id, rank))
            .collect();
        resume.sort_by_key(|&index| {
            recent
                .get(&snapshot.media[index].id)
                .copied()
                .unwrap_or(usize::MAX)
        });
        resume.truncate(MAX_RESUME_CARDS);
        Self {
            snapshot,
            search_titles,
            focus: focus.into(),
            resume,
            broken,
        }
    }

    fn matching_rows(&self, kind: &str, query: &str) -> Arc<[usize]> {
        self.snapshot
            .media
            .iter()
            .zip(&self.search_titles)
            .enumerate()
            .filter_map(|(index, (media, title))| {
                ((kind == "all" || media.kind == kind) && title.contains(query)).then_some(index)
            })
            .collect()
    }
}

pub(crate) struct LibraryView {
    session: Entity<Session>,
    search: Entity<InputState>,
    primary_focus: gpui_kit::FocusHandle,
    kind: &'static str,
    imports: Entity<ImportWorkspace>,
    error: Option<String>,
    projection: Option<LibraryProjection>,
    row_filter: Option<(&'static str, SharedString)>,
    list: gpui_kit::ListState,
    rows: Arc<[usize]>,
    row_ids: Vec<String>,
    #[cfg(test)]
    rendered_media_rows: std::rc::Rc<std::cell::Cell<usize>>,
    #[cfg(test)]
    projected_search_titles: usize,
    viewport_size: Option<gpui_kit::Size<gpui_kit::Pixels>>,
    content_width: Option<Pixels>,
    more_open: bool,
    more_focus: FocusHandle,
    more_content_focus: FocusHandle,
    backups_focus: FocusHandle,
    toolbar_modal: Option<ToolbarModal>,
    _subscriptions: Vec<Subscription>,
}
impl LibraryView {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let imports = cx.new(|cx| ImportWorkspace::new(session.clone(), cx));
        let search_placeholder = session.read(cx).text("タイトルで検索", "Search titles");
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(search_placeholder));
        let changed = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let snapshot = cx.subscribe_in(&session, window, |this, _, event: &UiEvent, window, cx| {
            if matches!(event, UiEvent::Snapshot) {
                let placeholder = this
                    .session
                    .read(cx)
                    .text("タイトルで検索", "Search titles");
                this.search.update(cx, |search, cx| {
                    search.set_placeholder(placeholder, window, cx)
                });
                cx.notify();
            }
        });
        let modal_changes = cx.observe(&session, |this, session, cx| {
            if session.read(cx).modal_open
                && let Some(ToolbarModal::Requested(action)) = this.toolbar_modal
            {
                this.toolbar_modal = Some(ToolbarModal::Open(action));
            }
            if this.more_open || this.toolbar_modal.is_some() {
                cx.notify();
            }
        });
        let import_changes = cx.observe(&imports, |_, _, cx| cx.notify());
        // The first Tab needs a dispatch path while the Library snapshot loads.
        // The same handle belongs to Continue or Open once the data arrives.
        let primary_focus = cx.focus_handle();
        primary_focus.focus(window, cx);
        Self {
            session,
            search,
            primary_focus,
            kind: "all",
            imports,
            error: None,
            projection: None,
            row_filter: None,
            list: gpui_kit::ListState::new(0, gpui_kit::ListAlignment::Top, px(600.)),
            rows: Arc::default(),
            row_ids: Vec::new(),
            #[cfg(test)]
            rendered_media_rows: Default::default(),
            #[cfg(test)]
            projected_search_titles: 0,
            viewport_size: None,
            content_width: None,
            more_open: false,
            more_focus: cx.focus_handle(),
            more_content_focus: cx.focus_handle(),
            backups_focus: cx.focus_handle(),
            toolbar_modal: None,
            _subscriptions: vec![changed, snapshot, modal_changes, import_changes],
        }
    }
    #[allow(dead_code)]
    pub(super) fn imports(&self) -> &Entity<ImportWorkspace> {
        &self.imports
    }
    pub fn flush(&mut self, cx: &mut Context<Self>) -> FlushFuture {
        self.imports.read(cx).flush()
    }
    pub fn freeze(&mut self, frozen: bool, cx: &mut Context<Self>) {
        self.imports
            .update(cx, |imports, cx| imports.freeze(frozen, cx));
    }
    pub fn invalidate_after_restore(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.imports
            .update(cx, |imports, cx| imports.invalidate_after_restore(cx))?;
        self.projection = None;
        self.row_filter = None;
        self.rows = Arc::default();
        self.row_ids.clear();
        self.list.reset(0);
        cx.notify();
        Ok(())
    }
    pub fn reload_after_discard(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.imports
            .update(cx, |imports, cx| imports.reload_after_discard(cx))
    }
    pub fn open_import(&mut self, cx: &mut Context<Self>) {
        if self.imports.read(cx).view().frozen {
            return;
        }
        self.error = None;
        self.session
            .update(cx, |session, cx| session.open_import(cx));
        cx.notify();
    }
    pub(super) fn watch_files(&mut self, paths: Option<Vec<String>>, cx: &mut Context<Self>) {
        if self.imports.read(cx).view().frozen {
            return;
        }
        self.open_import(cx);
        let imports = self.imports.clone();
        // The modal subscribes to WatchFiles when it handles OpenImport.
        cx.defer(move |cx| {
            imports.update(cx, |imports, cx| {
                if !imports.view().frozen {
                    cx.emit(import::WatchFiles(paths));
                }
            });
        });
    }
    fn reset_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.kind = "all";
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.search.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn sync_rows(
        &mut self,
        snapshot: Option<&Arc<AppSnapshot>>,
        search: SharedString,
        cx: &gpui_kit::App,
    ) {
        let snapshot_changed = match (self.projection.as_ref(), snapshot) {
            (Some(previous), Some(current)) => !Arc::ptr_eq(&previous.snapshot, current),
            (None, None) => false,
            _ => true,
        };
        let filter = (self.kind, search);
        if !snapshot_changed && self.row_filter.as_ref() == Some(&filter) {
            return;
        }
        if snapshot_changed {
            self.projection = snapshot
                .cloned()
                .map(|snapshot| LibraryProjection::new(snapshot, self.projection.as_ref(), cx));
            #[cfg(test)]
            if let Some(projection) = &self.projection {
                self.projected_search_titles += projection.search_titles.len();
            }
        }
        let (rows, row_ids) = self.projection.as_ref().map_or_else(
            || (Arc::default(), Vec::new()),
            |projection| {
                let rows = projection.matching_rows(self.kind, &filter.1.to_lowercase());
                let row_ids = rows
                    .iter()
                    .map(|&index| projection.snapshot.media[index].id.clone())
                    .collect();
                (rows, row_ids)
            },
        );
        if self.row_ids != row_ids {
            let anchor = self.list.logical_scroll_top();
            self.list.splice_focusable(
                0..self.list.item_count(),
                self.projection.iter().flat_map(|projection| {
                    rows.iter()
                        .map(|&index| Some(projection.focus[index].clone()))
                }),
            );
            self.list.scroll_to(
                retained_anchor(&self.row_ids, anchor.item_ix, &row_ids)
                    .map(|index| gpui_kit::ListOffset {
                        item_ix: index,
                        offset_in_item: anchor.offset_in_item,
                    })
                    .unwrap_or_default(),
            );
        } else if snapshot_changed {
            self.list.remeasure_items(0..rows.len());
        }
        self.rows = rows;
        self.row_ids = row_ids;
        self.row_filter = Some(filter);
    }

    fn move_row_focus(&self, index: usize, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.rows.len() - 1;
        let target = match key {
            "up" => index.saturating_sub(1),
            "down" => (index + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        if matches!(key, "home" | "end") || self.list.bounds_for_item(target).is_none() {
            self.list.scroll_to(gpui_kit::ListOffset {
                item_ix: target,
                offset_in_item: px(0.),
            });
        } else {
            self.list.scroll_to_reveal_item(target);
        }
        if let Some(projection) = &self.projection {
            projection.focus[self.rows[target]].focus(window, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn toolbar_focus(&self, action: ToolbarAction, compact: bool) -> &FocusHandle {
        match action {
            ToolbarAction::Backups if !compact => &self.backups_focus,
            _ => &self.more_focus,
        }
    }

    fn activate_toolbar_action(
        &mut self,
        action: ToolbarAction,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.read(cx).modal_open || self.imports.read(cx).view().frozen {
            return;
        }
        self.toolbar_focus(action, compact).focus(window, cx);
        self.toolbar_modal = Some(ToolbarModal::Requested(action));
        match action {
            ToolbarAction::Backups => self
                .session
                .update(cx, |session, cx| session.request_transfer(cx)),
            ToolbarAction::Import => self.open_import(cx),
        }
    }

    fn more_menu(&self, ja: bool, disabled: bool, cx: &Context<Self>) -> impl IntoElement {
        let label = if ja { "その他" } else { "More" };
        let trigger = button("library-more")
            .ghost()
            .icon(IconName::Ellipsis)
            .label(label)
            .accessibility_id("library-more")
            .aria_expanded(!disabled && self.more_open)
            .disabled(disabled)
            .track_focus(&self.more_focus);
        if disabled {
            return trigger.into_any_element();
        }
        let owner = cx.weak_entity();
        let more_focus = self.more_focus.clone();
        let content_focus = self.more_content_focus.clone();
        Popover::new("library-more-popover")
            .anchor(Anchor::TopRight)
            .open(self.more_open)
            .track_focus(&content_focus)
            .on_open_change({
                let owner = owner.clone();
                move |open, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.more_open = *open
                            && !this.session.read(cx).modal_open
                            && !this.imports.read(cx).view().frozen;
                        cx.notify();
                    });
                }
            })
            .trigger(
                trigger
                    .on_click(cx.listener(|this, event, window, cx| {
                        // Pointer presses are handled by Popover. Button also exposes
                        // activation through Space and accessibility's default action.
                        if !matches!(event, gpui_kit::ClickEvent::Mouse(_))
                            && !this.more_open
                            && !this.session.read(cx).modal_open
                            && !this.imports.read(cx).view().frozen
                        {
                            this.more_focus.focus(window, cx);
                            this.more_open = true;
                            cx.notify();
                        }
                    }))
                    .capture_any_mouse_down(move |event, window, cx| {
                        if event.button == MouseButton::Left {
                            more_focus.focus(window, cx);
                        }
                    }),
            )
            .content(move |_, _, cx| {
                column()
                    .id("library-more-actions")
                    .role(gpui_kit::Role::Group)
                    .aria_label(if ja {
                        "作品の操作"
                    } else {
                        "Library actions"
                    })
                    .track_focus(&content_focus)
                    .gap(px(4.))
                    .children(ToolbarAction::ALL.map(|action| {
                        let owner = owner.clone();
                        action.button(ja).w_full().on_click(cx.listener(
                            move |state, _, window, cx| {
                                state.dismiss(window, cx);
                                let _ = owner.update(cx, |this, cx| {
                                    this.activate_toolbar_action(action, true, window, cx);
                                });
                            },
                        ))
                    }))
            })
            .into_any_element()
    }

    fn measure_content_width(&self, cx: &Context<Self>) -> impl IntoElement {
        let previous = self.content_width;
        let owner = cx.weak_entity();
        canvas(
            move |bounds, window, cx| {
                let width = bounds.size.width;
                if previous != Some(width) {
                    window.defer(cx, move |_, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            if this.content_width != Some(width) {
                                this.content_width = Some(width);
                                cx.notify();
                            }
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h_0()
    }
    #[cfg(test)]
    pub(super) fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.error = error;
        cx.notify();
    }

    #[cfg(test)]
    pub(super) fn list_observation_for_test(&self) -> (gpui_kit::ListState, usize, usize) {
        (
            self.list.clone(),
            self.rendered_media_rows.get(),
            self.projected_search_titles,
        )
    }
}
impl Render for LibraryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session.read(cx);
        let ja = session.text("ja", "en") == "ja";
        let t = move |j: &'static str, e: &'static str| if ja { j } else { e };
        let snapshot = session.snapshot.clone();
        let search = self.search.read(cx).value();
        let filtering = !search.is_empty() || self.kind != "all";
        self.sync_rows(snapshot.as_ref(), search.clone(), cx);
        let viewport = window.viewport_size();
        let resized = self
            .viewport_size
            .is_some_and(|previous| previous != viewport);
        self.viewport_size = Some(viewport);
        let horizontal_insets = px(2. * LIBRARY_PADDING);
        let viewport_content_width = (viewport.width - horizontal_insets).max(px(0.));
        let available_width = self
            .content_width
            .unwrap_or(viewport_content_width)
            .min(viewport_content_width);
        let pane_width = available_width + horizontal_insets;
        let content_width = available_width.min(px(WORKSPACE_MAX_WIDTH));
        let max_resume = if pane_width >= px(1440.) {
            MAX_RESUME_CARDS
        } else if pane_width >= px(1000.) {
            2
        } else {
            1
        };
        let modal_open = session.modal_open;
        let total = self.rows.len();
        let overall = snapshot.as_ref().map_or(0, |snapshot| snapshot.media.len());
        let render_rows = self
            .projection
            .as_ref()
            .filter(|_| total > 0)
            .map(|projection| {
                (
                    projection.snapshot.clone(),
                    self.rows.clone(),
                    projection.focus.clone(),
                )
            });
        let compact_toolbar = viewport.width < px(DIRECT_ACTIONS_MIN_VIEWPORT)
            || content_width < direct_toolbar_width(window, overall > 0);
        let loading = session.snapshot.is_none() && session.error.is_none();
        let failed = session.error.clone();
        let has_snapshot = session.snapshot.is_some();
        let model = self.session.clone();
        let surfaces = super::style::surfaces(cx);
        let theme = cx.theme();
        let background = theme.background;
        let foreground = theme.foreground;

        let subdued = theme.muted_foreground;
        let accent = theme.primary;
        let accent_soft = theme.accent;
        let hover = theme.list_hover;
        let danger = theme.danger;
        let transparent = theme.transparent;
        let imports = self.imports.read(cx).view();
        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let actions_disabled = imports.frozen || modal_open;
        let return_from_more = self.more_open
            && (actions_disabled || !compact_toolbar || resized)
            && self.more_content_focus.contains_focused(window, cx);
        if actions_disabled || !compact_toolbar || resized {
            self.more_open = false;
        }
        let spacious = pane_width >= px(1600.);
        if !modal_open {
            let toolbar_action = match self.toolbar_modal {
                Some(ToolbarModal::Open(action)) if !resized => {
                    self.toolbar_modal = None;
                    Some(action)
                }
                _ => None,
            };
            let has_toolbar_focus =
                self.more_focus.is_focused(window) || self.backups_focus.is_focused(window);
            let focus = if actions_disabled && (return_from_more || has_toolbar_focus) {
                Some(self.search.read(cx).focus_handle(cx))
            } else if let Some(action) = toolbar_action.filter(|_| has_toolbar_focus) {
                Some(self.toolbar_focus(action, compact_toolbar).clone())
            } else if return_from_more || (compact_toolbar && self.backups_focus.is_focused(window))
            {
                Some(self.more_focus.clone())
            } else {
                None
            };
            if let Some(focus) = focus.filter(|focus| !focus.is_focused(window)) {
                cx.defer_in(window, move |this, window, cx| {
                    if !this.session.read(cx).modal_open {
                        focus.focus(window, cx);
                    }
                });
            }
        }

        let row_tone = gpui_kit::component::button::ButtonCustomVariant::new(cx)
            .color(surfaces.card)
            .foreground(foreground)
            .hover(hover)
            .active(accent_soft);
        let continuing_items: Vec<_> = self
            .projection
            .iter()
            .flat_map(|projection| {
                projection
                    .resume
                    .iter()
                    .take(max_resume)
                    .map(|&index| &projection.snapshot.media[index])
            })
            .map(|media| {
                let fill = (media.duration_ms > 0).then(|| {
                    super::motion_controls::progress(
                        format!("library-resume-progress-{}-{}", media.id, media.duration_ms),
                        (media.last_position_ms as f32 / media.duration_ms as f32).clamp(0., 1.),
                        window,
                        cx,
                    )
                });
                (media, fill)
            })
            .collect();
        let has_resume = !continuing_items.is_empty();
        let broken_media = self.projection.as_ref().and_then(|projection| {
            let first = *projection.broken.first()?;
            Some((&projection.snapshot.media[first], projection.broken.len()))
        });
        let broken_banner = super::motion_controls::collapsible_reveal(
            "library-broken-banner-reveal",
            broken_media.map(|(first, count)| {
                let first_id = first.id.clone();
                let message = if count == 1 {
                    if ja {
                        format!(
                            "「{}」のファイルが見つからないか読み込めません。",
                            first.title
                        )
                    } else {
                        format!("\"{}\" is missing or could not be loaded.", first.title)
                    }
                } else if ja {
                    format!("{} 件の教材ファイルが見つからないか読み込めません。", count)
                } else {
                    format!("{} media files are missing or could not be loaded.", count)
                };
                row()
                    .id("library-broken-media-banner")
                    .test_support()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div().flex_1().min_w(px(0.)).child(
                            Alert::warning("library-media-issues", message)
                                .title(t("ファイルを確認してください", "Check media files")),
                        ),
                    )
                    .child(
                        compact_button("library-fix-media")
                            .icon(IconName::Settings2)
                            .label(t("教材を確認", "Fix media"))
                            .disabled(imports.frozen)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id = first_id.clone();
                                this.session.update(cx, |session, cx| {
                                    session.manage_media(id, cx);
                                });
                            })),
                    )
                    .into_any_element()
            }),
            resized,
            window,
            cx,
        );
        let imports_busy_banner = super::motion_controls::collapsible_reveal(
            "library-imports-busy-reveal",
            imports.busy.then(|| {
                muted(t(
                    "ファイルを追加中です。追加画面を閉じても処理は続きます。",
                    "Files are being added. Work continues when the import dialog closes.",
                ))
                .flex_shrink_0()
                .into_any_element()
            }),
            resized,
            window,
            cx,
        );
        let error_banner = super::motion_controls::collapsible_reveal(
            "library-error-banner-reveal",
            self.error.clone().map(|error| {
                row()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .child(Alert::error("library-error-alert", error).small()),
                    )
                    .child(
                        icon_button(
                            "dismiss-library-error",
                            IconName::X,
                            t("エラーを閉じる", "Dismiss error"),
                        )
                        .size(px(28.))
                        .accessibility_id("dismiss-library-error")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.error = None;
                            cx.notify();
                        })),
                    )
                    .into_any_element()
            }),
            resized,
            window,
            cx,
        );
        let refresh_warning_banner =
            super::motion_controls::collapsible_reveal(
                "library-refresh-warning-reveal",
                (has_snapshot && failed.is_some()).then(|| {
                    row()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(12.))
                    .child(div().flex_1().min_w(px(0.)).child(
                        Alert::warning(
                            "library-refresh-warning",
                            t(
                                "更新できませんでした。読み込み済みの教材は利用できます。",
                                "Refresh failed. Your loaded materials are still available.",
                            ),
                        )
                        .small(),
                    ))
                    .child(
                        compact_button("retry-library-refresh")
                            .label(t("再試行", "Retry"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.session.update(cx, |session, cx| session.refresh(cx))
                            })),
                    )
                    .into_any_element()
                }),
                resized,
                window,
                cx,
            );
        let pane = column()
            .id("library-view")
            .when(loading, |body| body.track_focus(&self.primary_focus))
            .size_full()
            .min_h(px(0.))
            .px(px(LIBRARY_PADDING - LIBRARY_BORDER))
            .pt(px(if spacious { 28. } else { 20. }))
            .pb(px(LIBRARY_PADDING))
            .bg(background)
            .text_color(foreground)
            .border(px(LIBRARY_BORDER))
            .border_color(transparent)
            .on_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    if !this.session.read(cx).modal_open
                        && !event.is_held
                        && (event.keystroke.modifiers.control || event.keystroke.modifiers.platform)
                        && !event.keystroke.modifiers.alt
                        && !event.keystroke.modifiers.shift
                        && event.keystroke.key == "f"
                    {
                        this.search.read(cx).focus_handle(cx).focus(window, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .when(!modal_open, |body| {
                body.drag_over::<ExternalPaths>(|style, _, _, cx| {
                    style.border_2().border_color(cx.theme().primary)
                })
                .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                    if this.session.read(cx).modal_open || this.imports.read(cx).view().frozen {
                        return;
                    }
                    this.watch_files(
                        Some(
                            paths
                                .paths()
                                .iter()
                                .map(|path| path.to_string_lossy().into_owned())
                                .collect(),
                        ),
                        cx,
                    );
                }))
            });
        let content = column().w_full().max_w(px(WORKSPACE_MAX_WIDTH))
            .mx_auto().flex_1().min_h_0().gap(px(18.))
            .child(row().id("library-header").test_support().relative().w_full().flex_shrink_0()
                .flex_wrap().justify_between().items_end().gap(px(HEADER_GAP))
                .child(
                column().flex_1().min_w(content_width.min(px(HEADER_LEAD_MIN_WIDTH)))
                    .gap(px(4.)).child(title("library-title", t("作品", "Library")).test_support())
                    .child(row().gap(px(8.)).text_color(subdued).text_size(px(TEXT_CAPTION))
                        .child(Icon::new(IconName::Upload).size(px(14.)).flex_shrink_0())
                        .child(div().min_w_0().child(DROP_HINT[usize::from(ja)])))
            ).child(
                row().flex_wrap().max_w_full().gap(px(ACTION_GAP))
                    .when(compact_toolbar, |actions| actions.child(self.more_menu(ja, actions_disabled, cx)))
                    .when(!compact_toolbar, |actions| actions.children(ToolbarAction::ALL.map(|action| {
                        action.button(ja)
                            .track_focus(self.toolbar_focus(action, false))
                            .disabled(actions_disabled)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_toolbar_action(action, false, window, cx);
                            }))
                    })))
                    .when(overall > 0, |actions| actions.child(button("library-watch-file").primary().icon(IconName::Play)
                        .when(!has_resume, |button| button.track_focus(&self.primary_focus))
                        .label(OPEN_MEDIA[usize::from(ja)])
                        .disabled(actions_disabled)
                        .on_click(cx.listener(|this, _, _, cx| this.watch_files(None, cx)))))
            ))
            .when_some(broken_banner, |body, banner| body.child(banner))
            .when_some(imports_busy_banner, |body, banner| body.child(banner))
            .when(!continuing_items.is_empty(), |body| body.child(
                column().flex_shrink_0().gap(px(10.)).child(section_title(t("視聴途中", "Continue watching")))
                    .child(div().grid().grid_cols(max_resume as u16).w_full().gap(px(12.))
                        .children(continuing_items.into_iter().enumerate().map(|(idx, (media, progress_fill))| {
                            let id = media.id.clone();
                            let progress_id = media.id.clone();
                            Button::new(SharedString::from(format!("resume-{id}"))).when(idx == 0, |button| button.track_focus(&self.primary_focus)).custom(row_tone).surface_colors(surfaces.card, hover, accent_soft).hover_border_color(accent.opacity(0.5))
                                .w_full().min_w_0().h_auto().min_h(px(76.)).py_3().px(px(16.)).rounded(px(RADIUS_SM))
                                .border_1().border_l(px(3.)).border_color(surfaces.card_border)
                                .accessibility_id(format!("library-resume-{id}"))
                                .accessibility_label(format!("{}: {}", media.title, t("続きを開く", "Continue")))
                                .child(row().w_full().gap(px(12.))
                                    .child(div().size(px(36.)).flex_shrink_0().rounded_full().bg(accent_soft)
                                        .text_color(accent).flex().items_center().justify_center()
                                        .child(Icon::new(IconName::Play).size(px(16.))))
                                    .child(column().flex_1().min_w(px(0.)).gap(px(4.))
                                        .child(div().text_size(px(TEXT_SUBHEADING)).font_weight(FontWeight::SEMIBOLD)
                                            .whitespace_normal().child(media.title.clone()))
                                        .child(row().flex_wrap().gap(px(8.)).text_size(px(TEXT_CAPTION)).text_color(subdued).font_features(tabular_numbers())
                                            .child(language_name(&media.learning_language, ja))
                                            .child(if media.duration_ms > 0 {
                                                format!("{} / {}", timestamp(media.last_position_ms), timestamp(media.duration_ms))
                                            } else {
                                                timestamp(media.last_position_ms)
                                            }))
                                        .when_some(progress_fill, |col, fill| col.child(
                                            div().id(SharedString::from(format!("library-resume-progress-{progress_id}")))
                                                .test_support()
                                                .w_full()
                                                .child(
                                                    Progress::new(format!("library-resume-progress-bar-{progress_id}"))
                                                        .value((fill * 100.).clamp(0., 100.))
                                                        .xsmall()
                                                        .accessibility_label(t("再生位置", "Playback position")),
                                                ),
                                        ))))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.session.update(cx, |session, cx| {
                                        session.navigate(Route::Study(id.clone()), cx)
                                    })
                                }))
                        }))
                    )
            ))
            .child(row().id("library-search-row").test_support().flex_shrink_0().flex_wrap().justify_between().gap(px(12.)).child(row().gap(px(10.))
                .child(section_title(t("教材一覧", "Your materials")))
                .child(inline_count(
                    if filtering {
                        format!("{total} / {overall}")
                    } else {
                        overall.to_string()
                    },
                    cx,
                )))
                .child(row().w(content_width.min(px(FILTER_CONTROLS_WIDTH))).max_w_full().flex_shrink_0()
                    .justify_end().when(content_width < px(FILTER_CONTROLS_WRAP_WIDTH), |controls| controls.flex_wrap()).gap(px(16.))
                    .child({
                        let kinds = [("all", t("すべて", "All")), ("video", t("動画", "Video")), ("audio", t("音声", "Audio"))];
                        let selected_kind = kinds.iter().position(|(kind, _)| *kind == self.kind);
                        let owner = cx.entity().downgrade();
                        SegmentedControl::new("library-filter")
                            .flex_shrink_0()
                            .options(kinds.iter().map(|(kind, label)| SegmentedOption::new(*kind, *label)))
                            .selected_index(selected_kind)
                            .accessibility_label(t("教材の種類で絞り込む", "Filter by media type"))
                            .on_select(move |ix, _, cx| {
                                if let Some((kind, _)) = kinds.get(ix) {
                                    let _ = owner.update(cx, |this, cx| {
                                        this.kind = kind;
                                        cx.notify();
                                    });
                                }
                            })
                    })
                    .child(Input::new(&self.search).id("library-search-frame").h(px(42.)).w(px(SEARCH_WIDTH)).min_w_0().max_w_full().flex_shrink(1.).rounded(px(6.))
                        .prefix(Icon::new(IconName::Search).size(px(17.)))
                        .when(!search.is_empty(), |input| input.suffix(
                            icon_button("clear-library-search", IconName::X, t("検索をクリア", "Clear search"))
                                .size(px(24.)).accessibility_id("library-clear-search")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.search.update(cx, |search,cx| search.set_value("",window,cx));
                                    this.search.read(cx).focus_handle(cx).focus(window,cx);
                                }))))
                        .when(search.is_empty() && !search_focused && content_width >= px(FILTER_CONTROLS_WIDTH), |input| input.suffix(kbd_chip("ctrl-f")))
                        .accessibility_id("library-search").aria_label(t("ライブラリを検索", "Search your library")))))
            .when_some(error_banner, |body, banner| body.child(banner))
            .when_some(refresh_warning_banner, |body, banner| body.child(banner))
            .child(if loading {
                column().p_6().child(muted(t("教材を読み込み中…", "Loading materials…"))).into_any_element()
            } else if let Some(error) = failed.filter(|_| !has_snapshot) {
                column().p_6().gap_3()
                    .child(Alert::error("library-load-error", error))
                    .child(button("retry-library").track_focus(&self.primary_focus).self_start().label(t("再試行", "Retry"))
                        .accessibility_id("library-retry").on_click(cx.listener(|this,_,_,cx| {
                            this.session.update(cx, |session,cx| session.refresh(cx))
                        }))).into_any_element()
            } else if let Some((snapshot, rows, focus)) = render_rows {
                div()
                    .id("library-media")
                    .test_support()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .child(
                        gpui_kit::list(self.list.clone(), {
                            let model = model.clone();
                            let frozen = imports.frozen;
                            let owner = cx.entity();
                            #[cfg(test)]
                            let rendered_rows = {
                                self.rendered_media_rows.set(0);
                                self.rendered_media_rows.clone()
                            };
                            move |index, window, cx| {
                                #[cfg(test)]
                                rendered_rows.set(rendered_rows.get() + 1);
                                let media = &snapshot.media[rows[index]];
                                let open_focus = focus[rows[index]].clone();
                                let row_fill = (media.duration_ms > 0).then(|| {
                                    super::motion_controls::progress(
                                        format!(
                                            "library-row-progress-{}-{}",
                                            media.id, media.duration_ms
                                        ),
                                        (media.last_position_ms as f32 / media.duration_ms as f32)
                                            .clamp(0., 1.),
                                        window,
                                        cx,
                                    )
                                });
                                let id = media.id.clone();
                                let manage_id = media.id.clone();
                                let model = model.clone();
                                let manage_model = model.clone();
                                let issue = matches!(media.status.as_str(), "missing" | "error");
                                let status = match media.status.as_str() {
                                    "missing" => t("ファイルが見つかりません", "File not found"),
                                    "error" => t("読み込みエラー", "Import error"),
                                    "importing" => t("読み込み中", "Importing"),
                                    _ => t("ローカルファイル", "Local file"),
                                };
                                div()
                                    .w_full()
                                    .pb(px(8.))
                                    .on_key_down({
                                        let owner = owner.clone();
                                        let focus = open_focus.clone();
                                        move |event: &gpui_kit::KeyDownEvent, window, cx| {
                                            if super::keyboard::page_shortcut(event, &[&focus], window)
                                                && matches!(event.keystroke.key.as_str(), "up" | "down" | "home" | "end")
                                            {
                                                owner.update(cx, |this, cx| {
                                                    this.move_row_focus(index, &event.keystroke.key, window, cx);
                                                });
                                            }
                                        }
                                    })
                                    .child(
                                        row()
                                            .w_full()
                                            .min_h(px(64.))
                                            .gap_0()
                                            .bg(surfaces.card)
                                            .border_1()
                                            .border_color(surfaces.card_border)
                                            .rounded(px(RADIUS_SM))
                                            .overflow_hidden()
                                            .hover(|style| style.border_color(accent.opacity(0.45)))
                                            .child(
                                                Button::new(("study", index))
                                                    .track_focus(&open_focus)
                                                    .motion_identity(format!("study-{id}"))
                                                    .custom(row_tone)
                                                    .surface_colors(surfaces.card, hover, accent_soft)
                                                    .accessibility_id(format!("study-{id}"))
                                                    .accessibility_label(media.title.clone())
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .h_auto()
                                                    .min_h(px(64.))
                                                    .py_2()
                                                    .px(px(12.))
                                                    .rounded(px(0.))
                                    .child(row().w_full().items_center().gap_3()
                                        .child(Icon::new(if issue { IconName::TriangleAlert } else if media.kind == "audio" { IconName::Headphones } else { IconName::FileVideoCamera })
                                            .size(px(20.)).text_color(if issue { danger } else { subdued }))
                                        .child(column().flex_1().min_w_0().gap_1()
                                            .child(div().whitespace_normal().font_weight(FontWeight::SEMIBOLD)
                                                .text_size(px(TEXT_SUBHEADING)).child(media.title.clone()))
                                            .child(row().flex_wrap().gap_3().text_size(px(TEXT_CAPTION)).text_color(subdued)
                                                .child(language_name(&media.learning_language,ja))
                                                .child(if ja { format!("字幕 {} 行", media.segment_count) } else {format!("{} subtitles",media.segment_count)})
                                                .child(if ja { format!("フレーズ {} 件", media.card_count) } else {format!("{} phrases",media.card_count)})
                                                .child(div().font_features(tabular_numbers()).child(format!("{} / {}", timestamp(media.last_position_ms), if media.duration_ms>0 { timestamp(media.duration_ms) } else { "—".into() })))
                                                .when(issue, |meta| meta.child(div().text_color(danger).child(status))))
                                            .when_some(row_fill, |col, fill| {
                                                col.child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "library-progress-{}",
                                                            media.id
                                                        )))
                                                        .test_support()
                                                        .w_full()
                                                        .max_w(px(240.))
                                                        .child(
                                                            Progress::new(format!(
                                                                "library-progress-bar-{}",
                                                                media.id
                                                            ))
                                                            .value((fill * 100.).clamp(0., 100.))
                                                            .xsmall()
                                                            .accessibility_label(t(
                                                                "再生位置",
                                                                "Playback position",
                                                            )),
                                                        ),
                                                )
                                            })))
                                    .on_click(move |_, _, cx| {
                                        model.update(cx, |session, cx| {
                                            session.navigate(Route::Study(id.clone()), cx);
                                        })
                                    })
                                )
                                .child(
                                    div()
                                        .pr(px(8.))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("manage-media-{manage_id}")),
                                                IconName::Settings2,
                                                t("教材の管理", "Manage media"),
                                            )
                                            .accessibility_id(format!("manage-media-{manage_id}"))
                                            .disabled(frozen)
                                            .on_click(move |_, _, cx| {
                                                manage_model.update(cx, |session, cx| {
                                                    session.manage_media(manage_id.clone(), cx);
                                                });
                                            }),
                                        ),
                                )
                            )
                        .into_any_element()
                    }
                })
                .size_full(),
            )
            .child(
                super::scrollbar::Scrollbar::vertical_list("library-media-scrollbar", &self.list)
                    .view(cx.entity_id()),
            )
            .into_any_element()
            } else {
                Empty::new()
                    .header(
                        EmptyHeader::new()
                            .media(
                                EmptyMedia::new()
                                    .with_variant(EmptyMediaVariant::Icon)
                                    .child(Icon::new(if filtering {
                                        IconName::Search
                                    } else {
                                        IconName::LibraryBig
                                    })),
                            )
                            .title(EmptyTitle::new().text_size(px(TEXT_HEADING)).child(if filtering {
                                t("教材が見つかりません", "No matching materials")
                            } else {
                                t("最初の教材を追加する", "Add your first material")
                            }))
                            .description(EmptyDescription::new().child(if filtering {
                                t("タイトルや種類の条件を変えて検索してください。", "Try another title or content type.")
                            } else {
                                t(
                                    "ローカルファイルを追加すると、字幕とフレーズを一緒に管理できます。",
                                    "Keep subtitles and saved phrases beside your local media.",
                                )
                            })),
                    )
                    .content(
                        EmptyContent::new().child(
                            button("library-empty-action")
                                .when(overall == 0, |button| button.track_focus(&self.primary_focus))
                                .primary()
                                .label(if filtering {
                                    t("条件をリセット", "Reset filters")
                                } else {
                                    OPEN_MEDIA[usize::from(ja)]
                                })
                                .accessibility_id("library-empty-action")
                                .disabled(imports.frozen)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if filtering {
                                        this.reset_filters(window, cx);
                                    } else {
                                        this.watch_files(None, cx);
                                    }
                                })),
                        ),
                    )
                    .into_any_element()
            });
        pane.child(
            div()
                .relative()
                .w_full()
                .h_0()
                .child(self.measure_content_width(cx)),
        )
        .child(content)
    }
}
pub(crate) fn timestamp(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            (seconds / 60) % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}
