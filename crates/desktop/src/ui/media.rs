// SPDX-License-Identifier: GPL-3.0-or-later
//! Media paths, stream selection and preserved subtitle editions.
use super::{
    DesktopView,
    editors::EditorRegistry,
    modals::ConfirmModal,
    scrollbar::Scrollbar,
    session::{Session, run},
    style::*,
};
use crate::{application::media_tools::MediaStream, commands};
use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Sizable, alert::Alert, button::ButtonVariants, spinner::Spinner,
};
use gpui_kit::{
    AppContext, Context, Entity, ScrollHandle, TestSupportExt, WeakEntity, Window, div, prelude::*,
    px,
};
use std::rc::Rc;
use surtitle_core::SubtitleVersion;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Relink,
    Remove,
    Import,
    Audio(u32),
    Embedded(u32),
    RestoreVersion(String),
}
pub(crate) async fn execute(
    backend: super::session::Backend,
    media: String,
    action: Action,
) -> Result<bool, String> {
    match action {
        Action::Relink => return commands::library::relink_media(&backend.state, media).await,
        Action::Remove => {
            commands::library::remove_media(backend.host, &backend.state, media).await
        }
        Action::Import => {
            return commands::subtitles::import_subtitles(&backend.state, media, Some(true)).await;
        }
        Action::Audio(index) => {
            commands::media_tools::select_audio_stream(
                backend.host,
                &backend.state,
                media,
                index,
                None,
            )
            .await
        }
        Action::Embedded(index) => {
            commands::media_tools::extract_embedded_subtitles(
                &backend.state,
                media,
                index,
                Some(true),
                None,
            )
            .await
        }
        Action::RestoreVersion(id) => {
            commands::subtitles::restore_subtitle_version(&backend.state, media, id)
        }
    }
    .map(|()| true)
}
pub(crate) fn open(
    owner: WeakEntity<DesktopView>,
    session: Entity<Session>,
    editors: Entity<EditorRegistry>,
    id: String,
    cx: &mut gpui_kit::App,
) -> Entity<MediaView> {
    open_source(owner, session, editors, id, None, cx)
}

pub(crate) fn open_embedded(
    owner: WeakEntity<DesktopView>,
    session: Entity<Session>,
    editors: Entity<EditorRegistry>,
    id: String,
    stream_index: u32,
    cx: &mut gpui_kit::App,
) -> Entity<MediaView> {
    open_source(owner, session, editors, id, Some(stream_index), cx)
}

#[cfg(test)]
pub(super) fn open_with_streams(
    owner: WeakEntity<DesktopView>,
    session: Entity<Session>,
    editors: Entity<EditorRegistry>,
    id: String,
    streams: Vec<MediaStream>,
    cx: &mut gpui_kit::App,
) -> Entity<MediaView> {
    let view = open_source(owner, session, editors, id, None, cx);
    view.update(cx, |view, cx| {
        view.streams = streams;
        view.streams_loaded = true;
        cx.notify();
    });
    view
}

