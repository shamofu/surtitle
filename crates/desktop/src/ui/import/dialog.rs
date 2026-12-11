use super::{ImportWorkspace, Status, WatchFiles, languages, workspace};
use crate::ui::{
    session::{Route, Session, UiEvent},
    style::*,
};
use gpui_kit::base::{Disableable, Selectable, StyledExt, TestSupportExt};
use gpui_kit::component::{
    ActiveTheme,
    button::ButtonVariants,
    input::{Input, InputEditsEvent, InputState},
};
use gpui_kit::{
    AppContext, Context, Entity, ExternalPaths, ScrollHandle, Subscription, Window, div,
    prelude::*, px,
};
use std::collections::BTreeMap;

struct InputBinding {
    state: Entity<InputState>,
    delivered: String,
}
impl InputBinding {
    fn sync(&mut self, value: &str, window: &mut Window, cx: &mut Context<ImportDialog>) {
        let current = self.state.read(cx).value().to_string();
        // A service completion must not replace input whose immutable edit event
        // is still queued for delivery to the durable workspace.
        if current == self.delivered && current != value {
            self.state.update(cx, |input, cx| {
                input.set_value(value.to_owned(), window, cx)
            });
            self.delivered = value.into();
        }
    }
}

pub(crate) struct ImportDialog {
    session: Entity<Session>,
    workspace: Entity<ImportWorkspace>,
    learning: InputBinding,
    explanation: InputBinding,
    titles: BTreeMap<u64, InputBinding>,
    subscriptions: Vec<Subscription>,
    watch_path: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    language_options: bool,
    scroll: ScrollHandle,
}
impl ImportDialog {
    pub(super) fn new(
        session: Entity<Session>,
        workspace: Entity<ImportWorkspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let language_placeholder = session
            .read(cx)
            .text("言語名またはコード", "Language or code");
        let learning = cx.new(|cx| InputState::new(window, cx).placeholder(language_placeholder));
        let explanation =
            cx.new(|cx| InputState::new(window, cx).placeholder(language_placeholder));
        let mut subscriptions = vec![];
        subscriptions.push(cx.subscribe_in(
            &workspace,
            window,
            |this, _, event: &WatchFiles, window, cx| {
                this.watch_files(event.0.clone(), window, cx);
            },
        ));
        subscriptions.push(
            cx.subscribe(&learning, |this, _, event: &InputEditsEvent, cx| {
                if let Some((_, text)) = event.edits().last() {
                    let raw = text.to_string();
                    this.learning.delivered = raw.clone();
                    if this.workspace.read(cx).view().learning != raw {
                        this.workspace
                            .update(cx, |workspace, cx| workspace.languages(Some(raw), None, cx));
                    }
                }
            }),
        );
        subscriptions.push(
            cx.subscribe(&explanation, |this, _, event: &InputEditsEvent, cx| {
                if let Some((_, text)) = event.edits().last() {
                    let raw = text.to_string();
                    this.explanation.delivered = raw.clone();
                    if this.workspace.read(cx).view().explanation != raw {
                        this.workspace
                            .update(cx, |workspace, cx| workspace.languages(None, Some(raw), cx));
                    }
                }
            }),
        );
        subscriptions.push(cx.observe_in(&workspace, window, |this, _, window, cx| {
            this.sync(window, cx);
            this.open_requested_media(window, cx);
            cx.notify();
        }));
        subscriptions.push(cx.subscribe_in(
            &session,
            window,
            |this, _, event: &UiEvent, window, cx| {
                if matches!(event, UiEvent::Snapshot) {
                    let language_placeholder = this
                        .session
                        .read(cx)
                        .text("言語名またはコード", "Language or code");
                    let title_placeholder = this
                        .session
                        .read(cx)
                        .text("タイトル（省略可）", "Optional title");
                    this.learning.state.update(cx, |input, cx| {
                        input.set_placeholder(language_placeholder, window, cx)
                    });
                    this.explanation.state.update(cx, |input, cx| {
                        input.set_placeholder(language_placeholder, window, cx)
                    });
                    for binding in this.titles.values() {
                        binding.state.update(cx, |input, cx| {
                            input.set_placeholder(title_placeholder, window, cx)
                        });
                    }
                    this.open_requested_media(window, cx);
                }
                cx.notify();
            },
        ));
        let mut this = Self {
            session,
            workspace,
            learning: InputBinding {
                state: learning,
                delivered: String::new(),
            },
            explanation: InputBinding {
                state: explanation,
                delivered: String::new(),
            },
            titles: BTreeMap::new(),
            subscriptions,
            watch_path: Default::default(),
            language_options: false,
            scroll: ScrollHandle::new(),
        };
        this.sync(window, cx);
        this
    }
    pub(in crate::ui) fn can_close(&self, cx: &gpui_kit::App) -> bool {
        let flush = self.workspace.read(cx).flush();
        self.session
            .read(cx)
            .backend
            .host
            .runtime()
            .spawn(async move {
                let _ = flush.await;
            });
        true
    }
    pub(super) fn watch_files(
        &mut self,
        paths: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shared = self.workspace.read(cx).shared.clone();
        let target = self.watch_path.clone();
        if let Some(paths) = paths {
            *target.lock().unwrap() = (paths.len() == 1).then(|| paths[0].clone());
            shared.add(paths, true);
            self.open_requested_media(window, cx);
        } else if shared.begin_picker() {
            *target.lock().unwrap() = None;
            self.session
                .read(cx)
                .backend
                .host
                .runtime()
                .spawn(async move {
                    let result = crate::commands::library::select_media_files().await;
                    *target.lock().unwrap() = result
                        .as_ref()
                        .ok()
                        .and_then(|paths| (paths.len() == 1).then(|| paths[0].clone()));
                    shared.end_picker(result, true);
                });
        }
    }

