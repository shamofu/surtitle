// SPDX-License-Identifier: GPL-3.0-or-later
use super::{
    editors::FlushFuture,
    import::{self, ImportWorkspace},
    session::{Route, Session, UiEvent},
    style::*,
};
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
};
use gpui_kit::{
    AnyWindowHandle, AppContext, Context, Entity, ExternalPaths, FontWeight, SharedString,
    Subscription, Window, div, prelude::*, px, relative,
};

pub(crate) struct LibraryView {
    session: Entity<Session>,
    search: Entity<InputState>,
    primary_focus: gpui_kit::FocusHandle,
    kind: &'static str,
    imports: Entity<ImportWorkspace>,
    import_dialog: Option<AnyWindowHandle>,
    error: Option<String>,
    row_filter: Option<String>,
    page: usize,
    row_ids: Vec<String>,
    viewport_size: Option<gpui_kit::Size<gpui_kit::Pixels>>,
    _subscriptions: Vec<Subscription>,
}
impl LibraryView {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let backend = session.read(cx).backend.clone();
        let imports = cx.new(|cx| ImportWorkspace::new(backend, cx));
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
            import_dialog: None,
            error: None,
            row_filter: None,
            page: 0,
            row_ids: Vec::new(),
            viewport_size: None,
            _subscriptions: vec![changed, snapshot, import_changes],
        }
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
            .update(cx, |imports, cx| imports.invalidate_after_restore(cx))
    }
    pub fn reload_after_discard(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.imports
            .update(cx, |imports, cx| imports.reload_after_discard(cx))
    }
    pub fn open_import(&mut self, cx: &mut Context<Self>) {
        if self.imports.read(cx).view().frozen {
            return;
        }
        if let Some(handle) = self.import_dialog
            && handle
                .update(cx, |_, window, cx| {
                    crate::desktop::dialog::activate(window, cx)
                })
                .is_ok()
        {
            return;
        }
        match import::open(self.session.clone(), self.imports.clone(), cx) {
            Ok(handle) => {
                self.import_dialog = Some(handle);
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
    }
    pub(super) fn watch_files(&mut self, paths: Option<Vec<String>>, cx: &mut Context<Self>) {
        self.open_import(cx);
        if self.import_dialog.is_some() && !self.imports.read(cx).view().frozen {
            self.imports
                .update(cx, |_, cx| cx.emit(import::WatchFiles(paths)));
        }
    }
    fn reset_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.kind = "all";
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        self.search.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }
    #[cfg(test)]
    pub(super) fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.error = error;
        cx.notify();
    }
}
impl Render for LibraryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session.read(cx);
        let ja = session.text("ja", "en") == "ja";
        let t = move |j: &'static str, e: &'static str| if ja { j } else { e };
        let search = self.search.read(cx).value().to_string().to_lowercase();
        let filtering = !search.is_empty() || self.kind != "all";
        let row_filter = format!("{}:{search}", self.kind);
        let row_filter_changed = self
            .row_filter
            .as_ref()
            .is_some_and(|previous| previous != &row_filter);
        self.row_filter = Some(row_filter);
        let rows: Vec<_> = session
            .snapshot
            .as_ref()
            .into_iter()
            .flat_map(|snapshot| &snapshot.media)
            .filter(|media| {
                (self.kind == "all" || media.kind == self.kind)
                    && media.title.to_lowercase().contains(&search)
            })
            .cloned()
            .collect();
        let row_ids: Vec<_> = rows.iter().map(|media| media.id.clone()).collect();
        const PAGE_SIZE: usize = 12;
        let pages = rows.len().div_ceil(PAGE_SIZE);
        if row_filter_changed {
            self.page = retained_anchor(&self.row_ids, self.page * PAGE_SIZE, &row_ids)
                .map_or(0, |index| index / PAGE_SIZE);
        }
        self.page = self.page.min(pages.saturating_sub(1));
        let page = self.page;
        self.row_ids = row_ids;
        let continuing = session
            .snapshot
            .as_ref()
            .map(|snapshot| {
                let mut eligible = snapshot
                    .media
                    .iter()
                    .filter(|media| {
                        media.status == "ready"
                            && media.last_position_ms > 0
                            && (media.duration_ms == 0
                                || media.last_position_ms < media.duration_ms)
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                let recent: std::collections::HashMap<_, _> = snapshot
                    .recently_watched
                    .iter()
                    .enumerate()
                    .map(|(rank, id)| (id, rank))
                    .collect();
                eligible.sort_by_key(|media| recent.get(&media.id).copied().unwrap_or(usize::MAX));
                eligible.truncate(1);
                eligible
            })
            .unwrap_or_default();
        let broken_media: Vec<(String, String)> = session
            .snapshot
            .as_ref()
            .map(|snapshot| {
                snapshot
                    .media
                    .iter()
                    .filter(|media| matches!(media.status.as_str(), "missing" | "error"))
                    .map(|media| (media.id.clone(), media.title.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let total = rows.len();
        let overall = session
            .snapshot
            .as_ref()
            .map_or(0, |snapshot| snapshot.media.len());
        let loading = session.snapshot.is_none() && session.error.is_none();
        let failed = session.error.clone();
        let has_snapshot = session.snapshot.is_some();
        let model = self.session.clone();
        let theme = cx.theme();
        let background = theme.background;
        let foreground = theme.foreground;
        let border = theme.border;
        let surface = theme.popover;

        let subdued = theme.muted_foreground;
        let accent = theme.primary;
        let accent_soft = theme.accent;
        let hover = theme.list_hover;
        let danger = theme.danger;
        let transparent = theme.transparent;
        let imports = self.imports.read(cx).view();

        let viewport = window.viewport_size();
        let resized = self
            .viewport_size
            .is_some_and(|previous| previous != viewport);
        self.viewport_size = Some(viewport);
        let spacious = viewport.width >= px(1600.);

        let row_tone = gpui_kit::component::button::ButtonCustomVariant::new(cx)
            .color(surface)
            .foreground(foreground)
            .hover(hover)
            .active(accent_soft);
        let has_resume = !continuing.is_empty();
        let continuing_items: Vec<_> = continuing
            .into_iter()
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
        let page_range = page * PAGE_SIZE..((page + 1) * PAGE_SIZE).min(rows.len());
        let row_fills: Vec<Option<f32>> = page_range
            .clone()
            .map(|index| {
                let media = &rows[index];
                (media.duration_ms > 0).then(|| {
                    super::motion_controls::progress(
                        format!("library-row-progress-{}-{}", media.id, media.duration_ms),
                        (media.last_position_ms as f32 / media.duration_ms as f32).clamp(0., 1.),
                        window,
                        cx,
                    )
                })
            })
            .collect();
        let broken_banner = super::motion_controls::collapsible_reveal(
            "library-broken-banner-reveal",
            (!broken_media.is_empty()).then(|| {
                let first_id = broken_media[0].0.clone();
                let message = if broken_media.len() == 1 {
                    if ja {
                        format!(
                            "「{}」のファイルが見つからないか読み込めません。",
                            broken_media[0].1
                        )
                    } else {
                        format!(
                            "\"{}\" is missing or could not be loaded.",
                            broken_media[0].1
                        )
                    }
                } else if ja {
                    format!(
                        "{} 件の教材ファイルが見つからないか読み込めません。",
                        broken_media.len()
                    )
                } else {
                    format!(
                        "{} media files are missing or could not be loaded.",
                        broken_media.len()
                    )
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
        column().id("library-view").when(loading, |body| body.track_focus(&self.primary_focus)).size_full().min_h(px(0.))
            .px(px(24.)).pt(px(if spacious { 28. } else { 20. })).pb(px(24.))
            .gap(px(18.)).bg(background).text_color(foreground)
            .border_2().border_color(transparent)
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.border_2().border_color(cx.theme().primary))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if this.imports.read(cx).view().frozen { return; }
                this.watch_files(Some(paths.paths().iter().map(|path| path.to_string_lossy().into_owned()).collect()), cx);
            }))
            .child(row().flex_shrink_0().flex_wrap().justify_between().items_end().gap(px(16.)).child(
                column().flex_1().min_w(px(0.)).gap(px(4.)).child(title("library-title", t("作品", "Library")))
                    .child(row().gap(px(8.)).text_color(subdued).text_size(px(TEXT_CAPTION))
                        .child(Icon::new(IconName::Upload).size(px(14.)))
                        .child(t(
                            "動画・音声ファイルをここへドロップして追加できます。",
                            "Drop video or audio files here to add them.")))
            ).child(
                row().flex_wrap().gap_2()
                    .child(
                        button("library-transfer")
                            .ghost()
                            .icon(IconName::ArrowDownToLine)
                            .label(t("バックアップ・書き出し", "Backups & export"))
                            .accessibility_id("library-your-data")
                            .disabled(imports.frozen)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.session
                                    .update(cx, |session, cx| session.request_transfer(cx))
                            })),
                    )
                    .child(button("open-import").ghost().icon(IconName::Plus)
                        .label(t("取り込み設定・一括追加", "Import options"))
                        .accessibility_id("library-add-media").disabled(imports.frozen)
                        .on_click(cx.listener(|this, _, _, cx| this.open_import(cx))))
                    .when(overall > 0, |actions| actions.child(button("library-watch-file").primary().icon(IconName::Play)
                        .when(!has_resume, |button| button.track_focus(&self.primary_focus))
                        .label(t("動画・音声を開く", "Open video or audio"))
                        .disabled(imports.frozen)
                        .on_click(cx.listener(|this, _, _, cx| this.watch_files(None, cx)))))
            ))
            .when_some(broken_banner, |body, banner| body.child(banner))
            .when_some(imports_busy_banner, |body, banner| body.child(banner))
            .when(!continuing_items.is_empty(), |body| body.child(
                column().flex_shrink_0().gap(px(10.)).child(section_title(t("視聴途中", "Continue watching")))
                    .child(row().w_full().flex_wrap().gap(px(12.))
                        .children(continuing_items.into_iter().map(|(media, progress_fill)| {
                            let id = media.id.clone();
                            let progress_id = media.id.clone();
                            Button::new(SharedString::from(format!("resume-{id}"))).track_focus(&self.primary_focus).custom(row_tone).surface_colors(surface, hover, accent_soft).hover_border_color(accent.opacity(0.5))
                                .flex_1().min_w(px(0.)).h_auto().min_h(px(76.)).py_3().px(px(16.)).rounded(px(RADIUS_MD))
                                .border_1().border_l(px(3.)).border_color(border)
                                .accessibility_id(format!("library-resume-{id}"))
                                .accessibility_label(format!("{}: {}", media.title, t("続きを開く", "Continue")))
                                .child(row().w_full().gap(px(12.))
                                    .child(div().size(px(36.)).flex_shrink_0().rounded_full().bg(accent_soft)
                                        .text_color(accent).flex().items_center().justify_center()
                                        .child(Icon::new(IconName::Play).size(px(16.))))
                                    .child(column().flex_1().min_w(px(0.)).gap(px(4.))
                                        .child(div().text_size(px(TEXT_SUBHEADING)).font_weight(FontWeight::SEMIBOLD)
                                            .whitespace_normal().child(media.title))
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
                                                .role(gpui_kit::accesskit::Role::ProgressIndicator)
                                                .aria_label(t("再生位置", "Playback position"))
                                                .aria_numeric_value(media.last_position_ms.min(media.duration_ms) as f64)
                                                .aria_min_numeric_value(0.).aria_max_numeric_value(media.duration_ms as f64)
                                                .w_full().h(px(3.)).bg(border).rounded(px(2.))
                                                .child(div().h_full().bg(accent).w(relative(fill)))
                                        ))))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.session.update(cx, |session, cx| {
                                        session.navigate(Route::Study(id.clone()), cx)
                                    })
                                }))
                        }))
                    )
            ))
            .child(row().flex_shrink_0().flex_wrap().justify_between().gap(px(12.)).child(row().gap(px(10.))
                .child(section_title(t("教材一覧", "Your materials")))
                .child(inline_count(
                    if filtering {
                        format!("{total} / {overall}")
                    } else {
                        overall.to_string()
                    },
                    cx,
                )))
                .child(row().flex_wrap().gap(px(16.))
                    .child({
                        let kinds = [("all", t("すべて", "All")), ("video", t("動画", "Video")), ("audio", t("音声", "Audio"))];
                        let selected_kind = kinds.iter().position(|(kind, _)| *kind == self.kind);
                        let owner = cx.entity().downgrade();
                        SegmentedControl::new("library-filter")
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
                    .child(Input::new(&self.search).h(px(42.)).w(px(238.)).rounded(px(6.))
                        .prefix(Icon::new(IconName::Search).size(px(17.)))
                        .when(!search.is_empty(), |input| input.suffix(
                            icon_button("clear-library-search", IconName::X, t("検索をクリア", "Clear search"))
                                .size(px(24.)).accessibility_id("library-clear-search")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.search.update(cx, |search,cx| search.set_value("",window,cx));
                                    this.search.read(cx).focus_handle(cx).focus(window,cx);
                                }))))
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
            } else if rows.is_empty() {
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
                                    t("動画・音声を開く", "Open video or audio")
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
            } else {
                column().gap_2().flex_1().min_h(px(0.))
                    .child(column().id(("library-media", page)).flex_1().min_h(px(0.)).overflow_y_scroll()
                    .children(page_range.enumerate().map(|(slot, index)| {
                        let media = &rows[index];
                        let row_fill = row_fills[slot];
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
                        row().w_full().min_h(px(64.)).flex_shrink_0().gap_0().bg(surface).border_t_1().border_color(border)
                            .child(
                                Button::new(("study", index)).motion_identity(format!("study-{id}")).custom(row_tone).surface_colors(surface, hover, accent_soft)
                                    .accessibility_id(format!("study-{id}")).accessibility_label(media.title.clone())
                                    .flex_1().min_w(px(0.)).h_auto().min_h(px(64.)).py_2().px(px(12.)).rounded(px(0.))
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
                                            .when_some(row_fill, |col, fill| col.child(div().id(SharedString::from(format!("library-progress-{}",media.id)))
                                                .role(gpui_kit::accesskit::Role::ProgressIndicator)
                                                .aria_label(t("再生位置", "Playback position"))
                                                .aria_numeric_value(media.last_position_ms.min(media.duration_ms) as f64)
                                                .aria_min_numeric_value(0.).aria_max_numeric_value(media.duration_ms as f64)
                                                .w_full().h(px(2.)).bg(border)
                                                .child(div().h_full().bg(accent).w(relative(fill)))))))
                                    .on_click(move |_, _, cx| {
                                        model.update(cx, |session, cx| {
                                            session.navigate(Route::Study(id.clone()), cx);
                                        })
                                    })
                                )
                                .child(
                                    div()
                                        .w(px(42.))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(surface)
                                    .child(
                                        icon_button(
                                            SharedString::from(format!("manage-media-{manage_id}")),
                                            IconName::Settings2,
                                            t("教材の管理", "Manage media"),
                                        )
                                        .accessibility_id(format!("manage-media-{manage_id}"))
                                        .disabled(imports.frozen)
                                        .on_click(move |_, _, cx| {
                                            manage_model.update(cx, |session, cx| {
                                                session.manage_media(manage_id.clone(), cx);
                                            });
                                        }),
                                    ),
                            )
                    })))
                    .when(pages > 1, |list| list.child(row().justify_end().flex_wrap().gap_3()
                        .child(compact_button("library-prev").label(t("前へ","Previous")).disabled(page == 0)
                            .on_click(cx.listener(|this,_,_,cx| { this.page = this.page.saturating_sub(1); cx.notify(); })))
                        .child(muted(format!("{} / {pages}",page+1)).font_features(tabular_numbers()))
                        .child(compact_button("library-next").label(t("次へ","Next")).disabled(page+1>=pages)
                            .on_click(cx.listener(|this,_,_,cx| { this.page += 1; cx.notify(); })))))

                    .into_any_element()
            })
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
