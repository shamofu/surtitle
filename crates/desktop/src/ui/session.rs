// SPDX-License-Identifier: GPL-3.0-or-later
//! In-process UI model. Services run on Tokio; results return to GPUI's executor.
use crate::{
    application::{
        AppState,
        ai::AppSnapshot,
        changes::{ChangeCheckpoint, DataChange},
    },
    commands,
    player::PlayerState,
    runtime::{DesktopEvent, DesktopHost},
};
use gpui_kit::{Context, EventEmitter};
use std::{
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

#[derive(Clone)]
pub(crate) struct Backend {
    pub state: AppState,
    pub host: DesktopHost,
    pub generation: Arc<AtomicU64>,
    pub in_flight: super::in_flight::InFlight,
    pub exclusive: Arc<AtomicBool>,
    #[cfg(test)]
    pub test_utc_ms: Arc<std::sync::atomic::AtomicI64>,
}

impl Backend {
    pub fn new(state: AppState, host: DesktopHost) -> Self {
        Self {
            state,
            host,
            generation: Arc::new(AtomicU64::new(0)),
            in_flight: Default::default(),
            exclusive: Arc::new(AtomicBool::new(false)),
            #[cfg(test)]
            test_utc_ms: Arc::new(std::sync::atomic::AtomicI64::new(i64::MIN)),
        }
    }

    pub fn utc_now(&self) -> time::OffsetDateTime {
        #[cfg(test)]
        {
            let at = self.test_utc_ms.load(Ordering::SeqCst);
            if at != i64::MIN {
                return surtitle_core::datetime::from_unix_millis(at)
                    .expect("valid test UTC timestamp");
            }
        }
        time::OffsetDateTime::now_utc()
    }

    #[cfg(test)]
    pub fn set_test_utc(&self, at: time::OffsetDateTime) {
        let millis = surtitle_core::datetime::unix_millis(at);
        assert_ne!(millis, i64::MIN, "reserved for the system clock");
        self.test_utc_ms.store(millis, Ordering::SeqCst);
    }
}

/// The async operation is polled on Tokio, never on GPUI's non-Tokio executor.
/// Invalidating a generation suppresses stale presentation, not the operation.
pub(crate) fn run<V: 'static, T: Send + 'static>(
    backend: &Backend,
    cx: &mut Context<V>,
    future: impl Future<Output = Result<T, String>> + Send + 'static,
    apply: impl FnOnce(&mut V, Result<T, String>, &mut Context<V>) + 'static,
) {
    let generation = backend.generation.clone();
    let started = generation.load(Ordering::Acquire);
    let operation = backend.in_flight.begin();
    let task = backend.host.runtime().spawn(future);
    cx.spawn(async move |view, cx| {
        let _operation = operation;
        let result = task
            .await
            .unwrap_or_else(|error| Err(format!("Operation interrupted: {error}")));
        if generation.load(Ordering::Acquire) == started {
            let _ = view.update(cx, |view, cx| {
                apply(view, result, cx);
                cx.notify();
            });
        }
    })
    .detach();
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StudyTarget {
    pub media_id: String,
    pub cue_id: Option<String>,
    pub position_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StudyUiMemo {
    pub media_id: String,
    pub companion_open: bool,
    pub companion_width: Option<u32>,
    pub search: String,
    pub marked_only: bool,
    pub show_translation: bool,
    pub follow: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Route {
    Library,
    Study(String),
    Cards,
    Review,
    Settings,
    Activity,
}

#[derive(Debug, Clone)]
pub(crate) enum SceneDestination {
    Recommendations,
    Examples(String),
    Notes(Vec<String>),
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub(crate) enum UiEvent {
    CloseStudyAi,
    ShowScenes {
        media_id: String,
        destination: SceneDestination,
    },
    PrepareCandidate(CandidateRequest),
    Changed(DataChange),
    Snapshot,
    Playback,
    Navigate(Route),
    OpenSettings(&'static str),
    ClearReviewScope,
    SurfaceClick,
    Transfer,
    Recovery,
    DraftStudy(String),
    ShowAiJob(String),
    AiEstimateDiscarded(String),
    AiApproved {
        source: super::ai::AiPanel,
        job_id: String,
    },
    ManageMedia(String),
    ManageSubtitles {
        media_id: String,
        stream_index: u32,
    },
    RebindAi {
        continuation_id: String,
        media_id: String,
    },
    ReboundAi {
        continuation_id: String,
        cues: Vec<surtitle_core::SubtitleSegment>,
    },
    Ai {
        intent: super::ai::AiIntent,
        cues: Vec<surtitle_core::SubtitleSegment>,
    },
    StartReview {
        language: Option<String>,
        media_id: Option<String>,
    },
    OpenImport,
    OpenCardEditor(Option<String>),
    OpenSourceEditor {
        key: crate::ui::source_editors::SourceKey,
        kind: String,
    },
    OpenConfirm(crate::ui::modals::ConfirmModal),
    CloseConfirm,
    Toast {
        kind: crate::ui::toasts::ToastKind,
        title: Option<String>,
        text: String,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct CandidateRequest {
    pub candidate: crate::application::ai::VocabularyCandidate,
    pub cues: Vec<surtitle_core::SubtitleSegment>,
    pub media_signature: String,
    reply: Arc<std::sync::Mutex<Option<CandidateReply>>>,
}
type CandidateResult = Result<surtitle_core::CaptureResult, String>;
type CandidateReply = tokio::sync::oneshot::Sender<CandidateResult>;
impl CandidateRequest {
    pub fn finish(&self, result: CandidateResult) {
        if let Ok(mut reply) = self.reply.lock()
            && let Some(reply) = reply.take()
        {
            let _ = reply.send(result);
        }
    }
}

pub(crate) struct Session {
    pub backend: Backend,
    pub snapshot: Option<Arc<AppSnapshot>>,
    japanese_while_loading: bool,
    pub player: PlayerState,
    pub error: Option<String>,
    pub preparation: Option<(String, surtitle_ai::PreparationProgress)>,
    pub ai_runtimes:
        std::collections::BTreeMap<String, crate::application::ai::runtime::RuntimeSnapshot>,
    pub operations: Vec<crate::application::operations::OperationProgress>,
    pub pending_study_target: Option<StudyTarget>,
    pub study_memo: Option<StudyUiMemo>,
    pub review_return_route: Option<Route>,
    pub review_source: Option<String>,
    pub(crate) modal_open: bool,
    checkpoint: Option<ChangeCheckpoint>,
    last_event: Option<(String, u64)>,
    refreshing: bool,
    dirty: bool,
}

impl EventEmitter<UiEvent> for Session {}

impl Session {
    pub fn new(backend: Backend, cx: &mut Context<Self>) -> Self {
        let japanese_while_loading = backend
            .state
            .settings()
            .map(|settings| settings.locale == "ja")
            .unwrap_or(true);
        let mut this = Self {
            backend,
            snapshot: None,
            japanese_while_loading,
            player: PlayerState::default(),
            error: None,
            preparation: None,
            ai_runtimes: Default::default(),
            operations: vec![],
            pending_study_target: None,
            study_memo: None,
            review_return_route: None,
            review_source: None,
            modal_open: false,
            checkpoint: None,
            last_event: None,
            refreshing: false,
            dirty: false,
        };
        this.refresh(cx);
        this
    }
    pub fn utc_now(&self) -> time::OffsetDateTime {
        self.backend.utc_now()
    }
    pub fn text<'a>(&self, ja: &'a str, en: &'a str) -> &'a str {
        if self
            .snapshot
            .as_ref()
            .map_or(self.japanese_while_loading, |snapshot| {
                snapshot.settings.locale == "ja"
            })
        {
            ja
        } else {
            en
        }
    }
    pub fn prepare_candidate(
        &mut self,
        candidate: crate::application::ai::VocabularyCandidate,
        cues: Vec<surtitle_core::SubtitleSegment>,
        media_signature: String,
        cx: &mut Context<Self>,
    ) -> tokio::sync::oneshot::Receiver<CandidateResult> {
        let (reply, receiver) = tokio::sync::oneshot::channel();
        cx.emit(UiEvent::PrepareCandidate(CandidateRequest {
            candidate,
            cues,
            media_signature,
            reply: Arc::new(std::sync::Mutex::new(Some(reply))),
        }));
        receiver
    }
    pub fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        cx.emit(UiEvent::Navigate(route));
    }
    pub fn open_study_at(&mut self, target: StudyTarget, cx: &mut Context<Self>) {
        let media_id = target.media_id.clone();
        self.pending_study_target = Some(target);
        cx.emit(UiEvent::Navigate(Route::Study(media_id)));
        cx.notify();
    }
    pub fn open_settings(&mut self, category: &'static str, cx: &mut Context<Self>) {
        cx.emit(UiEvent::OpenSettings(category));
    }
    pub fn clear_review_scope(&mut self, cx: &mut Context<Self>) {
        cx.emit(UiEvent::ClearReviewScope);
    }
    pub fn start_review(
        &mut self,
        language: Option<String>,
        media_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(UiEvent::StartReview { language, media_id });
    }
    #[allow(dead_code)]
    pub fn open_import(&mut self, cx: &mut Context<Self>) {
        cx.emit(UiEvent::OpenImport);
    }
    #[allow(dead_code)]
    pub fn open_card_editor(&mut self, card_id: Option<String>, cx: &mut Context<Self>) {
        cx.emit(UiEvent::OpenCardEditor(card_id));
    }
    #[allow(dead_code)]
    pub fn open_source_editor(
        &mut self,
        key: super::source_editors::SourceKey,
        kind: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(UiEvent::OpenSourceEditor {
            key,
            kind: kind.into(),
        });
    }
    #[allow(dead_code)]
    pub fn open_confirm(&mut self, modal: super::modals::ConfirmModal, cx: &mut Context<Self>) {
        cx.emit(UiEvent::OpenConfirm(modal));
    }
    #[allow(dead_code)]
    pub fn close_confirm(&mut self, cx: &mut Context<Self>) {
        cx.emit(UiEvent::CloseConfirm);
    }
    pub fn toast(
        &mut self,
        kind: super::toasts::ToastKind,
        title: Option<String>,
        text: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(UiEvent::Toast {
            kind,
            title,
            text: text.into(),
        });
    }
    pub fn request_transfer(&mut self, cx: &mut Context<Self>) {
        cx.emit(UiEvent::Transfer);
    }
    pub fn request_recovery(&mut self, cx: &mut Context<Self>) {
        cx.emit(UiEvent::Recovery);
    }
    pub fn request_draft_study(&mut self, id: String, cx: &mut Context<Self>) {
        cx.emit(UiEvent::DraftStudy(id));
    }
    pub fn manage_media(&mut self, id: String, cx: &mut Context<Self>) {
        cx.emit(UiEvent::ManageMedia(id));
    }
    pub fn request_rebind_ai(
        &mut self,
        continuation_id: String,
        media_id: String,
        cx: &mut Context<Self>,
    ) {
        cx.emit(UiEvent::RebindAi {
            continuation_id,
            media_id,
        });
    }
    pub fn confirm_ai_source(
        &mut self,
        continuation_id: String,
        cues: Vec<surtitle_core::SubtitleSegment>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(UiEvent::ReboundAi {
            continuation_id,
            cues,
        });
    }
    pub fn request_ai(
        &mut self,
        intent: super::ai::AiIntent,
        cues: Vec<surtitle_core::SubtitleSegment>,
        cx: &mut Context<Self>,
    ) {
        cx.emit(UiEvent::Ai { intent, cues });
    }
    pub fn ai_runtime(
        &self,
        job_id: &str,
    ) -> Option<&crate::application::ai::runtime::RuntimeSnapshot> {
        self.ai_runtimes.get(job_id)
    }
    pub fn reset_after_restore(&mut self, cx: &mut Context<Self>) {
        // run() retires an old generation's callback, including its refreshing
        // flag reset. Start the new generation without inheriting that flag.
        self.refreshing = false;
        self.dirty = false;
        if let Some(snapshot) = self.snapshot.take() {
            self.japanese_while_loading = snapshot.settings.locale == "ja";
        }
        self.checkpoint = None;
        self.last_event = None;
        self.error = None;
        self.preparation = None;
        self.ai_runtimes.clear();
        self.operations.clear();
        self.pending_study_target = None;
        self.study_memo = None;
        self.review_return_route = None;
        self.review_source = None;
        self.player = PlayerState::default();
        self.refresh(cx);
        cx.notify();
    }
    pub fn receive(&mut self, event: DesktopEvent, cx: &mut Context<Self>) {
        match event {
            DesktopEvent::DataChanged(change) => {
                if self.last_event.as_ref().is_some_and(|(epoch, revision)| {
                    *epoch == change.epoch && *revision >= change.revision
                }) {
                    return;
                }
                self.last_event = Some((change.epoch.clone(), change.revision));
                cx.emit(UiEvent::Changed(change));
                self.refresh(cx);
            }
            DesktopEvent::PlayerState(player) => {
                if player.revision < self.player.revision {
                    return;
                }
                self.player = player;
                cx.emit(UiEvent::Playback);
            }
            DesktopEvent::PlayerSurfaceClick => cx.emit(UiEvent::SurfaceClick),
            DesktopEvent::PreparationProgress {
                operation_id,
                progress,
            } => {
                self.preparation = Some((operation_id, progress));
            }
            DesktopEvent::AiRuntime(snapshot) => {
                let replace = self
                    .ai_runtimes
                    .get(&snapshot.job_id)
                    .is_none_or(|current| {
                        current.approval_id != snapshot.approval_id
                            || snapshot.revision >= current.revision
                    });
                if replace {
                    self.ai_runtimes.insert(snapshot.job_id.clone(), snapshot);
                }
            }
        }
        cx.notify();
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            self.dirty = true;
            return;
        }
        self.refreshing = true;
        self.dirty = false;
        let state = self.backend.state.clone();
        let runtime = self.backend.host.runtime().clone();
        run(
            &self.backend,
            cx,
            async move {
                runtime
                    .spawn_blocking(move || {
                        let before = commands::synchronization::get_change_checkpoint(&state)?;
                        let snapshot = commands::ai::get_app_snapshot(&state)?;
                        let operations = commands::media_tools::list_operation_progress(&state)?;
                        let after = commands::synchronization::get_change_checkpoint(&state)?;
                        Ok((before, snapshot, operations, after))
                    })
                    .await
                    .map_err(|error| error.to_string())?
            },
            |this, result, cx| {
                this.refreshing = false;
                match result {
                    Ok((before, snapshot, operations, after)) => {
                        // A snapshot spanning a committed mutation must be retried.
                        if before == after && !this.dirty {
                            #[cfg(feature = "e2e-test")]
                            if this
                                .snapshot
                                .as_ref()
                                .is_some_and(|old| old.candidates.len() > snapshot.candidates.len())
                            {
                                crate::candidate_timeline::CandidateEvent::CandidateSnapshotReceived {
                                    candidate_count: snapshot.candidates.len(),
                                    card_count: snapshot.cards.len(),
                                }.record();
                            }
                            this.snapshot = Some(Arc::new(snapshot));
                            this.operations = operations;
                            this.checkpoint = Some(after);
                            this.error = None;
                            cx.emit(UiEvent::Snapshot);
                        } else {
                            this.dirty = true;
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                if this.dirty {
                    this.refresh(cx);
                }
            },
        );
    }
}