    fn open_requested_media(&self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.workspace.read(cx).view();
        if !view.ready || view.frozen || view.picking {
            return;
        }
        let mut target = self.watch_path.lock().unwrap();
        let Some(path) = target.as_ref() else {
            return;
        };
        let pair = workspace::language_pair(&view.learning, &view.explanation);
        let Some(row) = view.rows.iter().find(|row| {
            row.language_pair == pair
                && (row.input_path.eq_ignore_ascii_case(path)
                    || row.path().eq_ignore_ascii_case(path))
        }) else {
            return;
        };
        if matches!(row.status, Status::Failed | Status::Invalid) {
            *target = None;
            return;
        }
        if let Some(media) = row.media_id.clone()
            && self
                .session
                .read(cx)
                .snapshot
                .as_ref()
                .is_some_and(|s| s.media.iter().any(|m| m.id == media))
        {
            *target = None;
            let session = self.session.clone();
            crate::ui::modals::close_then(window, cx, move |cx| {
                session.update(cx, |session, cx| session.navigate(Route::Study(media), cx));
            });
        }
    }
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.workspace.read(cx).view();
        self.learning.sync(&view.learning, window, cx);
        self.explanation.sync(&view.explanation, window, cx);
        self.titles
            .retain(|id, _| view.rows.iter().any(|row| row.id == *id));
        let title_placeholder = self
            .session
            .read(cx)
            .text("タイトル（省略可）", "Optional title");
        for row in view.rows {
            if !self.titles.contains_key(&row.id) {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(title_placeholder));
                let id = row.id;
                self.subscriptions.push(cx.subscribe(
                    &input,
                    move |this, _, event: &InputEditsEvent, cx| {
                        if let Some((_, text)) = event.edits().last() {
                            let raw = text.to_string();
                            if let Some(binding) = this.titles.get_mut(&id) {
                                binding.delivered = raw.clone();
                            }
                            if this
                                .workspace
                                .read(cx)
                                .view()
                                .rows
                                .iter()
                                .any(|row| row.id == id && row.title != raw)
                            {
                                this.workspace
                                    .update(cx, |workspace, cx| workspace.title(id, raw, cx));
                            }
                        }
                    },
                ));
                self.titles.insert(
                    id,
                    InputBinding {
                        state: input,
                        delivered: String::new(),
                    },
                );
            }
            self.titles
                .get_mut(&row.id)
                .unwrap()
                .sync(&row.title, window, cx);
        }
    }
}
impl Render for ImportDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = self.workspace.read(cx).view();
        let session = self.session.read(cx);
        let ja = session.text("ja", "en") == "ja";
        let t = move |j: &'static str, e: &'static str| if ja { j } else { e };
        let disabled = view.frozen;
        let busy = view.busy;
        let has_ready = view.rows.iter().any(|row| row.status == Status::Ready);
        let failed = view
            .rows
            .iter()
            .filter(|row| matches!(row.status, Status::Failed | Status::Invalid))
            .map(|row| row.id)
            .collect::<Vec<_>>();
        let completed = view
            .rows
            .iter()
            .filter(|row| {
                matches!(
                    row.status,
                    Status::Imported | Status::Existing | Status::Invalid | Status::Failed
                )
            })
            .count();
        let tokens = surfaces(cx);
        column().id("import-dialog").size_full().min_h(px(0.)).min_w(px(0.)).p_5().bg(tokens.flyout).text_color(cx.theme().foreground)
            .border_2().border_color(cx.theme().transparent)
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.border_2().border_color(cx.theme().primary))
            .on_drop(cx.listener(|this,paths:&ExternalPaths,_,cx|{this.workspace.update(cx,|workspace,cx|workspace.add(paths.paths().iter().map(|path|path.to_string_lossy().into_owned()).collect(),true,cx));}))
            .child(dialog_title(t("作品を追加","Add video or audio")).id("import-title").role(gpui_kit::accesskit::Role::Heading).aria_level(1).aria_label(t("作品を追加","Add video or audio")))
            .child(muted(t("取り込みだけでは AI を実行しません。画面を閉じても取り込みと入力の保存は続きます。","Importing does not run AI. Work and autosave continue when this dialog closes.")))

            .child(row().flex_wrap()
                .child(button("import-pick").primary().label(t("動画・音声を選んで追加","Choose and add files")).accessibility_id("import-pick").disabled(disabled||view.picking||!view.ready)
                    .on_click(cx.listener(|this,_,_,cx|{this.workspace.update(cx,|workspace,cx|workspace.pick(true,cx));})))
                .child(button("import-review-files").label(t("タイトルを確認して追加","Review titles first")).accessibility_id("import-review-files").disabled(disabled||view.picking||!view.ready)
                    .on_click(cx.listener(|this,_,_,cx|{this.workspace.update(cx,|workspace,cx|workspace.pick(false,cx));})))
                .child(button("import-clear").label(t("一覧をクリア","Clear list")).accessibility_id("import-clear").disabled(disabled||busy)
                    .on_click(cx.listener(|this,_,_,cx|{this.workspace.update(cx,|workspace,cx|workspace.clear(cx));}))))
            .child(muted(t("MP4 · MKV · WEBM · MOV · AVI · MP3 · WAV · FLAC（ファイルをここへドロップできます）","MP4 · MKV · WEBM · MOV · AVI · MP3 · WAV · FLAC. Drop files anywhere in this dialog.")))
            .child(button("import-language-options").ghost().self_start()
                .label(format!("{} → {} · {}", languages::resolve(&view.learning), languages::resolve(&view.explanation), t("言語を変更", "Change languages")))
                .on_click(cx.listener(|this,_,_,cx|{this.language_options = !this.language_options;cx.notify();})))
            .children(crate::ui::motion_controls::collapsible_reveal(
                "import-language-options-reveal",
                self.language_options.then(|| {
                    row()
                        .items_start()
                        .children(
                            [
                                (
                                    "learning",
                                    t("学習する言語", "Learning language"),
                                    self.learning.state.clone(),
                                    view.learning.clone(),
                                ),
                                (
                                    "explanation",
                                    t("説明・翻訳の言語", "Explanation language"),
                                    self.explanation.state.clone(),
                                    view.explanation.clone(),
                                ),
                            ]
                            .into_iter()
                            .map(|(kind, label, input, raw)| {
                                let resolved = languages::resolve(&raw);
                                column()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(muted(label))
                                    .child(
                                        Input::new(&input)
                                            .accessibility_id(format!("import-{kind}-language"))
                                            .aria_label(label)
                                            .disabled(disabled),
                                    )
                                    .child(
                                        div()
                                            .id(gpui_kit::SharedString::from(format!(
                                                "import-{kind}-suggestions"
                                            )))
                                            .h(px(80.))
                                            .w_full()
                                            .overflow_y_scroll()
                                            .child(row().flex_wrap().gap_1().children(
                                                languages::matches(&raw).into_iter().map(
                                                    |(code, japanese, english)| {
                                                        let selected = !raw.trim().is_empty()
                                                            && resolved.eq_ignore_ascii_case(code);
                                                        compact_button(gpui_kit::SharedString::from(
                                                            format!("import-language-{kind}-{code}"),
                                                        ))
                                                        .label(format!(
                                                            "{} · {code}",
                                                            if ja { japanese } else { english }
                                                        ))
                                                        .accessibility_id(format!(
                                                            "import-{kind}-{code}"
                                                        ))
                                                        .selected(selected)
                                                        .disabled(disabled)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.workspace.update(
                                                                    cx,
                                                                    |workspace, cx| {
                                                                        workspace.languages(
                                                                            (kind == "learning")
                                                                                .then(|| {
                                                                                    code.into()
                                                                                }),
                                                                            (kind == "explanation")
                                                                                .then(|| {
                                                                                    code.into()
                                                                                }),
                                                                            cx,
                                                                        )
                                                                    },
                                                                );
                                                            },
                                                        ))
                                                    },
                                                ),
                                            )),
                                    )
                            }),
                        )
                        .into_any_element()
                }),
                false,
                window,
                cx,
            ))
            .child(div().relative().flex_1().min_h(px(0.)).child(column().id("import-rows").size_full().overflow_y_scroll().track_scroll(&self.scroll).gap_2()
                .when(view.rows.is_empty(),|body|body.child(muted(t("追加するローカルファイルを選択してください。","Choose local files to add."))))
                .children(view.rows.iter().map(|item|{
                    let id=item.id;let status=match item.status {Status::Checking|Status::Validating=>t("ファイルを確認中…","Checking file…"),Status::Ready=>t("タイトルを確認し、下のボタンで追加","Review title, then add below"),Status::Queued|Status::Importing=>t("追加中…","Adding…"),Status::Imported=>t("追加しました","Added"),Status::Existing=>t("追加済み（既存の作品を維持）","Already in library · original preserved"),Status::Invalid=>t("読み込めないファイルです","This file cannot be imported"),Status::Failed=>t("追加できませんでした","Import failed")};
                    let status_message = format!("{status}{}", item.reason.as_ref().map(|reason| format!(" · {}", reason_text(reason, ja))).unwrap_or_default());
                    let media=item.media_id.clone();let title_input=self.titles.get(&id).map(|binding|binding.state.clone());
                    column().id(("import-row",id as usize)).test_support().flex_shrink_0().p_3().gap_1().rounded(px(RADIUS_SM)).bg(tokens.card).border_1().border_color(tokens.card_border)
                        .child(row().justify_between().child(div().font_semibold().child(file_name(&item.input_path)))
                            .child(compact_button(("remove-import",id as usize)).label(t("一覧から外す","Remove from list")).accessibility_id(format!("import-remove-{id}")).disabled(disabled||busy)
                                .on_click(cx.listener(move|this,_,_,cx|{this.workspace.update(cx,|workspace,cx|workspace.remove(id,cx));}))))
                        .child(muted(item.input_path.clone()))
                        .when_some(title_input,|body,input|body.child(Input::new(&input).accessibility_id(format!("import-title-{id}")).aria_label(t("作品のタイトル","Media title")).disabled(disabled||!item.editable())))
                        .child(column().id(("import-row-status",id as usize)).min_h(px(24.)).gap_1()
                            .child(div().id(("import-file-status", id as usize)).role(gpui_kit::accesskit::Role::Label).accessibility_id(format!("import-status-{id}")).aria_value(status_message.clone()).child(muted(status_message)))
                            .when_some(item.error.as_deref(),|body,error|body.child(div().text_color(cx.theme().danger).child(error_text(error, ja)))))
                        .child(div().h(px(36.)).children(media.map(|media|compact_button(("open-import",id as usize)).label(t("開く","Open")).accessibility_id(format!("import-open-{id}")).disabled(disabled)
                            .on_click(cx.listener(move|this,_,window,cx|{let session=this.session.clone();let media=media.clone();crate::ui::modals::close_then(window,cx,move|cx|{session.update(cx,|session,cx|session.navigate(Route::Study(media),cx));});})))))
                })))
                .child(crate::ui::scrollbar::Scrollbar::vertical("import-rows-scrollbar", &self.scroll)))
            .when(!view.rows.is_empty(), |body| {
                body.child(muted(if busy {
                    format!("{}  {completed} / {}", t("ファイルを追加中", "Adding files"), view.rows.len())
                } else {
                    format!("{completed} / {}", view.rows.len())
                }))
            })
            .child(div().id("import-error").flex_shrink_0().min_w_0()
                .children(view.error.as_deref().map(|error|div().text_color(cx.theme().danger).child(error_text(error, ja)))))
            .child(row().justify_between()
                .child(button("close-import").label(t("閉じる","Close")).accessibility_id("import-close").on_click(|_,window,cx| { crate::ui::modals::request_close(window,cx); }))
                .child(row()
                    .when(view.retryable, |actions| {
                        actions.child(button("retry-import").label(t("保存・失敗したファイルを再試行","Retry saving or failed files")).accessibility_id("import-retry")
                            .on_click(cx.listener(move|this,_,_,cx|{this.workspace.update(cx,|workspace,cx|workspace.retry(Some(failed.clone()),true,cx));})))
                    })
                    .when(has_ready, |actions| {
                        actions.child(button("submit-import").primary().label(t("確認したファイルを追加","Add reviewed files")).accessibility_id("import-submit").disabled(disabled)
                            .on_click(cx.listener(|this,_,_,cx|{this.workspace.update(cx,|workspace,cx|workspace.submit(cx));})))
                    })))
    }
}
fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .find(|part| !part.is_empty())
        .unwrap_or(path)
        .to_owned()
}
fn reason_text(reason: &str, ja: bool) -> &str {
    match (reason, ja) {
        ("invalidPath", true) => "絶対パスのファイルを選択してください",
        ("missing", true) => "ファイルが見つかりません",
        ("directory", true) => "フォルダーではなくファイルを選択してください",
        ("empty", true) => "ファイルが空です",
        ("unsupported", true) => "対応していない形式です",
        ("unreadable", true) => "ファイルを読み取れません",
        ("invalidPath", false) => "Choose an absolute path to a file",
        ("missing", false) => "The file no longer exists",
        ("directory", false) => "Choose files rather than a folder",
        ("empty", false) => "The file is empty",
        ("unsupported", false) => "This file type is not supported",
        ("unreadable", false) => "The file could not be read",
        _ => reason,
    }
}

