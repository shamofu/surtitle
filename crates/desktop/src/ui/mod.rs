// SPDX-License-Identifier: GPL-3.0-or-later
mod activity_window;
pub(crate) mod ai;
pub(crate) mod assets;
mod captions;
mod cards;
pub(crate) mod editors;
mod import;
mod in_flight;
mod keyboard;
mod library;
mod media;
pub(crate) mod motion;
mod motion_controls;
mod recovery;
pub(crate) mod session;
mod settings;
mod source_editors;
mod source_form;
mod study;
pub(crate) mod style;
#[cfg(test)]
mod tests;
mod transfer;

use crate::{
    application::AppState,
    runtime::{DesktopEvent, DesktopHost},
};
use editors::{EditorRegistry, FlushPurpose};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::component::button::{ButtonCustomVariant, ButtonVariants};
use gpui_kit::component::{
    ActiveTheme, Icon, Sizable, Theme, ThemeMode, WindowExt, alert::Alert, badge::Badge,
    spinner::Spinner,
};
use gpui_kit::{
    AppContext, Context, Entity, FontWeight, Subscription, Window, div, prelude::*, px,
};
use session::{Backend, Route, Session, UiEvent};
use std::{path::PathBuf, sync::mpsc::Receiver, time::Duration};
use style::Button;

fn format_date_time(date_time: time::OffsetDateTime) -> String {
    format!(
        "{} {:02}:{:02}",
        date_time.date(),
        date_time.hour(),
        date_time.minute()
    )
}

fn format_local_date_time(instant: time::OffsetDateTime) -> String {
    let offset = time::UtcOffset::local_offset_at(instant).unwrap_or(time::UtcOffset::UTC);
    format_date_time(instant.checked_to_offset(offset).unwrap_or(instant))
}

