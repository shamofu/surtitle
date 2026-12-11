//! GPUI lifetime owner for the durable import workspace and owned import dialog.
use super::{
    editors::FlushFuture,
    session::{Backend, Session},
};
use crate::{
    application::library::{ImportRequest, LocalMediaImportResult, MediaFileValidation},
    commands,
};
use gpui_kit::{AppContext, Context, Entity};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use surtitle_core::workspace::{ArchiveUiDraft, SaveUiDraft, UiDraft};

mod dialog;
use super::languages;
mod workspace;
pub(super) use dialog::ImportDialog;
pub(in crate::ui) use dialog::error_text;
use workspace::{ImportStore, Task, Workspace};
pub(super) use workspace::{Status, View};

struct Store(Backend);
impl ImportStore for Store {
    fn load(&self) -> Task<(Option<UiDraft>, String, String)> {
        let backend = self.0.clone();
        Box::pin(async move {
            let state = backend.state;
            backend
                .host
                .runtime()
                .spawn_blocking(move || {
                    let draft = commands::ui_drafts::get_ui_draft(
                        &state,
                        "import".into(),
                        "default".into(),
                    )?;
                    let settings = state.settings().map_err(|error| error.to_string())?;
                    Ok((
                        draft,
                        settings.learning_language,
                        settings.explanation_language,
                    ))
                })
                .await
                .map_err(|error| error.to_string())?
        })
    }
    fn save(&self, revision: u64, fields: BTreeMap<String, String>) -> Task<UiDraft> {
        let backend = self.0.clone();
        Box::pin(async move {
            let state = backend.state;
            backend
                .host
                .runtime()
                .spawn_blocking(move || {
                    commands::ui_drafts::save_ui_draft(
                        &state,
                        SaveUiDraft {
                            kind: "import".into(),
                            entity_id: "default".into(),
                            expected_revision: revision,
                            fields,
                        },
                    )
                })
                .await
                .map_err(|error| error.to_string())?
        })
    }
    fn archive(&self, fields: BTreeMap<String, String>) -> Task<()> {
        let backend = self.0.clone();
        Box::pin(async move {
            let state = backend.state;
            backend
                .host
                .runtime()
                .spawn_blocking(move || {
                    commands::ui_drafts::archive_ui_draft(
                        &state,
                        ArchiveUiDraft {
                            kind: "import".into(),
                            entity_id: "default".into(),
                            fields,
                        },
                    )
                    .map(|_| ())
                })
                .await
                .map_err(|error| error.to_string())?
        })
    }
    fn validate(
        &self,
        paths: Vec<String>,
        learning: String,
        explanation: String,
    ) -> Task<Vec<MediaFileValidation>> {
        let backend = self.0.clone();
        Box::pin(async move {
            let state = backend.state;
            backend
                .host
                .runtime()
                .spawn_blocking(move || {
                    crate::application::library::validate_media_files(
                        state,
                        paths,
                        learning,
                        explanation,
                    )
                })
                .await
                .map_err(|error| error.to_string())?
        })
    }
    fn import(&self, request: ImportRequest) -> Task<LocalMediaImportResult> {
        let state = self.0.state.clone();
        Box::pin(async move { commands::library::import_local_media(&state, request).await })
    }
}

pub(super) struct ImportWorkspace {
    pub(super) backend: Backend,
    shared: Arc<Workspace>,
}
pub(super) struct WatchFiles(pub Option<Vec<String>>);
impl gpui_kit::EventEmitter<WatchFiles> for ImportWorkspace {}
impl ImportWorkspace {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let backend = session.read(cx).backend.clone();
        let shared = Workspace::new(backend.generation.clone());
        backend
            .host
            .runtime()
            .spawn(shared.clone().run(Arc::new(Store(backend.clone()))));
        cx.spawn(async move |workspace, cx| {
            let mut previous = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                if workspace
                    .update(cx, |workspace, cx| {
                        let (changed, added) = workspace.shared.poll_changes();
                        if added > 0 {
                            session.update(cx, |session, cx| {
                                let message = if session.text("ja", "en") == "ja" {
                                    format!("教材を{added}件追加しました")
                                } else if added == 1 {
                                    "Added 1 item to the library".into()
                                } else {
                                    format!("Added {added} items to the library")
                                };
                                session.toast(super::toasts::ToastKind::Success, None, message, cx);
                            });
                        }
                        if previous != changed {
                            previous = changed;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self { backend, shared }
    }
    pub fn view(&self) -> View {
        self.shared.view()
    }
    pub fn flush(&self) -> FlushFuture {
        let ja = self
            .backend
            .state
            .settings()
            .map(|settings| settings.locale == "ja")
            .unwrap_or(false);
        let task = self.shared.flush();
        Box::pin(async move { task.await.map_err(|error| dialog::error_text(&error, ja)) })
    }
    pub fn freeze(&self, frozen: bool, cx: &mut Context<Self>) {
        self.shared.freeze(frozen);
        cx.notify();
    }
    pub fn invalidate_after_restore(&self, cx: &mut Context<Self>) -> Result<(), String> {
        let ja = self
            .backend
            .state
            .settings()
            .map(|settings| settings.locale == "ja")
            .unwrap_or(false);
        let result = self
            .shared
            .invalidate_after_restore()
            .map_err(|error| dialog::error_text(&error, ja));
        cx.notify();
        result
    }
    pub fn reload_after_discard(&self, cx: &mut Context<Self>) -> Result<(), String> {
        let ja = self
            .backend
            .state
            .settings()
            .map(|settings| settings.locale == "ja")
            .unwrap_or(false);
        let result = self
            .shared
            .reload_after_discard()
            .map_err(|error| dialog::error_text(&error, ja));
        cx.notify();
        result
    }
    pub fn add(&self, paths: Vec<String>, automatic: bool, cx: &mut Context<Self>) {
        self.shared.add(paths, automatic);
        cx.notify();
    }
    pub fn languages(
        &self,
        learning: Option<String>,
        explanation: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.shared.languages(learning, explanation);
        cx.notify();
    }
    pub fn title(&self, id: u64, value: String, cx: &mut Context<Self>) {
        self.shared.title(id, value);
        cx.notify();
    }
    pub fn remove(&self, id: u64, cx: &mut Context<Self>) {
        self.shared.remove(id);
        cx.notify();
    }
    pub fn clear(&self, cx: &mut Context<Self>) {
        self.shared.clear();
        cx.notify();
    }
    pub fn retry(&self, ids: Option<Vec<u64>>, automatic: bool, cx: &mut Context<Self>) {
        self.shared.retry(ids, automatic);
        cx.notify();
    }
    pub fn submit(&self, cx: &mut Context<Self>) {
        self.shared.submit();
        cx.notify();
    }
    pub fn pick(&self, automatic: bool, cx: &mut Context<Self>) {
        if !self.shared.begin_picker() {
            return;
        }
        let shared = self.shared.clone();
        // No display-generation filter: a picker already opened remains part of
        // the import close/restore barrier until its actual result is collected.
        self.backend.host.runtime().spawn(async move {
            let result = commands::library::select_media_files().await;
            shared.end_picker(result, automatic);
        });
        cx.notify();
    }
}

pub(super) fn open(
    session: Entity<Session>,
    workspace: Entity<ImportWorkspace>,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
) -> Entity<ImportDialog> {
    cx.new(|cx| ImportDialog::new(session, workspace, window, cx))
}