fn open_source(
    owner: WeakEntity<DesktopView>,
    session: Entity<Session>,
    editors: Entity<EditorRegistry>,
    id: String,
    requested_stream: Option<u32>,
    cx: &mut gpui_kit::App,
) -> Entity<MediaView> {
    cx.new(|cx| {
        let mut view = MediaView::new(owner, session, editors, id, cx);
        view.requested_stream = requested_stream;
        if requested_stream.is_some() {
            view.inspect(cx);
        }
        view
    })
}
pub(crate) struct MediaView {
    owner: WeakEntity<DesktopView>,
    session: Entity<Session>,
    editors: Entity<EditorRegistry>,
    id: String,
    streams: Vec<MediaStream>,
    streams_loaded: bool,
    requested_stream: Option<u32>,
    versions: Vec<SubtitleVersion>,
    versions_loaded: bool,
    busy: bool,
    inspecting: bool,
    removed: bool,
    scroll: ScrollHandle,
    error: Option<String>,
    success: Option<&'static str>,
    generation: u64,
    source_path: Option<String>,
    _subscriptions: Vec<gpui_kit::Subscription>,
}
impl MediaView {
    fn new(
        owner: WeakEntity<DesktopView>,
        session: Entity<Session>,
        editors: Entity<EditorRegistry>,
        id: String,
        cx: &mut Context<Self>,
    ) -> Self {
        let generation = session
            .read(cx)
            .backend
            .generation
            .load(std::sync::atomic::Ordering::Acquire);
        let source_path = session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.media.iter().find(|media| media.id == id))
            .map(|media| media.path.clone());
        let changed = cx.subscribe(&session, |this, _, event: &super::session::UiEvent, cx| {
            if matches!(event, super::session::UiEvent::Snapshot) {
                let path = this
                    .session
                    .read(cx)
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.media.iter().find(|media| media.id == this.id))
                    .map(|media| media.path.clone());
                if this.retired(cx) || path != this.source_path {
                    this.streams.clear();
                    this.streams_loaded = false;
                    this.requested_stream = None;
                    this.source_path = path;
                    this.session.update(cx, |s, cx| s.close_confirm(cx));
                }
                cx.notify();
            }
        });
        let mut this = Self {
            owner,
            session,
            editors,
            id,
            streams: vec![],
            streams_loaded: false,
            requested_stream: None,
            versions: vec![],
            versions_loaded: false,
            busy: false,
            inspecting: false,
            removed: false,
            scroll: ScrollHandle::new(),
            error: None,
            success: None,
            generation,
            source_path,
            _subscriptions: vec![changed],
        };
        this.versions(cx);
        this
    }
    pub(in crate::ui) fn can_close(&self, cx: &gpui_kit::App) -> bool {
        !self.busy || self.retired(cx)
    }
    fn versions(&mut self, cx: &mut Context<Self>) {
        self.versions_loaded = false;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let id = self.id.clone();
        run(
            &backend,
            cx,
            async move { commands::subtitles::list_subtitle_versions(&state, id) },
            |this, result, _| match result {
                Ok(versions) => {
                    this.versions = versions;
                    this.versions_loaded = true;
                }
                Err(error) => this.error = Some(error),
            },
        );
    }
    fn retired(&self, cx: &gpui_kit::App) -> bool {
        self.generation
            != self
                .session
                .read(cx)
                .backend
                .generation
                .load(std::sync::atomic::Ordering::Acquire)
    }
    fn inspect(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.editors.read(cx).frozen() || self.retired(cx) {
            return;
        }
        self.busy = true;
        self.inspecting = true;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let id = self.id.clone();
        run(
            &backend,
            cx,
            async move { commands::media_tools::list_media_streams(&state, id, None).await },
            |this, result, cx| {
                this.busy = false;
                this.inspecting = false;
                match result {
                    Ok(streams) => {
                        this.streams = streams;
                        this.streams_loaded = true;
                        if let Some(index) = this.requested_stream.take() {
                            if this.streams.iter().any(|stream| {
                                stream.index == index
                                    && stream.kind == "subtitle"
                                    && stream.supported_text
                            }) {
                                this.request_confirm(Action::Embedded(index), cx);
                            } else {
                                this.error = Some(this.session.read(cx).text(
                                    "選択した字幕を取り込めません。利用できる字幕ソースを選んでください。",
                                    "The selected captions cannot be imported. Choose an available subtitle source.",
                                ).into());
                            }
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
    fn request_confirm(&mut self, action: Action, cx: &mut Context<Self>) {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let media_name = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.media.iter().find(|media| media.id == self.id))
            .map(|media| media.title.clone())
            .unwrap_or_else(|| t("教材", "Media").into());
        let detail = match &action {
            Action::Embedded(index) => format!(
                "{} #{index}",
                t("切り替える字幕トラック", "Subtitle track to use")
            ),
            Action::RestoreVersion(id) => self
                .versions
                .iter()
                .find(|version| &version.id == id)
                .map(|version| {
                    format!(
                        "{} · {}",
                        format_timestamp(&version.created_at),
                        version_label(&version.label, ja)
                    )
                })
                .unwrap_or_else(|| id.clone()),
            Action::Import => t(
                "SRT / WebVTT の字幕ファイルを選択します。",
                "Choose an SRT / WebVTT subtitle file.",
            )
            .into(),
            _ => String::new(),
        };
        let message = if action == Action::Remove {
            t(
                "教材と字幕を除外します。元のファイルと保存したフレーズ・音声・復習履歴は残ります。",
                "Remove media and subtitles; original files, phrases, clips and reviews stay.",
            )
        } else {
            t(
                "現在の字幕を置き換えます。前の履歴は保存されます。",
                "Replace the current subtitles; the previous edition is retained.",
            )
        };
        let body = if detail.is_empty() {
            message.to_owned()
        } else {
            format!("{detail}\n\n{message}")
        };
        let confirm_label = if action == Action::Remove {
            t("ライブラリから除外する", "Remove from library")
        } else if action == Action::Import {
            t("字幕ファイルを選ぶ", "Choose subtitle file")
        } else {
            t("この字幕へ切り替える", "Use these subtitles")
        };
        let view = cx.entity().downgrade();
        let confirmed_action = action.clone();
        let modal = ConfirmModal {
            id: "media-confirm-modal",
            title: media_name.into(),
            body: body.into(),
            confirm_id: "confirm-media-change",
            confirm_label: confirm_label.into(),
            cancel_id: "cancel-media-change",
            cancel_label: t("キャンセル", "Cancel").into(),
            destructive: action == Action::Remove,
            on_confirm: Rc::new(move |_, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.execute_action(confirmed_action.clone(), cx);
                });
            }),
        };
        self.session
            .update(cx, |session, cx| session.open_confirm(modal, cx));
    }

    fn action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy || self.removed || self.editors.read(cx).frozen() || self.retired(cx) {
            return;
        }
        if !matches!(action, Action::Relink | Action::Audio(_)) {
            self.request_confirm(action, cx);
            return;
        }
        self.execute_action(action, cx);
    }

    fn execute_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy || self.removed || self.editors.read(cx).frozen() || self.retired(cx) {
            return;
        }
        let view = cx.entity().downgrade();
        let id = self.id.clone();
        self.success = None;
        match self
            .owner
            .update(cx, |root, cx| root.perform_media(id, action, view, cx))
        {
            Ok(Ok(())) => {
                self.busy = true;
                self.inspecting = false;
                self.error = None;
            }
            Ok(Err(error)) => self.error = Some(error),
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
    }
    pub fn finish(&mut self, action: Action, result: Result<bool, String>, cx: &mut Context<Self>) {
        self.busy = false;
        self.inspecting = false;
        match result {
            Ok(false) => {}
            Ok(true) => {
                if action == Action::Relink {
                    self.streams.clear();
                    self.streams_loaded = false;
                }
                self.removed = action == Action::Remove;
                let (ja, en) = match action {
                    Action::Relink => ("教材ファイルを変更しました", "Media file updated"),
                    Action::Remove => (
                        "ライブラリから除外しました",
                        "Media removed from the library",
                    ),
                    Action::Import | Action::Embedded(_) => {
                        ("字幕を取り込みました", "Subtitles imported")
                    }
                    Action::Audio(_) => ("音声トラックを変更しました", "Audio track updated"),
                    Action::RestoreVersion(_) => {
                        ("字幕を切り替えました", "Subtitle version changed")
                    }
                };
                self.success = Some(self.session.read(cx).text(ja, en));
                self.session.update(cx, |session, cx| {
                    session.toast(
                        super::toasts::ToastKind::Success,
                        None,
                        session.text(ja, en),
                        cx,
                    )
                });
                if !self.removed {
                    self.versions(cx);
                }
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }
}
impl Render for MediaView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ja = self.session.read(cx).text("ja", "en") == "ja";
        let t =
            move |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
        let media = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.media.iter().find(|media| media.id == self.id))
            .cloned();
        let active_audio = media.as_ref().and_then(|media| media.audio_stream_index);
        let disabled =
            self.busy || self.removed || self.editors.read(cx).frozen() || self.retired(cx);
        let media_name = media
            .as_ref()
            .map(|media| media.title.clone())
            .unwrap_or_else(|| t("教材", "Media").into());
        let tokens = surfaces(cx);
        let no_subtitles =
            self.streams_loaded && !self.streams.iter().any(|stream| stream.kind == "subtitle");
        let unsupported_subtitles = self.streams_loaded
            && !no_subtitles
            && !self
                .streams
                .iter()
                .any(|stream| stream.kind == "subtitle" && stream.supported_text);
        column().id("media-management").size_full().min_h(px(0.)).min_w(px(0.)).gap_0().bg(tokens.flyout).text_color(cx.theme().foreground)
        .child(
            column()
                .flex_shrink_0()
                .px_6()
                .pt_5()
                .pb_4()
                .gap_1()
                .border_b_1()
                .border_color(tokens.flyout_border)
                .child(dialog_title(media_name.clone()).id("media-title").role(gpui_kit::accesskit::Role::Heading).aria_level(1).aria_label(media_name))
                .when_some(media.clone(), |body, media| body.child(muted(media.path))),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_h(px(0.))
                .min_w(px(0.))
                .child(
                    column()
                        .id("media-scroll")
                        .role(gpui_kit::accesskit::Role::ScrollView)
                        .accessibility_id("media-scroll")
                        .aria_label(t("教材の管理", "Manage media"))
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .p_6()
                        .gap_3()
        .when(self.retired(cx),|body|body.child(muted(t("データが復元されました。この画面を閉じて開き直してください。", "Data was restored; close and reopen this window."))))
        .child(row().flex_wrap()
            .child(button("media-relink").accessibility_id("media-relink").label(t("ファイルを再指定", "Relink file")).disabled(disabled).on_click(cx.listener(|this,_,_,cx|this.action(Action::Relink,cx))))
            .child(button("media-streams").accessibility_id("media-streams").label(t("音声・字幕トラックを確認", "Inspect tracks")).disabled(disabled).on_click(cx.listener(|this,_,_,cx|this.inspect(cx))))
            .child(button("media-subtitles").accessibility_id("media-subtitles").label(t("字幕ファイルを読み込む", "Import subtitles")).disabled(disabled).on_click(cx.listener(|this,_,_,cx|this.action(Action::Import,cx)))))
        .when(self.busy, |body| {
            body.child(
                row()
                    .gap_2()
                    .child(
                        Spinner::new()
                            .icon(Icon::new(IconName::RefreshCw))
                            .with_size(px(16.)),
                    )
                    .child(muted(if self.inspecting {
                        t("確認中…", "Inspecting…")
                    } else {
                        t("処理中…", "Processing…")
                    })),
            )
        })
        .child(muted(t("字幕ファイルは SRT または WebVTT を選択します。切り替えても、保存したフレーズの文脈・音声・復習履歴は保持します。", "Choose an SRT or WebVTT subtitle file. Saved phrases keep their context, audio and review history when subtitles change.")))
        .when(!self.streams_loaded, |body| body.child(muted(t("トラックを確認すると利用できる音声・字幕を表示します。初回はメディアツールをダウンロードする場合があります。", "Inspect tracks to see available audio and subtitles. Media tools may download on first use."))))
        .when(no_subtitles, |body| body.child(muted(t("埋め込み字幕はありません。字幕ファイルを読み込むか、AIに送る範囲を確認してください。", "No embedded subtitles were found. Import a subtitle file or review the audio to send for transcription."))))
        .when(unsupported_subtitles, |body| body.child(muted(t("画像などの非対応字幕は学習用に読み込めません。字幕ファイルか全編の文字起こしを利用してください。", "Unsupported captions, including image subtitles, cannot be imported for study. Use a subtitle file or full transcription."))))
        .when(no_subtitles || unsupported_subtitles, |body| body.when_some(media.clone().filter(|media| media.duration_ms > 0), |body, media| body.child(
            button("media-transcribe").self_start().accessibility_id("media-transcribe").label(t("全編の文字起こしを確認", "Review full transcription")).disabled(disabled)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let session = this.session.clone();
                    let intent = super::ai::AiIntent {
                        media_id: media.id.clone(), kind: super::ai::AiKind::Transcription,
                        start_ms: 0, end_ms: media.duration_ms, focus_term: None,
                    };
                    crate::ui::modals::close_then(window, cx, move |cx| {
                        session.update(cx, |session, cx| session.request_ai(intent, vec![], cx));
                    });
                })))))
        .children(self.streams.iter().map(|stream|{
            let action=if stream.kind=="audio"{Action::Audio(stream.index)}else{Action::Embedded(stream.index)};
            let is_active_audio = stream.kind == "audio" && active_audio == Some(stream.index);
            row().flex_wrap().gap_2().child(column().flex_1().min_w(px(0.)).gap_1()
                .child(row().flex_wrap().gap_2()
                    .child(format!("#{} {} · {} · {} {}",stream.index,if stream.kind=="audio" {t("音声", "Audio")} else {t("字幕", "Subtitles")},stream.codec,stream.language.as_deref().unwrap_or(""),stream.title.as_deref().unwrap_or("")))
                    .when(is_active_audio, |row| {
                        let label = t("使用中", "Active");
                        row.child(
                            div()
                                .id(("active-audio-track", stream.index as usize))
                                .test_support()
                                .role(gpui_kit::accesskit::Role::Label)
                                .accessibility_id(format!("active-audio-track-{}", stream.index))
                                .aria_value(label)
                                .child(status_tag(label, StatusTone::Accent, cx)),
                        )
                    }))
                .when(stream.kind!="audio"&&!stream.supported_text, |body| body.child(muted(t("画像字幕などの非対応形式のため、学習用に抽出できません。", "This subtitle format, such as image captions, cannot be extracted for study.")))))
                .child(compact_button(("use-track",stream.index as usize)).accessibility_id(format!("use-track-{}", stream.index)).label(if stream.kind=="audio"{t("この音声を使う", "Use audio")}else{t("字幕を抽出", "Extract subtitles")})
                .disabled(disabled||(stream.kind!="audio"&&!stream.supported_text)).on_click(cx.listener(move|this,_,_,cx|this.action(action.clone(),cx))))
        }))
        .child(div().pt_2().text_size(px(TEXT_SUBHEADING)).font_weight(gpui_kit::FontWeight::SEMIBOLD).child(t("保存された字幕の履歴", "Saved subtitle history")))
        .when(self.versions_loaded && self.versions.is_empty(), |body| body.child(muted(t("保存した字幕の履歴はありません。字幕を切り替えると、前の履歴がここに残ります。", "No saved subtitle history yet. Switching subtitles keeps the previous edition here."))))
        .children(self.versions.iter().enumerate().map(|(index,version)|{
            let id=version.id.clone();row().child(div().flex_1().child(format!("{} · {} · {} {}",format_timestamp(&version.created_at),version_label(&version.label, ja),version.segments.len(),t("行", "rows"))))
            .child(compact_button(("restore-subtitles",index)).accessibility_id(format!("restore-subtitles-{index}")).label(t("この字幕へ切り替える", "Use these subtitles")).disabled(disabled).on_click(cx.listener(move|this,_,_,cx|this.action(Action::RestoreVersion(id.clone()),cx))))
        }))
        .child(row().pt_4().border_t_1().border_color(tokens.flyout_border).child(button("remove-media").danger().accessibility_id("remove-media").label(t("ライブラリから除外", "Remove from library")).disabled(disabled).on_click(cx.listener(|this,_,_,cx|this.action(Action::Remove,cx)))))
        .children(super::motion_controls::collapsible_reveal(
            "media-error-reveal",
            self.error
                .clone()
                .map(|error| Alert::error("media-error", error).small().into_any_element()),
            false,
            window,
            cx,
        )),
                )
                .child(Scrollbar::vertical("media-scrollbar", &self.scroll)),
        )
        .child(
            row()
                .flex_shrink_0()
                .justify_end()
                .px_6()
                .py_4()
                .border_t_1()
                .border_color(tokens.flyout_border)
                .child(div().flex_1().min_w_0().mr_3().when_some(
                    self.success.filter(|_| self.error.is_none()),
                    |slot, message| slot.child(super::toasts::ToastKind::Success.status("media-success", message, cx))
                ))
                .child(
                    button("close-media")
                        .accessibility_id("close-media")
                        .label(t("閉じる", "Close"))
                        .disabled(self.busy)
                        .on_click(|_, window, cx| {
                            crate::ui::modals::request_close(window, cx);
                        }),
                ),
        )
    }
}

fn format_timestamp(raw: &str) -> String {
    surtitle_core::datetime::parse_rfc3339(raw)
        .map(|timestamp| super::format_local_date_time(timestamp.datetime()))
        .unwrap_or_else(|_| raw.to_owned())
}

fn version_label(label: &str, ja: bool) -> String {
    let t = |ja_text: &'static str, en_text: &'static str| if ja { ja_text } else { en_text };
    match label {
        "Before importing an external subtitle file" => t(
            "外部字幕ファイルを読み込む前",
            "Before importing an external subtitle file",
        )
        .into(),
        "Before importing embedded subtitles" => t(
            "埋め込み字幕を抽出する前",
            "Before importing embedded subtitles",
        )
        .into(),
        "Before applying generated subtitles" => t(
            "文字起こし・生成字幕を適用する前",
            "Before applying generated subtitles",
        )
        .into(),
        "Before restoring a saved version" => t(
            "保存された履歴へ切り替える前",
            "Before restoring a saved version",
        )
        .into(),
        "Before switch" => t("字幕を切り替える前", "Before switching subtitles").into(),
        _ => label.to_owned(),
    }
}