pub(crate) struct DesktopView {
    session: Entity<Session>,
    library: Entity<library::LibraryView>,
    editors: Entity<EditorRegistry>,
    sources: Entity<source_editors::SourceEditors>,
    study: Option<Entity<study::StudyView>>,
    cards: Entity<cards::CardsView>,
    review: Entity<cards::CardsView>,
    settings: Entity<settings::SettingsView>,
    ai: Entity<ai::AiView>,
    route: Route,
    last_study_media: Option<String>,
    last_nav_index: usize,
    motion_viewport: Option<gpui_kit::Size<gpui_kit::Pixels>>,
    navigation_focus: [gpui_kit::FocusHandle; 4],
    page_focus: gpui_kit::FocusHandle,
    close_pending: bool,
    close_ready: bool,
    transfer_pending: bool,
    recovery: Option<(gpui_kit::AnyWindowHandle, Entity<recovery::RecoveryView>)>,
    recovery_subscription: Option<Subscription>,
    activity_open: bool,
    activity_drawer: Entity<activity_window::ActivityDrawer>,
    activity_focus: gpui_kit::FocusHandle,
    error: Option<String>,
    _root: PathBuf,
    _subscriptions: Vec<Subscription>,
}
impl DesktopView {
    pub fn new(
        root: PathBuf,
        services: AppState,
        host: DesktopHost,
        events: Receiver<DesktopEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        style::init(cx);
        let backend = Backend::new(services, host);
        let editors = cx.new(|cx| EditorRegistry::new(backend.clone(), cx));
        let sources = cx.new(|cx| source_editors::SourceEditors::new(backend.clone(), cx));
        let session = cx.new(|cx| Session::new(backend, cx));
        let library = cx.new(|cx| library::LibraryView::new(session.clone(), window, cx));
        let cards = cx.new(|cx| {
            cards::CardsView::new(
                session.clone(),
                editors.clone(),
                sources.clone(),
                false,
                window,
                cx,
            )
        });
        let review = cx.new(|cx| {
            cards::CardsView::new(
                session.clone(),
                editors.clone(),
                sources.clone(),
                true,
                window,
                cx,
            )
        });
        let settings =
            cx.new(|cx| settings::SettingsView::new(session.clone(), editors.clone(), window, cx));
        let ai = cx.new(|cx| ai::AiView::new(session.clone(), editors.clone(), window, cx));
        let subscription =
            cx.subscribe_in(&session, window, |this, _, event: &UiEvent, window, cx| {
                if let UiEvent::Navigate(route) = event {
                    this.navigate(route.clone(), window, cx);
                }
                if let UiEvent::OpenSettings(_category) = event {
                    this.navigate(Route::Settings, window, cx);
                }
                if matches!(event, UiEvent::ClearReviewScope) {
                    this.review
                        .update(cx, |review, cx| review.set_scope(None, None, cx));
                }
                if let UiEvent::StartReview { language, media_id } = event {
                    let target_language = language.clone();
                    let target_media = media_id.clone();
                    this.review.update(cx, |review, cx| {
                        review.set_scope(target_language, target_media, cx)
                    });
                    this.navigate(Route::Review, window, cx);
                }
                if matches!(event, UiEvent::Snapshot) {
                    this.appearance(window, cx);
                    cx.notify();
                }
                if let UiEvent::Ai { intent, cues } = event {
                    this.ai.update(cx, |ai, cx| {
                        ai.request_for_cues(intent.clone(), cues.clone(), window, cx)
                    });
                }
                if let UiEvent::AiEstimateDiscarded(job_id) = event {
                    this.ai.update(cx, |ai, cx| ai.job_deleted(job_id, cx));
                }
                if let UiEvent::AiApproved { source, job_id } = event
                    && (this.activity_open
                        || matches!(this.route, Route::Study(_))
                            && this
                                .study
                                .as_ref()
                                .is_some_and(|study| study.read(cx).ai_visible()))
                    && this.ai.read(cx).current_panel() == Some(source)
                {
                    this.ai.update(cx, |ai, cx| {
                        ai.open_approved_job(job_id.clone(), window, cx)
                    });
                }
                if let UiEvent::PrepareCandidate(request) = event {
                    this.prepare_candidate(request.clone(), cx);
                }
                if let UiEvent::DraftStudy(media_id) = event {
                    this.ai.update(cx, |ai, cx| {
                        ai.open_draft_study(media_id.clone(), window, cx)
                    });
                }
                if let UiEvent::OpenAiJob(job_id) = event {
                    this.ai
                        .update(cx, |ai, cx| ai.open_job(job_id.clone(), window, cx));
                }
                if let UiEvent::ManageMedia(id) = event
                    && let Err(error) = media::open(
                        cx.entity().downgrade(),
                        this.session.clone(),
                        this.editors.clone(),
                        id.clone(),
                        cx,
                    )
                {
                    this.error = Some(error.to_string());
                }
                if let UiEvent::ManageSubtitles {
                    media_id,
                    stream_index,
                } = event
                    && let Err(error) = media::open_embedded(
                        cx.entity().downgrade(),
                        this.session.clone(),
                        this.editors.clone(),
                        media_id.clone(),
                        *stream_index,
                        cx,
                    )
                {
                    this.error = Some(error.to_string());
                }
                if let UiEvent::RebindAi {
                    continuation_id,
                    media_id,
                } = event
                {
                    this.navigate(Route::Study(media_id.clone()), window, cx);
                    if let Some(study) = this.study.as_ref() {
                        study.update(cx, |study, cx| study.rebind_ai(continuation_id.clone(), cx));
                    }
                }
                if let UiEvent::ReboundAi {
                    continuation_id,
                    cues,
                } = event
                {
                    this.ai.update(cx, |ai, cx| {
                        ai.rebind_request(continuation_id.clone(), cues.clone(), window, cx)
                    });
                }
                if matches!(event, UiEvent::Transfer) {
                    this.open_transfer(window, cx);
                }
                if matches!(event, UiEvent::Recovery) {
                    this.open_recovery(window, cx);
                }
                if let UiEvent::Changed(change) = event
                    && matches!(
                        change.domain,
                        crate::application::changes::ChangeDomain::Settings
                            | crate::application::changes::ChangeDomain::Cards
                    )
                {
                    this.editors
                        .update(cx, |editors, cx| editors.refresh_all(cx));
                }
            });
        let panel_subscription =
            cx.subscribe_in(&ai, window, |this, ai, _: &ai::PanelOpened, window, cx| {
                if let Some(media) = ai.read(cx).panel_media(cx) {
                    if this.activity_open {
                        this.hide_activity(cx);
                    }
                    this.navigate(Route::Study(media.clone()), window, cx);
                    if let Some(study) = &this.study
                        && study.read(cx).media_id == media
                    {
                        study.update(cx, |study, cx| study.show_ai(ai.clone(), window, cx));
                    }
                } else {
                    this.open_activity(window, cx);
                }
            });
        let appearance =
            cx.observe_window_appearance(window, |this, window, cx| this.appearance(window, cx));
        let activation =
            cx.observe_window_activation(window, |this, window, cx| this.appearance(window, cx));
        let mut previous_activity_error = session.read(cx).error.clone();
        let activity_errors = cx.observe(&session, move |_, session, cx| {
            let error = session.read(cx).error.clone();
            if error != previous_activity_error {
                previous_activity_error = error;
                cx.notify();
            }
        });
        let receiver_session = session.downgrade();
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let pending: Vec<_> = events.try_iter().collect();
                if view.upgrade().is_none() {
                    break;
                }
                if !pending.is_empty()
                    && receiver_session
                        .update(cx, |session, cx| {
                            for event in pending {
                                session.receive(event, cx);
                            }
                        })
                        .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let owner = cx.entity().downgrade();
        let activity_drawer = cx.new(|cx| {
            activity_window::ActivityDrawer::new(
                session.clone(),
                ai.clone(),
                move |window, cx| {
                    let _ = owner.update(cx, |this, cx| this.close_activity(true, window, cx));
                },
                cx,
            )
        });
        Self {
            session,
            library,
            editors,
            sources,
            study: None,
            cards,
            review,
            settings,
            ai,
            route: Route::Library,
            last_study_media: None,
            last_nav_index: 0,
            motion_viewport: None,
            navigation_focus: std::array::from_fn(|_| cx.focus_handle()),
            page_focus: cx.focus_handle(),
            close_pending: false,
            close_ready: false,
            transfer_pending: false,
            recovery: None,
            recovery_subscription: None,
            activity_open: false,
            activity_drawer,
            activity_focus: cx.focus_handle(),
            error: None,
            _root: root,
            _subscriptions: vec![
                subscription,
                panel_subscription,
                appearance,
                activation,
                activity_errors,
            ],
        }
    }
    fn exit_fullscreen(&mut self, cx: &mut Context<Self>) {
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let host = backend.host.clone();
        let request = crate::player::Control {
            action: "fullscreen".into(),
            value: Some(0.),
            start_ms: None,
            end_ms: None,
            bounds: None,
            track_kind: None,
        };
        session::run(
            &backend,
            cx,
            async move { crate::commands::playback::player_control(host, &state, request).await },
            |this, result, _| {
                if let Err(error) = result {
                    this.error = Some(error);
                }
            },
        );
    }
    fn navigate(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        if self.editors.read(cx).frozen() {
            return;
        }
        if route == Route::Activity {
            self.ai.update(cx, |ai, cx| ai.open_index(cx));
            self.open_activity(window, cx);
            return;
        }
        if self.activity_open {
            self.close_activity(false, window, cx);
        }
        self.error = None;
        if !matches!(route, Route::Study(_)) && window.is_fullscreen() {
            self.exit_fullscreen(cx);
        }
        if route == Route::Review && self.route != Route::Review {
            let previous = self.route.clone();
            self.session.update(cx, |session, _| {
                session.review_return_route = Some(previous);
                session.review_source = self
                    .last_study_media
                    .clone()
                    .or_else(|| session.snapshot.as_ref()?.recently_watched.first().cloned());
            });
        }
        if let Route::Study(media) = &route {
            self.last_study_media = Some(media.clone());
            if self
                .study
                .as_ref()
                .is_none_or(|study| study.read(cx).media_id != *media)
            {
                self.study.take();
                self.study = Some(cx.new(|cx| {
                    study::StudyView::new(
                        media.clone(),
                        self.session.clone(),
                        self.editors.clone(),
                        self.sources.clone(),
                        window,
                        cx,
                    )
                }));
            }
        } else {
            if self.study.is_some() {
                if let Err(error) = crate::commands::playback::cancel_pending_media_loads(
                    &self.session.read(cx).backend.state,
                ) {
                    self.error = Some(error);
                }
                let _ = self.session.read(cx).backend.state.pause_player();
            }
            let _ = self.session.read(cx).backend.state.hide_player_surface();
            self.study.take();
        }
        if self.route != route {
            // The outgoing view remains painted. Its selection and keyboard
            // focus must not survive the semantic navigation with it.
            gpui_kit::base::TextSelection::clear(window, cx);
            if matches!(route, Route::Library | Route::Cards | Route::Settings) {
                if window.is_fullscreen() {
                    // The header is absent in fullscreen; retain a dispatch
                    // path through the always-mounted page shell instead.
                    self.page_focus.focus(window, cx);
                } else {
                    let index = match route {
                        Route::Cards => 1,
                        Route::Settings => 3,
                        _ => 0,
                    };
                    self.navigation_focus[index].focus(window, cx);
                }
            }
        }
        if self.route != Route::Cards && route == Route::Cards {
            self.cards.update(cx, |cards, cx| cards.enter_notebook(cx));
        }
        self.route = route;
        if self.route == Route::Library {
            // Save the coordinated player clock before reading Library's snapshot.
            // Refresh on entry, without putting periodic playback in the change channel.
            if let Err(error) = self.session.read(cx).backend.state.playback_tick(true) {
                self.error = Some(error.to_string());
            }
            self.session.update(cx, |session, cx| session.refresh(cx));
        }
        if self.route == Route::Activity {
            self.ai.update(cx, |view, cx| view.entered(cx));
        }
        if self.route == Route::Review {
            // Files can be removed or restored while another page is open.
            if self
                .session
                .read(cx)
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| {
                    snapshot
                        .cards
                        .iter()
                        .flat_map(|card| &card.examples)
                        .any(|example| example.audio_path.is_some())
                })
            {
                self.session.update(cx, |session, cx| session.refresh(cx));
            }
            self.review.update(cx, |review, cx| {
                review.set_active(true);
                review.focus(window, cx);
            });
        } else {
            self.review.update(cx, |review, _| review.set_active(false));
        }
        cx.notify();
    }
    pub fn prepare_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.transfer_pending {
            return false;
        }
        if self.close_ready {
            return true;
        }
        if self.close_pending {
            return false;
        }
        if self.editors.read(cx).frozen() {
            return false;
        }
        self.close_pending = true;
        let flush = self.flush_all(FlushPurpose::Close, cx);
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = flush.await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.close_pending = false;
                    match result {
                        Ok(()) => {
                            this.close_ready = true;
                            if let Err(error) = crate::desktop::request_close(window) {
                                this.close_ready = false;
                                this.error = Some(error.to_string());
                                this.resume(cx);
                            }
                        }
                        Err(error) => {
                            this.error = Some(error);
                            this.resume(cx);
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        false
    }
    fn flush_all(&mut self, purpose: FlushPurpose, cx: &mut Context<Self>) -> editors::FlushFuture {
        if self.editors.read(cx).frozen() {
            let error = self
                .session
                .read(cx)
                .text(
                    "別の保存またはデータ処理が実行中です",
                    "Another save or data operation is still running",
                )
                .to_owned();
            return Box::pin(async move { Err(error) });
        }
        let closed_before_save = self
            .session
            .read(cx)
            .text(
                "入力が保存される前にアプリケーションが終了しました",
                "The application closed before input was saved",
            )
            .to_owned();
        self.session
            .read(cx)
            .backend
            .exclusive
            .store(true, std::sync::atomic::Ordering::Release);
        self.sources
            .update(cx, |sources, cx| sources.freeze(true, cx));
        self.library
            .update(cx, |library, cx| library.freeze(true, cx));
        let operations = self.session.read(cx).backend.in_flight.clone();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            // A domain save can finish by consuming its input. Freeze new input
            // first, collect that callback, and then flush its resulting draft.
            operations.drained().await;
            let futures = match this.update(cx, |this, cx| {
                let editing = this
                    .editors
                    .update(cx, |editors, cx| editors.flush_all(purpose, cx));
                let sources = this.sources.update(cx, |sources, _| sources.flush_all());
                let library = this.library.update(cx, |library, cx| library.flush(cx));
                let ai = this.ai.update(cx, |ai, cx| ai.flush_all(purpose, cx));
                [editing, sources, library, ai]
            }) {
                Ok(futures) => futures,
                Err(error) => {
                    let _ = sender.send(Err(error.to_string()));
                    return;
                }
            };
            let mut failure = None;
            for future in futures {
                if let Err(error) = future.await {
                    failure.get_or_insert(error);
                }
            }
            operations.drained().await;
            let _ = sender.send(failure.map_or(Ok(()), Err));
        })
        .detach();
        cx.notify();
        Box::pin(async move { receiver.await.map_err(|_| closed_before_save)? })
    }
    fn resume(&mut self, cx: &mut Context<Self>) {
        self.session
            .read(cx)
            .backend
            .exclusive
            .store(false, std::sync::atomic::Ordering::Release);
        self.sources
            .update(cx, |sources, cx| sources.freeze(false, cx));
        self.library
            .update(cx, |library, cx| library.freeze(false, cx));
        if let Err(error) = self.editors.update(cx, |editors, cx| editors.resume(cx)) {
            self.error = Some(error);
        }
        if let Err(error) = self.ai.update(cx, |ai, cx| ai.resume(cx)) {
            self.error = Some(error);
        }
    }
    fn open_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ai.update(cx, |ai, cx| ai.entered(cx));
        self.activity_open = true;
        if window.is_fullscreen() {
            self.exit_fullscreen(cx);
        }
        if let Some(study) = &self.study {
            study.update(cx, |study, cx| study.set_activity_visible(true, cx));
        }
        let close_focus = self.activity_drawer.read(cx).close_focus();
        close_focus.focus(window, cx);
        cx.notify();
    }
    fn toggle_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.activity_open {
            self.close_activity(true, window, cx);
        } else {
            self.ai.update(cx, |ai, cx| ai.open_index(cx));
            self.open_activity(window, cx);
        }
    }
    fn close_activity(&mut self, restore_focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.activity_open {
            return;
        }
        self.hide_activity(cx);
        let media = match &self.route {
            Route::Study(id) if restore_focus => Some(id.as_str()),
            _ => None,
        };
        self.ai.update(cx, |ai, cx| ai.return_from_index(media, cx));
        if restore_focus {
            self.activity_focus.focus(window, cx);
        }
        cx.notify();
    }
    fn hide_activity(&mut self, cx: &mut Context<Self>) {
        self.activity_open = false;
        if let Some(study) = &self.study {
            study.update(cx, |study, cx| study.set_activity_visible(false, cx));
        }
        cx.notify();
    }
    fn appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.session.read(cx).snapshot.clone() else {
            return;
        };
        let mode = match snapshot.settings.theme.as_str() {
            "light" => ThemeMode::Light,
            "dark" => ThemeMode::Dark,
            _ => window.appearance().into(),
        };
        if cx.theme().mode != mode {
            Theme::change(mode, Some(window), cx);
        }
        let _ = crate::desktop::set_caption_theme(window, mode == ThemeMode::Dark);
        match snapshot.settings.motion_preference.as_str() {
            "reduce" => cx.set_reduce_motion(true),
            "full" => cx.set_reduce_motion(false),
            _ => {
                if let Some(reduce) = style::system_reduced_motion() {
                    cx.set_reduce_motion(reduce);
                }
            }
        }
    }
    fn open_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editors.read(cx).frozen() {
            return;
        }
        let media_id = match &self.route {
            Route::Study(id) => Some(id.clone()),
            _ => None,
        };
        if let Err(error) = transfer::open(
            cx.entity().downgrade(),
            self.session.clone(),
            media_id,
            window.window_handle(),
            cx,
        ) {
            self.error = Some(error.to_string());
            cx.notify();
        }
    }
    fn open_recovery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editors.read(cx).frozen() {
            return;
        }
        if let Some((handle, _)) = self.recovery.as_ref()
            && handle
                .update(cx, |_, window, cx| {
                    crate::desktop::dialog::activate(window, cx)
                })
                .is_ok()
        {
            return;
        }
        match recovery::open(
            self.session.clone(),
            self.editors.clone(),
            self.sources.clone(),
            cx,
        ) {
            Ok((handle, view)) => {
                self.recovery_subscription = Some(cx.subscribe_in(
                    &view,
                    window,
                    |this, view, event: &recovery::RecoveryAction, window, cx| match event {
                        recovery::RecoveryAction::OpenUi { draft, recover } => {
                            this.open_ui_draft(draft.clone(), *recover, window, cx)
                        }
                        recovery::RecoveryAction::OpenAi { id } => {
                            this.navigate(Route::Activity, window, cx);
                            this.ai
                                .update(cx, |ai, cx| ai.open_continuation(id.clone(), window, cx));
                        }
                        recovery::RecoveryAction::Discard(item) => {
                            this.discard_draft(*item.clone(), view.downgrade(), cx)
                        }
                    },
                ));
                self.recovery = Some((handle, view));
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
    }
    fn open_ui_draft(
        &mut self,
        draft: surtitle_core::workspace::UiDraft,
        recover: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editors.read(cx).frozen() {
            return;
        }
        match draft.kind.as_str() {
            "settings" => self.navigate(Route::Settings, window, cx),
            "card" => {
                self.navigate(Route::Cards, window, cx);
                self.cards.update(cx, |cards, cx| {
                    cards.open(draft.entity_id.clone(), window, cx)
                });
            }
            "import" => {
                self.navigate(Route::Library, window, cx);
                self.library
                    .update(cx, |library, cx| library.open_import(cx));
            }
            _ => {
                self.navigate(Route::Activity, window, cx);
                self.ai
                    .update(cx, |ai, cx| ai.open_ui_draft(draft.clone(), window, cx));
            }
        }
        if recover && draft.kind == "draft_card" {
            self.ai.update(cx, |ai, cx| ai.recover_ui_draft(&draft, cx));
        } else if recover
            && let Some(key) = self.editors.read(cx).key_for(&draft.kind, &draft.entity_id)
        {
            self.editors
                .update(cx, |editors, cx| editors.recover(&key, cx));
        }
    }
    fn busy_operation_error(&self, cx: &gpui_kit::App) -> String {
        self.session
            .read(cx)
            .text(
                "別のデータ処理が実行中です",
                "Another data operation is still running",
            )
            .into()
    }
    fn discard_draft(
        &mut self,
        item: recovery::RecoveryItem,
        view: gpui_kit::WeakEntity<recovery::RecoveryView>,
        cx: &mut Context<Self>,
    ) {
        if self.transfer_pending || self.close_pending || self.editors.read(cx).frozen() {
            let error = self.busy_operation_error(cx);
            let _ = view.update(cx, |view, cx| view.finish(Err(error), cx));
            return;
        }
        let key = if let recovery::RecoveryItem::Ui(draft) = &item {
            self.editors.read(cx).key_for(&draft.kind, &draft.entity_id)
        } else {
            None
        };
        self.transfer_pending = true;
        let flush = self.flush_all(FlushPurpose::Export, cx);
        let backend = self.session.read(cx).backend.clone();
        let deleting = item.clone();
        let task = backend.host.runtime().clone().spawn(async move {
            flush.await?;
            recovery::discard(backend, deleting).await
        });
        cx.spawn(async move |this, cx| {
            let mut result = task.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if result.is_ok() {
                    result = match &item {
                        recovery::RecoveryItem::Ui(draft) => match draft.kind.as_str() {
                            "settings" | "card" | "draft_card" => {
                                key.as_ref().map_or(Ok(()), |key| {
                                    this.editors
                                        .update(cx, |editors, cx| editors.retire(key, cx))
                                })
                            }
                            "import" => this
                                .library
                                .update(cx, |library, cx| library.reload_after_discard(cx)),
                            "transcript_review" => {
                                this.ai.update(cx, |ai, cx| ai.retire_ui_draft(draft, cx))
                            }
                            _ => Ok(()),
                        },
                        recovery::RecoveryItem::Source(draft) => this
                            .sources
                            .update(cx, |sources, cx| sources.retire_draft(&draft.draft.id, cx)),
                        _ => Ok(()),
                    };
                }
                this.transfer_pending = false;
                this.resume(cx);
                this.session.update(cx, |session, cx| session.refresh(cx));
                cx.notify();
            });
            let _ = view.update(cx, |view, cx| view.finish(result, cx));
        })
        .detach();
    }
    fn perform_transfer(
        &mut self,
        request: transfer::Request,
        dialog: gpui_kit::WeakEntity<transfer::TransferDialog>,
        window: gpui_kit::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.transfer_pending || self.close_pending || self.editors.read(cx).frozen() {
            return Err(self.busy_operation_error(cx));
        }
        self.transfer_pending = true;
        let purpose = match &request {
            transfer::Request::Export { .. } => FlushPurpose::Export,
            transfer::Request::Restore { .. } => FlushPurpose::Restore,
        };
        let flush = self.flush_all(purpose, cx);
        let backend = self.session.read(cx).backend.clone();
        let task = backend.host.runtime().clone().spawn(async move {
            flush.await?;
            match request {
                transfer::Request::Export { format, media_id } => {
                    crate::commands::transfer::export_learning(&backend.state, format, media_id)
                        .await
                        .map(transfer::Outcome::Exported)
                }
                transfer::Request::Restore { token } => {
                    crate::commands::transfer::restore_learning(backend.host, &backend.state, token)
                        .await
                        .map(transfer::Outcome::Restored)
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let mut result = task.await.unwrap_or_else(|error| Err(error.to_string()));
            let followup = window
                .update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        if matches!(result, Ok(transfer::Outcome::Restored(_))) {
                            Some(this.reset_after_restore(window, cx))
                        } else {
                            None
                        }
                    })
                })
                .ok()
                .and_then(Result::ok)
                .flatten();
            if let Some(followup) = followup {
                let post = match followup {
                    Ok(future) => future.await,
                    Err(error) => Err(error),
                };
                if let Err(error) = post
                    && let Ok(transfer::Outcome::Restored(restored)) = &mut result
                {
                    restored.warnings.push(error);
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.transfer_pending = false;
                this.resume(cx);
                this.session.update(cx, |session, cx| session.refresh(cx));
                cx.notify();
            });
            let _ = dialog.update(cx, |dialog, cx| dialog.finish(result, cx));
        })
        .detach();
        Ok(())
    }
    fn prepare_candidate(&mut self, request: session::CandidateRequest, cx: &mut Context<Self>) {
        if self.transfer_pending || self.close_pending || self.editors.read(cx).frozen() {
            request.finish(Err(self.busy_operation_error(cx)));
            return;
        }
        let closed_error = self
            .session
            .read(cx)
            .text(
                "アプリケーションのウィンドウが閉じました",
                "The application window closed",
            )
            .to_owned();
        self.transfer_pending = true;
        let flush = self.flush_all(FlushPurpose::Export, cx);
        let backend = self.session.read(cx).backend.clone();
        let input = request.clone();
        let task = backend.host.runtime().spawn(async move {
            flush.await?;
            tokio::task::spawn_blocking(move || {
                crate::commands::editor_drafts::prepare_candidate_editor_draft(
                    &backend.state,
                    &input.candidate,
                    input.cues,
                    input.media_signature,
                )
            })
            .await
            .map_err(|error| error.to_string())?
        });
        cx.spawn(async move |this, cx| {
            let result = task.await.unwrap_or_else(|error| Err(error.to_string()));
            if this
                .update(cx, |this, cx| {
                    this.transfer_pending = false;
                    this.resume(cx);
                    request.finish(result);
                    cx.notify();
                })
                .is_err()
            {
                request.finish(Err(closed_error));
            }
        })
        .detach();
    }
    fn perform_media(
        &mut self,
        id: String,
        action: media::Action,
        view: gpui_kit::WeakEntity<media::MediaView>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.transfer_pending || self.close_pending || self.editors.read(cx).frozen() {
            return Err(self.busy_operation_error(cx));
        }
        self.transfer_pending = true;
        let flush = self.flush_all(FlushPurpose::Export, cx);
        let backend = self.session.read(cx).backend.clone();
        let media_id = id.clone();
        let applying = action.clone();
        let reload = action == media::Action::Relink
            && matches!(&self.route,Route::Study(current) if current==&id);
        let task = backend.host.runtime().clone().spawn(async move {
            flush.await?;
            media::execute(backend.clone(), media_id.clone(), applying).await?;
            if reload {
                crate::commands::playback::load_media(backend.host, &backend.state, media_id)
                    .await?;
            }
            Ok(())
        });
        cx.spawn(async move |this, cx| {
            let mut result = task.await.unwrap_or_else(|error| Err(error.to_string()));
            let _ = this.update(cx, |this, cx| {
                if result.is_ok() && action == media::Action::Remove {
                    result = this
                        .sources
                        .update(cx, |sources, cx| sources.retire_media(&id, cx));
                    if this.last_study_media.as_deref() == Some(id.as_str()) {
                        this.last_study_media = None;
                    }
                    if matches!(&this.route,Route::Study(current) if current==&id) {
                        this.study.take();
                        this.route = Route::Library;
                        let _ = this.session.read(cx).backend.state.hide_player_surface();
                    }
                }
                this.transfer_pending = false;
                this.resume(cx);
                this.session.update(cx, |session, cx| session.refresh(cx));
                cx.notify();
            });
            let _ = view.update(cx, |view, cx| view.finish(action, result, cx));
        })
        .detach();
        Ok(())
    }
    fn reset_after_restore(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<editors::FlushFuture, String> {
        self.editors
            .update(cx, |editors, cx| editors.invalidate_after_restore(cx))?;
        self.sources
            .update(cx, |sources, cx| sources.invalidate_after_restore(cx))?;
        self.ai
            .update(cx, |ai, cx| ai.invalidate_after_restore(cx))?;
        self.library
            .update(cx, |library, cx| library.invalidate_after_restore(cx))?;
        self.study.take();
        self.last_study_media = None;
        self.last_nav_index = 0;
        let _ = self.session.read(cx).backend.state.hide_player_surface();
        self.route = Route::Library;
        self.cards = cx.new(|cx| {
            cards::CardsView::new(
                self.session.clone(),
                self.editors.clone(),
                self.sources.clone(),
                false,
                window,
                cx,
            )
        });
        self.review = cx.new(|cx| {
            cards::CardsView::new(
                self.session.clone(),
                self.editors.clone(),
                self.sources.clone(),
                true,
                window,
                cx,
            )
        });
        self.session
            .update(cx, |session, cx| session.reset_after_restore(cx));
        Ok(self.library.update(cx, |library, cx| library.flush(cx)))
    }
}
impl Render for DesktopView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let route_index = match self.route {
            Route::Library => Some(0),
            Route::Cards => Some(1),
            Route::Review => Some(2),
            Route::Settings => Some(3),
            _ => None,
        };
        let viewport = window.viewport_size();
        let resized = self
            .motion_viewport
            .is_some_and(|previous| previous != viewport);
        self.motion_viewport = Some(viewport);
        let content = if let Some(index) = route_index {
            let view = match index {
                1 => self.cards.clone().into_any_element(),
                2 => self.review.clone().into_any_element(),
                3 => self.settings.clone().into_any_element(),
                _ => self.library.clone().into_any_element(),
            };
            div()
                .id(("main-page", index))
                .test_support()
                .flex_1()
                .size_full()
                .min_h(px(0.))
                .min_w(px(0.))
                .bg(cx.theme().background)
                .child(view)
                .into_any_element()
        } else {
            match &self.route {
                Route::Study(_) if self.study.is_some() => {
                    self.study.as_ref().unwrap().clone().into_any_element()
                }
                Route::Activity => self.ai.clone().into_any_element(),
                _ => self.library.clone().into_any_element(),
            }
        };
        let activity_reveal = motion::reveal(
            "activity-drawer-width",
            self.activity_open && !window.is_fullscreen(),
            if resized || window.is_fullscreen() {
                Duration::ZERO
            } else if self.activity_open {
                motion::ENTER
            } else {
                motion::EXIT
            },
            motion::resizing_easing(),
            window,
            cx,
        );
        let drawer_width = (f32::from(viewport.width) * 0.42).clamp(360., 520.);
        if let Some(index) = route_index {
            self.last_nav_index = index;
        }
        let selection = motion::spring_value(
            "main-selection",
            self.last_nav_index as f32,
            cx.theme().motion.spring_move,
            resized,
            window,
            cx,
        );
        let indicator_reveal = motion::reveal(
            "main-selection-reveal",
            route_index.is_some(),
            if resized {
                Duration::ZERO
            } else if route_index.is_some() {
                motion::ENTER
            } else {
                motion::EXIT
            },
            motion::resizing_easing(),
            window,
            cx,
        );
        let nav_text_colors = {
            let primary = cx.theme().primary;
            let muted = cx.theme().muted_foreground;
            let color_duration = if resized {
                Duration::ZERO
            } else {
                motion::COLOR
            };
            std::array::from_fn::<_, 4, _>(|index| {
                motion::color(
                    ("main-nav-text", index),
                    if route_index == Some(index) {
                        primary
                    } else {
                        muted
                    },
                    color_duration,
                    window,
                    cx,
                )
            })
        };
        let session = self.session.read(cx);
        let now = session.utc_now();
        let due = session.snapshot.as_ref().map_or(0, |snapshot| {
            snapshot
                .cards
                .iter()
                .filter(|card| {
                    !card.suspended
                        && !card.examples.is_empty()
                        && surtitle_core::datetime::parse_rfc3339(&card.due_at)
                            .is_ok_and(|time| time <= now)
                })
                .count()
        });
        let activity = activity_window::ActivityStatus::read(session);
        let activity_label = activity.label(session);
        let compact = window.viewport_size().width < px(1100.);
        let icon_navigation = window.viewport_size().width < px(850.);
        let back_to_study = if !matches!(self.route, Route::Study(_)) && !icon_navigation {
            self.last_study_media.as_ref().and_then(|id| {
                session
                    .snapshot
                    .as_ref()?
                    .media
                    .iter()
                    .find(|media| media.id == *id)
                    .map(|media| (id.clone(), media.title.clone()))
            })
        } else {
            None
        };
        let shell_error = self.error.clone().or(session.error.clone());
        let shell_error_dismiss = session.text("エラーを閉じる", "Dismiss error").to_owned();
        let back_to_study_reveal = motion::reveal(
            "back-to-study-reveal",
            back_to_study.is_some(),
            if resized {
                Duration::ZERO
            } else if back_to_study.is_some() {
                motion::ENTER
            } else {
                motion::EXIT
            },
            motion::resizing_easing(),
            window,
            cx,
        );
        let shell_error_content = shell_error.map(|error| {
            style::row()
                .justify_between()
                .items_center()
                .px_3()
                .py_2()
                .gap_2()
                .border_t_1()
                .border_color(cx.theme().danger)
                .bg(cx.theme().background)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .child(Alert::error("shell-error", error).banner().small()),
                )
                .child(
                    style::icon_button("dismiss-error", IconName::X, shell_error_dismiss)
                        .h(px(28.))
                        .w(px(28.))
                        .flex_shrink_0()
                        .accessibility_id("dismiss-error")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.error = None;
                            this.session.update(cx, |session, cx| {
                                session.error = None;
                                cx.notify();
                            });
                            cx.notify();
                        })),
                )
                .into_any_element()
        });
        let shell_error_banner = motion_controls::collapsible_reveal(
            "shell-error-banner",
            shell_error_content,
            resized,
            window,
            cx,
        );
        let session = self.session.read(cx);
        let theme = cx.theme();
        div()
            .track_focus(&self.page_focus)
            .size_full()
            .flex()
            .flex_col()
            .text_color(cx.theme().foreground)
            .bg(cx.theme().background)
            .on_key_down(
                cx.listener(|this, event: &gpui_kit::KeyDownEvent, window, cx| {
                    if !event.is_held
                        && event.keystroke.key == "escape"
                        && event.keystroke.modifiers == Default::default()
                        && !event.prefer_character_input
                        && gpui_kit::base::active_focus_trap(window, cx).is_none()
                        && window.focused_input(cx).is_none()
                    {
                        if this.activity_open && !window.is_fullscreen() {
                            let in_drawer =
                                this.activity_drawer.read(cx).contains_focused(window, cx);
                            if in_drawer || !matches!(this.route, Route::Study(_)) {
                                this.close_activity(true, window, cx);
                                cx.stop_propagation();
                                return;
                            }
                        }
                        if window.is_fullscreen() && !matches!(this.route, Route::Study(_)) {
                            this.exit_fullscreen(cx);
                            cx.stop_propagation();
                        }
                    }
                }),
            )
            .when(!window.is_fullscreen(), |root| {
                root.child(
                    style::row()
                        .h(px(56.))
                        .flex_shrink_0()
                        .w_full()
                        .px(px(if compact { 16. } else { 24. }))
                        .gap(px(if compact { 16. } else { 32. }))
                        .border_b_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .child(
                            Button::new("home-brand")
                                .ghost()
                                .h(px(40.))
                                .p_0()
                                .accessibility_label(
                                    session.text("Surtitle ホーム", "Surtitle home"),
                                )
                                .child(style::row().gap(px(8.)).child(style::brand()).when(
                                    !icon_navigation,
                                    |row| {
                                        row.child(
                                            div()
                                                .text_size(px(22.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child("surtitle"),
                                        )
                                    },
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.navigate(Route::Library, window, cx)
                                })),
                        )
                        .child(
                            style::row()
                                .relative()
                                .w(px(if icon_navigation {
                                    360.
                                } else if compact {
                                    448.
                                } else {
                                    544.
                                }))
                                .h_full()
                                .gap_0()
                                .children(
                                    [
                                        (
                                            "library",
                                            session.text("作品", "Library"),
                                            Route::Library,
                                            IconName::LibraryBig,
                                        ),
                                        (
                                            "cards",
                                            session.text("学習ノート", "Study notebook"),
                                            Route::Cards,
                                            IconName::Layers,
                                        ),
                                        (
                                            "review",
                                            session.text("復習", "Review"),
                                            Route::Review,
                                            IconName::BookOpen,
                                        ),
                                        (
                                            "settings",
                                            session.text("設定", "Settings"),
                                            Route::Settings,
                                            IconName::Settings2,
                                        ),
                                    ]
                                    .into_iter()
                                    .map(
                                        |(id, label, route, icon)| {
                                            let selected = self.route == route;
                                            let focus_index = match route {
                                                Route::Library => 0,
                                                Route::Cards => 1,
                                                Route::Review => 2,
                                                Route::Settings => 3,
                                                _ => unreachable!(),
                                            };
                                            let text = nav_text_colors[focus_index];
                                            let nav_icon = if id == "review" && due > 0 {
                                                Badge::new()
                                                    .count(due)
                                                    .max(99)
                                                    .color(theme.primary)
                                                    .child(Icon::new(icon).size(px(18.)))
                                                    .into_any_element()
                                            } else {
                                                Icon::new(icon).size(px(18.)).into_any_element()
                                            };
                                            Button::new(id)
                                                .track_focus(&self.navigation_focus[focus_index])
                                                .custom(
                                                    ButtonCustomVariant::new(cx)
                                                        .color(theme.transparent)
                                                        .foreground(text)
                                                        .hover(theme.background)
                                                        .active(theme.accent),
                                                )
                                                .surface_colors(
                                                    theme.transparent,
                                                    theme.background,
                                                    theme.accent,
                                                )
                                                .text_color(text)
                                                .flex_1()
                                                .h_full()
                                                .rounded(px(0.))
                                                .px(px(if icon_navigation { 3. } else { 12. }))
                                                .border_b(px(3.))
                                                .border_color(theme.transparent)
                                                .toggled(selected)
                                                .accessibility_label(if selected {
                                                    format!(
                                                        "{label} ({})",
                                                        session
                                                            .text("現在のページ", "Current page")
                                                    )
                                                } else {
                                                    label.to_owned()
                                                })
                                                .child(
                                                    style::row()
                                                        .gap(px(if icon_navigation {
                                                            2.
                                                        } else {
                                                            8.
                                                        }))
                                                        .text_size(px(style::TEXT_LABEL))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .child(nav_icon)
                                                        .when(
                                                            !icon_navigation || id != "settings",
                                                            |row| row.child(label),
                                                        ),
                                                )
                                                .accessibility_id(format!("nav-{id}"))
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        if route == Route::Review {
                                                            this.session.update(
                                                                cx,
                                                                |session, cx| {
                                                                    session.clear_review_scope(cx);
                                                                },
                                                            );
                                                        }
                                                        this.navigate(route.clone(), window, cx)
                                                    },
                                                ))
                                        },
                                    ),
                                )
                                .when(indicator_reveal > 0., |navigation| {
                                    navigation.child(
                                        div()
                                            .id("main-selection-indicator")
                                            .test_support()
                                            .absolute()
                                            .bottom_0()
                                            .h(px(3.))
                                            .left(gpui_kit::relative(
                                                (selection + 0.5 * (1. - indicator_reveal)) / 4.,
                                            ))
                                            .w(gpui_kit::relative(0.25 * indicator_reveal))
                                            .opacity(indicator_reveal)
                                            .bg(theme.primary),
                                    )
                                }),
                        )
                        .child(
                            style::row()
                                .flex_1()
                                .justify_end()
                                .gap(px(8.))
                                .when_some(back_to_study, |row, (media_id, media_title)| {
                                    row.child(motion_controls::entrance_lift(
                                        style::compact_button("back-to-study")
                                            .ghost()
                                            .px(px(8.))
                                            .label(session.text("学習に戻る", "Back to Study"))
                                            .tooltip(media_title)
                                            .accessibility_id("back-to-study")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.navigate(
                                                    Route::Study(media_id.clone()),
                                                    window,
                                                    cx,
                                                )
                                            })),
                                        back_to_study_reveal,
                                        4.,
                                    ))
                                })
                                .child(
                                    style::button("activity")
                                        .ghost()
                                        .toggled(self.activity_open)
                                        .when(self.activity_open, |button| {
                                            button.text_color(theme.primary)
                                        })
                                        .track_focus(&self.activity_focus)
                                        .accessibility_label(activity_label.clone())
                                        .tooltip(activity_label)
                                        .child(
                                            style::row()
                                                .gap(px(8.))
                                                .child({
                                                    let glyph = if activity.running > 0
                                                        && activity.problem.is_none()
                                                    {
                                                        Spinner::new()
                                                            .icon(Icon::new(IconName::RefreshCw))
                                                            .with_size(px(17.))
                                                            .into_any_element()
                                                    } else {
                                                        Icon::new(IconName::Activity)
                                                            .size(px(17.))
                                                            .when(
                                                                activity.problem.is_some(),
                                                                |icon| {
                                                                    icon.text_color(theme.danger)
                                                                },
                                                            )
                                                            .when(
                                                                activity.problem.is_none()
                                                                    && activity.attention > 0,
                                                                |icon| {
                                                                    icon.text_color(theme.warning)
                                                                },
                                                            )
                                                            .into_any_element()
                                                    };
                                                    let indicator_color =
                                                        if activity.problem.is_some() {
                                                            theme.danger
                                                        } else if activity.attention > 0 {
                                                            theme.warning
                                                        } else {
                                                            theme.primary
                                                        };
                                                    if activity.running > 0 {
                                                        Badge::new()
                                                            .count(activity.running)
                                                            .max(99)
                                                            .color(indicator_color)
                                                            .child(glyph)
                                                            .into_any_element()
                                                    } else if activity.problem.is_some()
                                                        || activity.attention > 0
                                                    {
                                                        Badge::new()
                                                            .dot()
                                                            .color(indicator_color)
                                                            .child(glyph)
                                                            .into_any_element()
                                                    } else {
                                                        glyph
                                                    }
                                                })
                                                .when(!compact, |row| {
                                                    row.child(session.text("処理状況", "Activity"))
                                                }),
                                        )
                                        .accessibility_id("nav-activity")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_activity(window, cx)
                                        })),
                                )
                                .child(
                                    style::icon_button(
                                        "theme-toggle",
                                        if theme.mode.is_dark() {
                                            IconName::Sun
                                        } else {
                                            IconName::Moon
                                        },
                                        session.text("テーマを切り替える", "Toggle theme"),
                                    )
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.settings.update(cx, |settings, cx| {
                                                settings.toggle_theme(window, cx)
                                            });
                                        },
                                    )),
                                ),
                        ),
                )
            })
            .child(
                style::column()
                    .flex_1()
                    .min_h(px(0.))
                    .min_w(px(0.))
                    .gap_0()
                    .child(
                        style::row()
                            .flex_1()
                            .min_h(px(0.))
                            .min_w(px(0.))
                            .items_stretch()
                            .gap_0()
                            .child(div().flex_1().min_w(px(0.)).min_h(px(0.)).child(content))
                            .when(
                                activity_reveal > 0.
                                    && !self
                                        .study
                                        .as_ref()
                                        .is_some_and(|s| s.read(cx).ai_visible()),
                                |shell| {
                                    shell.child(
                                        div()
                                            .id("activity-drawer-reveal")
                                            .w(px(drawer_width * activity_reveal))
                                            .h_full()
                                            .flex_shrink_0()
                                            .min_h(px(0.))
                                            .overflow_hidden()
                                            .border_l_1()
                                            .border_color(cx.theme().border)
                                            .child(
                                                div()
                                                    .w(px(drawer_width))
                                                    .h_full()
                                                    .min_h(px(0.))
                                                    .when(
                                                        self.activity_open
                                                            && !window.is_fullscreen(),
                                                        |drawer| {
                                                            drawer
                                                                .child(self.activity_drawer.clone())
                                                        },
                                                    ),
                                            ),
                                    )
                                },
                            ),
                    )
                    .when_some(shell_error_banner, |body, banner| body.child(banner)),
            )
    }
}