pub(in crate::ui) fn error_text(error: &str, ja: bool) -> String {
    let t = |ja_text: &'static str, en_text: &'static str| {
        if ja { ja_text } else { en_text }.to_owned()
    };
    if let Some(detail) = error.strip_prefix(workspace::ERR_UNREADABLE_DRAFT_PREFIX) {
        return if ja {
            format!("未完了の取り込みファイルを読み込めませんでした: {detail}")
        } else {
            format!("Could not read unfinished import files: {detail}")
        };
    }
    match error {
        workspace::ERR_MISSING_LANGUAGES | "Enter both languages before retrying this file" => t(
            "再試行する前に、学習言語と説明言語の両方を入力してください。",
            "Enter both languages before retrying this file",
        ),
        workspace::ERR_WORKSPACE_CHANGED
        | "The workspace changed while import work was still running. Reopen imports." => t(
            "取り込み処理の途中でデータが変更されました。取り込み画面を開き直してください。",
            "The workspace changed while import work was still running. Reopen imports.",
        ),
        workspace::ERR_REVALIDATE | "Workspace changed; validate again" => t(
            "データが変更されたため、もう一度確認してください。",
            "Workspace changed; validate again",
        ),
        workspace::ERR_LOAD_FAILED | "Could not load unfinished imports" => t(
            "未完了の取り込みを読み込めませんでした。",
            "Could not load unfinished imports",
        ),
        workspace::ERR_RESTORE_FREEZE | "Restore requires imports to be frozen and fully saved" => {
            t(
                "復元する前に取り込みを一時停止して保存を完了してください。",
                "Restore requires imports to be frozen and fully saved",
            )
        }
        workspace::ERR_DISCARD_FREEZE
        | "Flush and freeze imports before discarding their draft" => t(
            "下書きを破棄する前に取り込みを保存完了・一時停止してください。",
            "Flush and freeze imports before discarding their draft",
        ),
        workspace::ERR_RESTORED | "A backup was restored; validate the original file again" => t(
            "バックアップが復元されたため、元のファイルをもう一度確認してください。",
            "A backup was restored; validate the original file again",
        ),
        workspace::ERR_CONFLICT_ARCHIVED
        | "Another window changed unfinished imports. This input was kept as a recovered draft." => {
            t(
                "別のウィンドウで未完了の取り込みが変更されたため、この入力は回復用の下書きとして保存しました。",
                "Another window changed unfinished imports. This input was kept as a recovered draft.",
            )
        }
        workspace::ERR_CONFLICT_RETRY
        | "Unfinished input changed in another window; retry explicitly" => t(
            "別のウィンドウで未完了の入力が変更されたため、明示的に再試行してください。",
            "Unfinished input changed in another window; retry explicitly",
        ),
        workspace::ERR_INTERRUPTED | "Interrupted; retry to continue" => t(
            "中断されました。再試行して続行できます。",
            "Interrupted; retry to continue",
        ),
        _ => error.to_owned(),
    }
}
