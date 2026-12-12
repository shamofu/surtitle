// SPDX-License-Identifier: GPL-3.0-or-later
//! Backup and export modal. The root owns the combined save barrier.
use super::{
    DesktopView,
    scrollbar::Scrollbar,
    session::{Session, run},
    style::{
        RADIUS_MD, SegmentedControl, SegmentedOption, button, column, compact_button, dialog_title,
        muted, row, surfaces,
    },
};
use crate::{
    application::transfer::{RestorePreview, RestoreResult},
    commands,
};
use gpui_kit::accesskit::Role;
use gpui_kit::assets::IconName;
use gpui_kit::base::{RadioGroup as BaseRadioGroup, TestSupportExt};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Sizable, alert::Alert, button::ButtonVariants, radio::Radio,
};
use gpui_kit::{
    AnyWindowHandle, AppContext, Axis, Context, Entity, ScrollHandle, WeakEntity, Window, div,
    prelude::*, px,
};

pub(crate) enum Request {
    Export {
        format: String,
        media_id: Option<String>,
    },
    Restore {
        token: String,
    },
}
pub(crate) enum Outcome {
    Exported(Vec<String>),
    Restored(RestoreResult),
}

pub(crate) fn open(
    owner: WeakEntity<DesktopView>,
    session: Entity<Session>,
    media_id: Option<String>,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> Entity<TransferDialog> {
    let main_window = window.window_handle();
    cx.new(|cx| TransferDialog::new(owner, session, media_id, main_window, cx))
}

pub(crate) struct TransferDialog {
    owner: WeakEntity<DesktopView>,
    session: Entity<Session>,
    main_window: AnyWindowHandle,
    media_id: Option<String>,
    format: &'static str,
    restore_tab: bool,
    tab_generation: u64,
    busy: bool,
    preview: Option<RestorePreview>,
    paths: Vec<String>,
    restored: Option<Vec<String>>,
    error: Option<String>,
    cancelled: bool,
    result: Option<(super::toasts::ToastKind, &'static str)>,
    scroll: ScrollHandle,
}
impl TransferDialog {
    fn new(
        owner: WeakEntity<DesktopView>,
        session: Entity<Session>,
        media_id: Option<String>,
        main_window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| {
            if let Some(preview) = this.preview.take() {
                let backend = this.session.read(cx).backend.clone();
                backend.host.runtime().spawn(async move {
                    let _ =
                        commands::transfer::discard_restore_preview(&backend.state, preview.token);
                });
            }
        })
        .detach();
        Self {
            owner,
            session,
            main_window,
            format: if media_id.is_some() { "srt" } else { "zip" },
            media_id,
            restore_tab: false,
            tab_generation: 0,
            busy: false,
            preview: None,
            paths: vec![],
            restored: None,
            error: None,
            cancelled: false,
            result: None,
            scroll: ScrollHandle::new(),
        }
    }
    pub(in crate::ui) fn can_close(&self) -> bool {
        !self.busy
    }
    fn choose(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        self.result = None;
        self.cancelled = false;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        run(
            &backend,
            cx,
            async move { commands::transfer::preview_restore(&state).await },
            |this, result, _| {
                this.busy = false;
                match result {
                    Ok(Some(preview)) => {
                        this.preview = Some(preview);
                        this.restored = None;
                    }
                    Ok(None) => {}
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let request = if self.restore_tab {
            let Some(preview) = &self.preview else {
                return;
            };
            Request::Restore {
                token: preview.token.clone(),
            }
        } else {
            Request::Export {
                format: self.format.into(),
                media_id: self.media_id.clone(),
            }
        };
        self.busy = true;
        self.error = None;
        self.result = None;
        self.cancelled = false;
        let dialog = cx.entity().downgrade();
        let window = self.main_window;
        match self.owner.update(cx, |root, cx| {
            root.perform_transfer(request, dialog, window, cx)
        }) {
            Ok(Ok(())) => {}
            result => {
                self.busy = false;
                self.error = Some(match result {
                    Ok(Err(error)) => error,
                    Err(error) => error.to_string(),
                    _ => unreachable!(),
                });
            }
        }
        cx.notify();
    }
    pub fn finish(&mut self, result: Result<Outcome, String>, cx: &mut Context<Self>) {
        use super::toasts::ToastKind;
        self.busy = false;
        let notification = match result {
            Ok(Outcome::Exported(paths)) => {
                self.cancelled = paths.is_empty();
                self.paths = paths;
                (!self.cancelled).then_some((
                    ToastKind::Success,
                    "書き出しました",
                    "Export complete",
                ))
            }
            Ok(Outcome::Restored(result)) => {
                self.preview = None;
                self.media_id = None;
                self.format = "zip";
                self.paths.clear();
                let notification = if result.warnings.is_empty() {
                    (
                        ToastKind::Success,
                        "バックアップを復元しました",
                        "Backup restored",
                    )
                } else {
                    (
                        ToastKind::Warning,
                        "復元しました。確認が必要な項目があります",
                        "Backup restored with warnings",
                    )
                };
                self.restored = Some(result.warnings);
                Some(notification)
            }
            Err(error) => {
                self.error = Some(error);
                Some((
                    ToastKind::Error,
                    "処理を完了できませんでした",
                    "Transfer failed",
                ))
            }
        };
        if let Some((kind, ja, en)) = notification {
            let message = self.session.read(cx).text(ja, en);
            self.result = (kind != ToastKind::Error).then_some((kind, message));
            self.session.update(cx, |session, cx| {
                session.toast(kind, None, message, cx);
            });
        }
        cx.notify();
    }
}
impl Render for TransferDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let modal_width = (window.viewport_size().width - px(48.)).min(px(720.));
        let wide = modal_width >= px(520.);
        let tokens = surfaces(cx);
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let tab_enter = if self.tab_generation == 0 {
            1.
        } else {
            super::motion::enter_once(
                ("transfer-tab-enter", self.tab_generation as usize),
                super::motion::ENTRANCE,
                super::motion::entering_easing(),
                window,
                cx,
            )
        };
        let header_title = t("学習データを持ち運ぶ", "Take your learning with you");
        column()
            .id("data-transfer")
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .gap_0()
            .bg(tokens.flyout)
            .text_color(cx.theme().foreground)
            .child(
                column()
                    .flex_shrink_0()
                    .px_6()
                    .pt_5()
                    .pb_4()
                    .gap_3()
                    .border_b_1()
                    .border_color(tokens.flyout_border)
                    .child(
                        dialog_title(header_title)
                            .id("transfer-title")
                            .role(Role::Heading)
                            .aria_level(1)
                            .aria_label(header_title),
                    )
                    .child({
                        let owner = cx.entity().downgrade();
                        SegmentedControl::new("transfer-mode")
                            .self_start()
                            .options([
                                SegmentedOption::new("export-tab", t("書き出す", "Export")),
                                SegmentedOption::new("restore-tab", t("復元する", "Restore")),
                            ])
                            .selected_index(Some(usize::from(self.restore_tab)))
                            .disabled(self.busy)
                            .accessibility_label(t("書き出し・復元の切替", "Switch export or restore"))
                            .on_select(move |ix, _, cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    let next = ix == 1;
                                    if this.restore_tab != next {
                                        this.restore_tab = next;
                                        this.result = None;
                                        this.tab_generation = this.tab_generation.wrapping_add(1);
                                        cx.notify();
                                    }
                                });
                            })
                    }),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .child(
                        column()
                            .id("transfer-scroll")
                            .size_full()
                            .min_w(px(0.))
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .p_6()
                            .gap_4()
                            .child(super::motion_controls::entrance_lift(
                                column()
                                    .w_full()
                                    .min_w(px(0.))
                                    .gap_4()
                                    .when(!self.restore_tab, |body| {
                let full_formats = [
                    (
                        "zip",
                        t(
                            "ZIP · 学習データ・復習履歴・保存音声",
                            "ZIP · Learning data, reviews, and saved audio",
                        ),
                    ),
                    (
                        "json",
                        t(
                            "JSON · 学習データと復習履歴",
                            "JSON · Learning data and reviews",
                        ),
                    ),
                    (
                        "csv",
                        t("CSV · カードと用例の一覧", "CSV · Cards and examples for spreadsheets"),
                    ),
                    (
                        "tsv",
                        t(
                            "TSV · カードと用例の一覧",
                            "TSV · Cards and examples for other learning tools",
                        ),
                    ),
                ];
                let media_formats = [
                    ("srt", t("SRT · 字幕", "SRT · Subtitles")),
                    ("vtt", t("WebVTT · 字幕", "WebVTT · Subtitles")),
                ];
                let render_format =
                    |format: &'static str, label: &'static str, cx: &mut Context<Self>| {
                        Radio::new(format)
                            .accessibility_id(format!("export-format-{format}"))
                            .self_start()
                            .label(label)
                            .checked(self.format == format)
                            .disabled(self.busy)
                            .py_1()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.format = format;
                                cx.notify();
                            }))
                    };
                body.child(
                    BaseRadioGroup::new("export-format-group")
                        .axis(Axis::Vertical)
                        .flex()
                        .flex_col()
                        .gap_4()
                        .aria_label(t("書き出し形式", "Export format"))
                        .when(self.media_id.is_some(), |group| {
                            group.child(
                                column()
                                    .gap_2()
                                    .child(muted(t("現在の作品のみ", "Current media only")))
                                    .children(
                                        media_formats
                                            .into_iter()
                                            .map(|(format, label)| render_format(format, label, cx)),
                                    ),
                            )
                        })
                        .child(
                            column()
                                .gap_2()
                                .when(self.media_id.is_some(), |col| {
                                    col.child(muted(t("全学習データ", "All learning data")))
                                })
                                .children(
                                    full_formats
                                        .into_iter()
                                        .map(|(format, label)| render_format(format, label, cx)),
                                ),
                        ),
                )
                .child(
                    button("export-data")
                        .self_start()
                        .accessibility_id("export-data")
                        .primary()
                        .label(t("書き出す", "Export"))
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                )
                .children(self.paths.iter().enumerate().map(|(index, path)| {
                    let path = path.clone();
                    column()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .gap_2()
                        .when(wide, |group| group.flex_row().items_start())
                        .child(
                            div()
                                .id(("export-path", index))
                                .test_support()
                                .role(Role::Label)
                                .accessibility_id(format!("export-path-{index}"))
                                .aria_value(path.clone())
                                .min_w_0()
                                .whitespace_normal()
                                .when(wide, |text| text.flex_1())
                                .child(path.clone()),
                        )
                        .child(
                            compact_button(("reveal-export", index))
                                .self_start()
                                .flex_shrink_0()
                                .accessibility_id(format!("reveal-export-{index}"))
                                .label(t("フォルダーを開く", "Open folder"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.error =
                                        commands::transfer::reveal_export_file(path.clone()).err();
                                    cx.notify();
                                })),
                        )
                }))
            })
            .when(self.restore_tab, |body| {
                body.child(
                    button("choose-backup")
                        .self_start()
                        .accessibility_id("choose-backup")
                        .label(t("バックアップを選ぶ", "Choose a backup"))
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.choose(cx))),
                )
                .when_some(self.preview.as_ref(), |body, preview| {
                    body.child(div().child(format!(
                        "{}: {} · {}: {} · {}: {} · {}: {} · {}: {}",
                        t("作品", "Media"),
                        preview.media_count,
                        t("復習カード", "Cards"),
                        preview.card_count,
                        t("用例", "Examples"),
                        preview.example_count,
                        t("復習", "Reviews"),
                        preview.review_count,
                        t("音声", "Audio"),
                        preview.audio_count
                    )))
                    .children(preview.warnings.iter().enumerate().map(|(ix, warning)| {
                        Alert::warning(("transfer-preview-warning", ix), warning.clone()).small()
                    }))
                    .child(
                        button("confirm-restore")
                            .self_start()
                            .accessibility_id("confirm-restore")
                            .danger()
                            .label(t(
                                "現在の学習データを置き換えて復元",
                                "Replace current learning data and restore",
                            ))
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    )
                })
                .when_some(self.restored.as_ref(), |body, warnings| {
                    body.child(
                        Alert::success(
                            "transfer-restored-success",
                            t("学習データを復元しました。", "Learning data restored."),
                        )
                        .small(),
                    )
                    .when(!warnings.is_empty(), |body| {
                        body.child(
                            Alert::warning(
                                "transfer-restored-followup-warning",
                                t(
                                    "復元後の処理に問題がありました。復元をやり直す必要はありません。",
                                    "Some follow-up work failed. Do not repeat the restore.",
                                ),
                            )
                            .small(),
                        )
                    })
                    .children(warnings.iter().enumerate().map(|(ix, warning)| {
                        Alert::warning(("transfer-restored-warning", ix), warning.clone()).small()
                    }))
                })
            }),
                tab_enter,
                6.,
            )),
                    )
                    .child(Scrollbar::vertical("transfer-scrollbar", &self.scroll)),
            )
            .child(
                column()
                    .flex_shrink_0()
                    .min_w(px(0.))
                    .px_6()
                    .py_4()
                    .gap_3()
                    .border_t_1()
                    .border_color(tokens.flyout_border)
                    .child(
                        column()
                            .id("transfer-status")
                            .min_h(px(36.))
                            .min_w(px(0.))
                            .flex_shrink_0()
                            .gap_1()
                            .when(self.busy, |body| {
                                body.child(muted(t(
                                    "保存と処理が完了するまでお待ちください。",
                                    "Waiting for saving and processing to finish.",
                                )))
                            })
                            .when(self.cancelled, |body| {
                                body.child(muted(t("キャンセルしました。", "Cancelled.")))
                            })
                            .when_some(self.result.filter(|_| self.error.is_none()), |body, (kind, message)| {
                                body.child(kind.status("transfer-result", message, cx))
                            })
                            .when_some(self.error.clone(), |body, error| {
                                let danger = cx.theme().danger;
                                body.child(
                                    row()
                                        .id("transfer-error")
                                        .test_support()
                                        .role(Role::Alert)
                                        .accessibility_id("transfer-error")
                                        .aria_label(error.clone())
                                        .w_full()
                                        .min_w_0()
                                        .items_start()
                                        .gap_2()
                                        .p_3()
                                        .rounded(px(RADIUS_MD))
                                        .border_1()
                                        .border_color(danger)
                                        .bg(tokens.card)
                                        .text_color(danger)
                                        .text_sm()
                                        .child(Icon::new(IconName::CircleX).size_4().flex_shrink_0())
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .child(error),
                                        ),
                                )
                            }),
                    )
                    .child(
                        row().justify_end().child(
                            button("close-transfer")
                                .accessibility_id("close-transfer")
                                .label(t("閉じる", "Close"))
                                .disabled(self.busy)
                                .on_click(|_, window, cx| {
                                    crate::ui::modals::request_close(window, cx);
                                }),
                        ),
                    ),
            )
    }
}
