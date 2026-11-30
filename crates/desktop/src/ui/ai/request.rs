use super::{locale_format, localized};
use crate::ui::style::{
    Button, SegmentedControl, SegmentedOption, StatusTone, status_tag, tabular_numbers,
};
use gpui_kit::base::{Disableable, TestSupportExt};
// SPDX-License-Identifier: GPL-3.0-or-later
use super::{
    model_form::{ModelForm, ModelValues},
    persistence::Persistence,
    policy, quote_content,
};
use crate::{
    application::{
        ai::{AiQuote, QuoteRequest},
        continuations::AiContinuation,
        transcript::TranscriptionPreparation,
    },
    commands,
    ui::{
        session::{Route, Session, UiEvent, run},
        style::{column, row},
    },
};
use gpui_kit::component::{
    ActiveTheme, Sizable,
    alert::Alert,
    button::ButtonVariants,
    input::{Input, InputEvent, InputState},
    progress::Progress,
};
use gpui_kit::{AppContext, Context, Entity, Subscription, Window, div, prelude::*, px};
use std::{future::Future, sync::Arc, time::Duration};
use surtitle_core::AiModelPreference;

pub(super) struct RequestDialog {
    session: Entity<Session>,
    store: Persistence,
    generation: u64,
    lease: u64,
    value: AiContinuation,
    start: Entity<InputState>,
    end: Entity<InputState>,
    focus: Entity<InputState>,
    model_form: Entity<ModelForm>,
    quote: Option<Arc<AiQuote>>,
    preparations: Vec<TranscriptionPreparation>,
    revision: u64,
    busy: bool,
    preparing: bool,
    waiting_for_duration: bool,
    options_open: bool,
    operation_id: Option<String>,
    started: bool,
    error: Option<String>,
    source_invalid: bool,
    delete_prep_confirmation: Option<String>,
    discard_quote_confirmation: Option<String>,
    _subscriptions: Vec<Subscription>,
}
impl RequestDialog {
    pub(super) fn media_id(&self) -> &str {
        &self.value.media_id
    }
    pub fn quote_id(&self) -> Option<&str> {
        self.value.quote_id.as_deref()
    }
    pub fn notify_forms(&self, cx: &mut Context<Self>) {
        self.model_form.update(cx, |_, cx| cx.notify());
        cx.notify();
    }
    fn retired(&self) -> bool {
        self.store.retired(self.generation)
            || self.store.continuation_retired(&self.value.id, self.lease)
    }
    pub fn rebind(
        &mut self,
        cues: Vec<surtitle_core::SubtitleSegment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.started || self.busy || self.store.frozen() || self.retired() {
            return;
        }
        let Some(media) = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|snapshot| {
                snapshot
                    .media
                    .iter()
                    .find(|media| media.id == self.value.media_id)
            })
            .cloned()
        else {
            return;
        };
        let (start, end) = match policy::rebind_request_source(&mut self.value, &media, &cues) {
            Ok(bounds) => bounds,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        self.source_invalid = false;
        self.start.update(cx, |input, cx| {
            input.set_value(policy::timestamp(start), window, cx)
        });
        self.end.update(cx, |input, cx| {
            input.set_value(policy::timestamp(end), window, cx)
        });
        self.changed(cx);
    }
    pub fn new(
        session: Entity<Session>,
        store: Persistence,
        mut value: AiContinuation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let generation = store.generation();
        let lease = store.continuation_epoch(&value.id);
        if let Some(snapshot) = &session.read(cx).snapshot
            && (value.provider, value.ai_configuration_generation)
                != (
                    snapshot.settings.active_provider,
                    snapshot.settings.ai_configuration_generation,
                )
        {
            value.models.clear();
            for raw in value.model_inputs.values_mut() {
                raw.insert("enabled".into(), "false".into());
            }
            value.quote_id = None;
            value.preparation_id = None;
        }
        let start = cx.new(|cx| InputState::new(window, cx).default_value(value.start.clone()));
        let end = cx.new(|cx| InputState::new(window, cx).default_value(value.end.clone()));
        let focus =
            cx.new(|cx| InputState::new(window, cx).default_value(value.focus_term.clone()));
        let mut subscriptions = vec![];
        let purpose = match value.kind.as_str() {
            "transcribe" => "transcription",
            "translate" => "translation",
            _ if !value.focus_term.trim().is_empty() => "explanation",
            _ => "vocabulary",
        };
        let model_form = cx.new(|cx| {
            ModelForm::new(
                session.clone(),
                store.clone(),
                purpose.into(),
                value.models.clone(),
                value.model_inputs.clone(),
                window,
                cx,
            )
        });
        subscriptions.push(
            cx.subscribe(&model_form, |this, _, event: &ModelValues, cx| {
                this.value.models = event.models.clone();
                this.value.model_inputs = event.raw.clone();
                this.changed(cx);
            }),
        );
        for input in [&start, &end, &focus] {
            subscriptions.push(cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.changed(cx);
                }
            }));
        }
        subscriptions.push(cx.subscribe(&session, |this, _, event: &UiEvent, cx| {
            if matches!(event, UiEvent::Changed(change) if matches!(change.domain, crate::application::changes::ChangeDomain::Subtitles | crate::application::changes::ChangeDomain::Restore) && change.entity_id.as_ref().is_none_or(|id| id == &this.value.media_id)) {
                this.quote = None;
                this.source_invalid = this.value.kind != "transcribe";
                this.revision += 1;
            }
            if matches!(event, UiEvent::Snapshot) {
                let current = this.configuration(cx);
                if current != (this.value.provider, this.value.ai_configuration_generation) {
                    this.quote = None;
                    this.value.models.clear();
                    this.value.preparation_id = None;
                    this.revision += 1;
                    this.persist(cx);
                    this.schedule_preparation(cx);
                } else if this.waiting_for_duration && !this.duration_pending(cx) {
                    this.waiting_for_duration = false;
                    this.schedule_preparation(cx);
                }
                cx.notify();
            }
        }));
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if view.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            session,
            store,
            generation,
            lease,
            value,
            start,
            end,
            focus,
            model_form,
            quote: None,
            preparations: vec![],
            revision: 0,
            busy: false,
            preparing: false,
            waiting_for_duration: false,
            options_open: false,
            operation_id: None,
            started: false,
            error: None,
            source_invalid: false,
            delete_prep_confirmation: None,
            discard_quote_confirmation: None,
            _subscriptions: subscriptions,
        };
        this.persist(cx);
        let has_request = this.value.quote_id.is_some();
        this.load_preparations(!has_request, cx);
        if has_request {
            this.refresh_current_quote(cx);
        } else if this.value.kind != "transcribe" {
            this.schedule_preparation(cx);
        }
        this
    }
    fn configuration(&self, cx: &gpui_kit::App) -> (surtitle_core::AiProvider, u64) {
        self.session
            .read(cx)
            .snapshot
            .as_ref()
            .map(|s| {
                (
                    s.settings.active_provider,
                    s.settings.ai_configuration_generation,
                )
            })
            .unwrap_or_default()
    }
    fn purpose(&self) -> &'static str {
        match self.value.kind.as_str() {
            "transcribe" => "transcription",
            "translate" => "translation",
            _ if !self.value.focus_term.trim().is_empty() => "explanation",
            _ => "vocabulary",
        }
    }
    fn model(&self, cx: &gpui_kit::App) -> Option<AiModelPreference> {
        self.model_form.read(cx).selected(cx).ok()
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        if self.store.frozen() || self.retired() {
            return;
        }
        self.revision += 1;
        self.error = None;
        self.quote = None;
        self.value.quote_id = None;
        self.value.preparation_id = None;
        self.persist(cx);
        self.schedule_preparation(cx);
        cx.notify();
    }
    fn schedule_preparation(&mut self, cx: &mut Context<Self>) {
        if self.started {
            return;
        }
        let revision = self.revision;
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.revision == revision && this.error.is_none() {
                    this.prepare_if_ready(cx);
                }
            });
        })
        .detach();
    }
    fn duration_pending(&self, cx: &gpui_kit::App) -> bool {
        self.value.kind == "transcribe"
            && !self.session.read(cx).snapshot.as_ref().is_some_and(|s| {
                s.media
                    .iter()
                    .any(|m| m.id == self.value.media_id && m.duration_ms > 0)
            })
    }
    fn prepare_if_ready(&mut self, cx: &mut Context<Self>) {
        if self.busy
            || self.started
            || self.quote.is_some()
            || self.store.frozen()
            || self.retired()
        {
            return;
        }
        self.waiting_for_duration = self.duration_pending(cx);
        if self.waiting_for_duration
            || !self.credential_configured(cx)
            || self.range(cx).is_err()
            || !self
                .model(cx)
                .is_some_and(|m| !m.model_id.trim().is_empty() && m.max_output_tokens > 0)
        {
            return;
        }
        let preparation = self
            .preparations
            .iter()
            .find(|p| self.preparation_matches(p, cx))
            .map(|p| p.id.clone());
        self.estimate(preparation, cx);
    }
    fn refresh_current_quote(&mut self, cx: &mut Context<Self>) {
        let Some(quote_id) = self.value.quote_id.clone() else {
            return;
        };
        let revision = self.revision;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.perform(
            cx,
            async move { commands::ai::review_ai_job(&state, quote_id) },
            move |this, quote, _| {
                if this.revision == revision {
                    this.quote = Some(Arc::new(quote));
                }
            },
        );
    }
    fn resolve_unknown(&mut self, attempt_id: String, cx: &mut Context<Self>) {
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.perform(
            cx,
            async move { commands::ai::resolve_unknown_attempt(&state, attempt_id) },
            |this, _, cx| {
                this.session.update(cx, |session, cx| session.refresh(cx));
                if this.quote.is_some() {
                    this.refresh_current_quote(cx);
                }
            },
        );
    }
    fn resolve_all_unknown(&mut self, provider: surtitle_core::AiProvider, cx: &mut Context<Self>) {
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.perform(
            cx,
            async move { commands::ai::resolve_all_unknown_attempts(&state, provider).map(|_| ()) },
            |this, _, cx| {
                this.session.update(cx, |session, cx| session.refresh(cx));
                if this.quote.is_some() {
                    this.refresh_current_quote(cx);
                }
            },
        );
    }
    fn persist(&mut self, cx: &mut Context<Self>) {
        if self.started || self.retired() {
            return;
        }
        self.value.start = self.start.read(cx).value().to_string();
        self.value.end = self.end.read(cx).value().to_string();
        self.value.focus_term = self.focus.read(cx).value().to_string();
        let (provider, generation) = self.configuration(cx);
        self.value.provider = provider;
        self.value.ai_configuration_generation = generation;
        if let Err(error) = self.store.continuation(self.value.clone(), self.lease) {
            self.error = Some(error);
        }
    }
    fn perform<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        future: impl Future<Output = Result<T, String>> + Send + 'static,
        apply: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if self.busy || (self.store.frozen() || self.retired()) {
            return;
        }
        let guard = match self.store.operation() {
            Ok(guard) => guard,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let drain = self.store.drain_inputs();
        self.busy = true;
        self.error = None;
        let backend = self.session.read(cx).backend.clone();
        run(
            &backend,
            cx,
            async move {
                let _guard = guard;
                drain.await?;
                future.await
            },
            move |this, result, cx| {
                this.busy = false;
                this.preparing = false;
                this.operation_id = None;
                match result {
                    Ok(value) => apply(this, value, cx),
                    Err(error) => this.error = Some(error),
                }
            },
        );
    }
    fn preparation_matches(
        &self,
        preparation: &TranscriptionPreparation,
        cx: &gpui_kit::App,
    ) -> bool {
        let (provider, _) = self.configuration(cx);
        let selected_track = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|s| s.media.iter().find(|m| m.id == self.value.media_id))
            .and_then(|m| m.audio_stream_index);
        preparation.compatible
            && preparation.provider == provider
            && preparation.media_id == self.value.media_id
            && preparation.repair_parent_job_id.is_none()
            && preparation.audio_stream_index == selected_track
            && self.range(cx).ok() == Some((preparation.start_ms, preparation.end_ms))
            && self.value.whole_media == preparation.whole_media
            && self.model(cx).is_some_and(|model| {
                let profile = crate::application::transcript::policy::profile(
                    provider,
                    false,
                    &model.transcription_mode,
                );
                preparation.chunk_profile == Some(profile)
            })
    }
    fn load_preparations(&mut self, offer_quote: bool, cx: &mut Context<Self>) {
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let media = self.value.media_id.clone();
        run(
            &backend,
            cx,
            async move { commands::transcript::list_transcription_preparations(&state, media) },
            move |this, result, cx| match result {
                Ok(values) => {
                    this.preparations = values;
                    if offer_quote && this.value.kind == "transcribe" && this.quote.is_none() {
                        this.schedule_preparation(cx);
                    }
                }
                Err(error) => this.error = Some(error),
            },
        );
    }
    fn range(&self, cx: &gpui_kit::App) -> Result<(u64, u64), String> {
        let media = self
            .session
            .read(cx)
            .snapshot
            .as_ref()
            .and_then(|s| s.media.iter().find(|m| m.id == self.value.media_id))
            .ok_or_else(|| {
                localized(
                    cx,
                    "元の教材が見つかりません。 / Source media is unavailable.",
                )
            })?;
        if self.value.kind != "transcribe"
            && (self.source_invalid
                || self.value.source_media_signature.as_ref()
                    != Some(
                        &serde_json::to_string(&(
                            &media.path,
                            media.audio_stream_index,
                            &media.learning_language,
                            &media.explanation_language,
                        ))
                        .unwrap(),
                    ))
        {
            return Err(localized(
                cx,
                "元の教材または字幕が変更されました。入力を残して学習画面から字幕を選び直してください。 / The source changed. Keep this input and select the subtitles again from Study.",
            ));
        }
        let (start, end) = if self.value.kind == "transcribe" && self.value.whole_media {
            (0, media.duration_ms)
        } else {
            (
                policy::parse_time(self.start.read(cx).value().as_ref()).ok_or_else(|| {
                    localized(
                        cx,
                        "開始時刻を正しく入力してください。 / Enter a complete start time.",
                    )
                })?,
                policy::parse_time(self.end.read(cx).value().as_ref()).ok_or_else(|| {
                    localized(
                        cx,
                        "終了時刻を正しく入力してください。 / Enter a complete end time.",
                    )
                })?,
            )
        };
        if end <= start || media.duration_ms > 0 && end > media.duration_ms {
            return Err(localized(
                cx,
                "教材の範囲内で空でない区間を指定してください。 / Select a nonempty range inside the source media.",
            ));
        }
        Ok((start, end))
    }
    fn credential_configured(&self, cx: &gpui_kit::App) -> bool {
        self.session
            .read(cx)
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| match snapshot.settings.active_provider {
                surtitle_core::AiProvider::Vertex => snapshot.settings.credential_configured,
                surtitle_core::AiProvider::Openai => snapshot.settings.openai.credential_configured,
            })
    }
    fn estimate(&mut self, preparation: Option<String>, cx: &mut Context<Self>) {
        if !self.credential_configured(cx) {
            self.error = Some(localized(
                cx,
                "先にAI設定で認証情報を設定してください。入力は保存されています。 / Configure AI credentials in Settings before preparing the request. Your input is saved.",
            ));
            cx.notify();
            return;
        }
        let (start, end) = match self.range(cx) {
            Ok(range) => range,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let selected = match self.model_form.read(cx).selected(cx) {
            Ok(model) => model,
            Err(error) => {
                self.error = Some(localized(cx, error));
                cx.notify();
                return;
            }
        };
        if selected.model_id.trim().is_empty() || selected.max_output_tokens == 0 {
            self.error = Some(localized(
                cx,
                "送信準備の前にAI設定でモデルを選択してください。 / Select a model in Settings before preparing the request.",
            ));
            cx.notify();
            return;
        }
        self.value
            .models
            .insert(self.purpose().into(), selected.clone());
        self.persist(cx);
        let revision = self.revision;
        let value = self.value.clone();
        let model = Some(selected);
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let host = backend.host.clone();
        let operation = uuid::Uuid::new_v4().to_string();
        let is_transcript = value.kind == "transcribe";
        let changed_msg = localized(
            cx,
            "選択した字幕が変更されました。送信準備の前に字幕を選び直してください。 / The selected subtitles changed. Select the source again before preparing the request.",
        );
        self.preparing = is_transcript && preparation.is_none();
        self.operation_id = self.preparing.then_some(operation.clone());
        self.perform(
            cx,
            async move {
                if is_transcript {
                    let preparation = match preparation {
                        Some(id) => id,
                        None => {
                            commands::ai::prepare_transcription(
                                host,
                                &state,
                                value.media_id.clone(),
                                start,
                                end,
                                Some(value.whole_media),
                                Some(operation),
                                model.clone(),
                            )
                            .await?
                            .id
                        }
                    };
                    let quote = commands::transcript::create_transcription_quote(
                        &state,
                        preparation.clone(),
                        model,
                        Some(value.provider),
                        Some(value.ai_configuration_generation),
                    )
                    .await?;
                    Ok((quote, Some(preparation)))
                } else {
                    let current =
                        commands::subtitles::list_segments(&state, value.media_id.clone())?;
                    if !policy::source_matches(
                        value.source_revision.as_deref(),
                        &value.source_cue_ids,
                        &current,
                    ) {
                        return Err(changed_msg);
                    }
                    let focus_term = (value.kind == "vocabulary"
                        && !value.focus_term.trim().is_empty())
                    .then(|| value.focus_term.trim().into());
                    let quote = commands::ai::create_quote(
                        &state,
                        QuoteRequest {
                            source_cue_ids: value.source_cue_ids,
                            provider: Some(value.provider),
                            ai_configuration_generation: Some(value.ai_configuration_generation),
                            media_id: value.media_id,
                            kind: value.kind,
                            start_ms: start,
                            end_ms: end,
                            focus_term,
                            model,
                        },
                    )
                    .await?;
                    Ok((quote, None))
                }
            },
            move |this, (quote, preparation), cx| {
                if this.revision != revision {
                    this.schedule_preparation(cx);
                    return;
                }
                this.value.preparation_id = preparation;
                this.value.quote_id = Some(quote.id.clone());
                this.quote = Some(Arc::new(quote));
                if !this.store.frozen() {
                    this.persist(cx);
                }
                this.load_preparations(true, cx);
            },
        );
    }
    fn approve(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.range(cx) {
            self.error = Some(error);
            return;
        }
        let Some(quote) = self.quote.clone() else {
            return;
        };
        let (provider, generation) = self.configuration(cx);
        if let Some(error) = policy::approval_error(
            &quote,
            provider,
            generation,
            chrono::Utc::now().timestamp_millis(),
        ) {
            self.error = Some(localized(cx, error));
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let id = self.value.id.clone();
        let source = self.value.clone();

        let changed_msg = localized(
            cx,
            "選択した字幕が変更されました。元の字幕から送信内容を確認してください。 / The selected subtitles changed. Review the updated source.",
        );
        self.perform(
            cx,
            async move {
                if source.kind != "transcribe" {
                    let current = commands::subtitles::list_segments(&state, source.media_id)?;
                    if !policy::source_matches(
                        source.source_revision.as_deref(),
                        &source.source_cue_ids,
                        &current,
                    ) {
                        return Err(changed_msg);
                    }
                }
                if quote.is_retry {
                    commands::ai::reapprove_quote(
                        &state,
                        quote.id.clone(),
                        quote.digest.clone(),
                        true,
                        quote.retry_policy.as_ref().map(|p| p.version),
                        Some(quote.ai_configuration_generation),
                    )
                    .await?;
                } else {
                    commands::ai::approve_quote(
                        &state,
                        quote.id.clone(),
                        quote.digest.clone(),
                        true,
                        quote.retry_policy.as_ref().map(|p| p.version),
                        Some(quote.ai_configuration_generation),
                    )
                    .await?;
                }
                let cleanup = commands::continuations::discard_ai_continuation(&state, id);
                Ok((quote.id.clone(), cleanup.err()))
            },
            |this, (job_id, cleanup_error), cx| {
                this.error = cleanup_error;
                this.started = true;
                this.quote = None;
                this.session.update(cx, |session, cx| {
                    session.refresh(cx);
                    cx.emit(UiEvent::AiApproved {
                        source: super::AiPanel::Request(this.value.id.clone()),
                        job_id,
                    });
                });
            },
        );
    }
    fn cancel_preparation(&mut self, cx: &mut Context<Self>) {
        if self.retired() {
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let id = self.operation_id.clone();
        run(
            &backend,
            cx,
            async move { commands::ai::cancel_preparation(&state, id) },
            |this, result, _| this.error = result.err(),
        );
    }
    fn discard_quote(&mut self, cx: &mut Context<Self>) {
        let Some(quote) = &self.quote else { return };
        let id = quote.id.clone();
        if self.discard_quote_confirmation.as_ref() != Some(&id) {
            self.discard_quote_confirmation = Some(id);
            cx.notify();
            return;
        }
        self.discard_quote_confirmation = None;
        let state = self.session.read(cx).backend.state.clone();
        let removed = id.clone();
        self.perform(
            cx,
            async move { commands::ai::discard_ai_quote(&state, id) },
            move |this, _, cx| {
                this.quote = None;
                this.started = true;
                this.revision += 1;
                this.session.update(cx, |session, cx| {
                    session.refresh(cx);
                    cx.emit(UiEvent::AiEstimateDiscarded(removed));
                });
            },
        );
    }
    fn clear_estimate(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        self.quote = None;
        self.value.quote_id = None;
        self.value.preparation_id = None;
        self.persist(cx);
        self.session.update(cx, |session, cx| session.refresh(cx));
    }
    fn delete_preparation(&mut self, id: String, cx: &mut Context<Self>) {
        if self.busy || self.store.frozen() || self.retired() {
            return;
        }
        if self.delete_prep_confirmation.as_deref() != Some(id.as_str()) {
            self.delete_prep_confirmation = Some(id);
            cx.notify();
            return;
        }
        self.delete_prep_confirmation = None;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let removed = id.clone();
        self.perform(
            cx,
            async move { commands::transcript::delete_transcription_preparation(&state, id) },
            move |this, _, cx| {
                this.preparations.retain(|prep| prep.id != removed);
                if this.value.preparation_id.as_deref() == Some(removed.as_str()) {
                    this.clear_estimate(cx);
                }
                this.load_preparations(false, cx);
            },
        );
    }
}
pub(in crate::ui) fn preparation_metrics(
    progress: &surtitle_ai::PreparationProgress,
    measured: bool,
    cx: &gpui_kit::App,
) -> Option<String> {
    let time_text = if measured && progress.total_ms > 0 {
        format!(
            "{} / {}",
            policy::progress_time(progress.processed_ms),
            policy::progress_time(progress.total_ms)
        )
    } else {
        String::new()
    };
    let block_text = if progress.total_chunks > 0 {
        locale_format!(
            cx,
            "{} / {} ブロック",
            "{} / {} blocks",
            progress.completed_chunks,
            progress.total_chunks
        )
    } else if progress.completed_chunks > 0 {
        locale_format!(
            cx,
            "{} ブロック抽出済み",
            "{} blocks extracted",
            progress.completed_chunks
        )
    } else {
        String::new()
    };
    match (time_text.is_empty(), block_text.is_empty()) {
        (false, false) => Some(format!("{time_text} · {block_text}")),
        (false, true) => Some(time_text),
        (true, false) => Some(block_text),
        (true, true) => None,
    }
}
impl Render for RequestDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let frozen = self.started || self.busy || self.store.frozen() || self.retired();
        let purpose = self.purpose();
        self.model_form.update(cx, |form, cx| {
            form.set_purpose(purpose, cx);
            form.set_disabled(frozen, cx);
        });
        let model = self.session.read(cx);
        let (provider, generation) = self.configuration(cx);
        let credential_configured = self.credential_configured(cx);
        let chosen = self.model(cx);
        let model_configured = chosen
            .as_ref()
            .is_some_and(|m| !m.model_id.trim().is_empty() && m.max_output_tokens > 0);
        let media = model
            .snapshot
            .as_ref()
            .and_then(|s| s.media.iter().find(|m| m.id == self.value.media_id));
        let name = media.map(|m| m.title.clone()).unwrap_or_else(|| {
            localized(cx, "元の教材が見つかりません / Source media is unavailable")
        });
        let next_step = if !credential_configured || !model_configured {
            localized(
                cx,
                "送信に必要な設定を確認してください。 / Check the settings needed to send this request.",
            )
        } else if self.preparing {
            localized(
                cx,
                "この端末で音声を準備しています。 / Preparing audio on this device.",
            )
        } else if self.duration_pending(cx) {
            localized(
                cx,
                "音声の長さを確認しています。再生を始める必要はありません。 / Checking the duration. You can leave playback paused.",
            )
        } else if self.range(cx).is_err() {
            localized(
                cx,
                "対象の字幕または時間範囲を選んでください。 / Choose the subtitles or time range for this request.",
            )
        } else {
            localized(
                cx,
                "内容を準備しています。送信には確認が必要です。 / Preparing the request. You choose when to send it.",
            )
        };
        let nav = super::WorkStage::Send.navigation(
            |stage| stage == super::WorkStage::Send,
            |_| false,
            |_, _| {},
        );
        let header = column()
            .flex_shrink_0()
            .px_4()
            .py_2()
            .gap_1()
            .child(
                super::heading(
                    "ai-request-heading",
                    super::job_kind_label(&self.value.kind, cx),
                )
                .text_size(px(crate::ui::style::TEXT_HEADING))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD),
            )
            .when(self.quote.is_none(), |header| {
                header
                    .child(super::readable_text("ai-request-source-title", name))
                    .child(
                        super::readable_text("ai-request-steps", next_step)
                            .text_color(theme.muted_foreground),
                    )
            });
        let mut content = column().p_6().gap_4();
        if self.retired() {
            content = content.child(
                Alert::error(
                    "request-retired",
                    localized(
                        cx,
                        "データが復元されました。この入力は保持されています。画面を閉じ、現在の教材から開き直してください。 / Data was restored. Close this retired window and reopen the current source.",
                    ),
                )
                .small(),
            );
        }
        if self.value.kind != "transcribe" && self.source_invalid {
            content = content.child(
                Button::new("reselect-ai-source")
                    .self_start()
                    .label(localized(
                        cx,
                        "入力を残して字幕を選び直す / Keep input and select source subtitles again",
                    ))
                    .disabled(frozen)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.persist(cx);
                        let media = this.value.media_id.clone();
                        let id = this.value.id.clone();
                        this.session
                            .update(cx, |session, cx| session.request_rebind_ai(id, media, cx));
                    })),
            );
        }
        if self.started {
            content = content.child(Alert::success(
                "request-started",
                localized(
                    cx,
                    "承認した処理を開始しました。進行状況は「処理状況」で確認できます。 / The approved job has started. Follow its progress in Activity.",
                ),
            ));
        } else {
            let mut options = column().gap_3();
            let kinds = [
                ("transcribe", localized(cx, "文字起こし / Transcribe")),
                ("translate", localized(cx, "翻訳 / Translate")),
                (
                    "vocabulary",
                    localized(cx, "語彙・解説 / Vocabulary and explanation"),
                ),
            ];
            let selected_kind = kinds.iter().position(|(kind, _)| *kind == self.value.kind);
            let owner = cx.entity().downgrade();
            let kind_ids = ["transcribe", "translate", "vocabulary"];
            options = options.child(
                SegmentedControl::new("ai-request-kind")
                    .self_start()
                    .options(
                        kinds
                            .into_iter()
                            .map(|(kind, label)| SegmentedOption::new(kind, label)),
                    )
                    .selected_index(selected_kind)
                    .disabled(frozen)
                    .accessibility_label(localized(cx, "AIの依頼種別 / AI request kind"))
                    .on_select(move |ix, _, cx| {
                        if let Some(kind) = kind_ids.get(ix) {
                            let _ = owner.update(cx, |this, cx| {
                                this.value.kind = (*kind).into();
                                this.changed(cx);
                            });
                        }
                    }),
            );
            if self.value.kind == "transcribe" {
                let owner = cx.entity().downgrade();
                options = options.child(
                    SegmentedControl::new("whole-media")
                        .self_start()
                        .options([
                            SegmentedOption::new(
                                "whole-media-all",
                                localized(cx, "全編 / Entire media"),
                            ),
                            SegmentedOption::new(
                                "whole-media-range",
                                localized(cx, "範囲指定 / Selected range"),
                            ),
                        ])
                        .selected_index(Some(if self.value.whole_media { 0 } else { 1 }))
                        .disabled(frozen)
                        .accessibility_label(localized(
                            cx,
                            "文字起こしの対象範囲 / Transcription scope",
                        ))
                        .on_select(move |ix, _, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                this.value.whole_media = ix == 0;
                                this.changed(cx);
                            });
                        }),
                );
            }
            let selected_rows =
                self.value.kind != "transcribe" && !self.value.source_cue_ids.is_empty();
            if selected_rows {
                options = options.child(locale_format!(
                    cx,
                    "選択した字幕 {} 件が対象です",
                    "Targeting {} selected subtitles",
                    self.value.source_cue_ids.len()
                ));
            }
            options = options.child(
                row()
                    .child(
                        column()
                            .flex_1()
                            .min_w(px(0.))
                            .child(localized(cx, "開始 / From"))
                            .child(
                                Input::new(&self.start)
                                    .aria_label(localized(
                                        cx,
                                        "AIの対象範囲の開始時刻 / AI source range start time",
                                    ))
                                    .disabled(frozen || selected_rows)
                                    .w_full(),
                            ),
                    )
                    .child(
                        column()
                            .flex_1()
                            .min_w(px(0.))
                            .child(localized(cx, "終了 / To"))
                            .child(
                                Input::new(&self.end)
                                    .aria_label(localized(
                                        cx,
                                        "AIの対象範囲の終了時刻 / AI source range end time",
                                    ))
                                    .disabled(frozen || selected_rows)
                                    .w_full(),
                            ),
                    ),
            );
            if self.value.kind == "vocabulary" {
                let label = localized(
                    cx,
                    "解説する表現（空欄なら語彙提案） / Phrase to explain; blank finds expressions",
                );
                options = options.child(
                    column()
                        .child(label.clone())
                        .child(Input::new(&self.focus).aria_label(label).disabled(frozen)),
                );
            }
            options = options.child(self.model_form.clone());
            options = options.child(div().text_color(theme.muted_foreground).child(
                locale_format!(
                cx,
                "{} · モデル: {}",
                "{} · model: {}",
                super::provider_name(provider),
                chosen
                    .as_ref()
                    .map(|m| m.model_id.as_str())
                    .filter(|id| !id.trim().is_empty())
                    .unwrap_or(model.text("未設定", "Not configured"))
            ),
            ));
            content = content
                .child(
                    Button::new("ai-request-options")
                        .self_start()
                        .label(localized(cx, "対象とモデルを変更 / Change scope and model"))
                        .toggled(self.options_open)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.options_open = !this.options_open;
                            cx.notify();
                        })),
                )
                .when(self.options_open, |view| view.child(options));
            let open_ai_settings = Button::new("ai-settings")
                .accessibility_id("ai-settings")
                .self_start()
                .label(localized(
                    cx,
                    "入力を残してAI設定へ / Keep input and open Settings",
                ))
                .disabled(frozen)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.persist(cx);
                    this.session
                        .update(cx, |session, cx| session.open_settings("ai", cx));
                }));
            if !credential_configured || !model_configured {
                let setup_message = match (credential_configured, model_configured) {
                    (false, false) => localized(
                        cx,
                        "AIの認証情報とモデルが未設定です。送信を準備するには、AI設定で認証情報と用途ごとのモデルを設定してください。 / AI credentials and a model are not configured. Set them up in AI Settings before preparing a request.",
                    ),
                    (false, true) => localized(
                        cx,
                        "AIの認証情報が未設定です。送信を準備するには、AI設定で認証情報を設定してください。 / AI credentials are not configured. Set them up in AI Settings before preparing a request.",
                    ),
                    (true, false) => localized(
                        cx,
                        "この用途のモデルが未設定です。AI設定でモデルを選ぶか、上の設定でこの要求だけ上書きしてください。 / No model is configured for this task. Choose one in AI Settings or override it above.",
                    ),
                    (true, true) => String::new(),
                };
                content = content.child(
                    column()
                        .gap_2()
                        .child(Alert::warning("request-setup-warning", setup_message).small())
                        .child(open_ai_settings),
                );
            }
            if self.preparing {
                let (phase_label, progress_pct, loading, metrics) = if let Some((_, progress)) =
                    model
                        .preparation
                        .as_ref()
                        .filter(|(id, _)| self.operation_id.as_ref() == Some(id))
                {
                    let phase = localized(
                        cx,
                        match progress.phase.as_str() {
                            "preparing" => "準備中 / Preparing",
                            "fingerprinting" => "教材ファイルを確認中 / Checking source file",
                            "detecting_speech" | "detecting" => {
                                "発話の区切りを解析中 / Analyzing speech pauses"
                            }
                            "extracting" | "encoding" => {
                                "音声ブロックを抽出中 / Extracting audio blocks"
                            }
                            "verifying" => "音声データを検証中 / Verifying prepared audio",
                            "prepared" => "音声準備が完了 / Audio preparation complete",
                            _ => "音声を準備中 / Preparing audio",
                        },
                    );
                    let measured = matches!(
                        progress.phase.as_str(),
                        "detecting_speech" | "detecting" | "extracting" | "encoding" | "prepared"
                    );
                    let (pct, indeterminate) = if measured && progress.total_ms > 0 {
                        (
                            (progress.processed_ms as f32 / progress.total_ms as f32 * 100.)
                                .clamp(0., 100.),
                            false,
                        )
                    } else if measured && progress.total_chunks > 0 {
                        (
                            (progress.completed_chunks as f32 / progress.total_chunks as f32
                                * 100.)
                                .clamp(0., 100.),
                            false,
                        )
                    } else {
                        (0., true)
                    };
                    let metrics = preparation_metrics(progress, measured, cx);
                    (phase, pct, indeterminate, metrics)
                } else {
                    (localized(cx, "準備中 / Preparing"), 0., true, None)
                };
                content = content.child(
                    column()
                        .id("audio-preparation-progress")
                        .flex_shrink_0()
                        .gap_2()
                        .p_3()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .font_features(tabular_numbers())
                        .child(
                            row()
                                .justify_between()
                                .gap_2()
                                .child(status_tag(phase_label, StatusTone::Accent, cx))
                                .when_some(metrics, |row, metrics| {
                                    row.child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(theme.muted_foreground)
                                            .child(metrics),
                                    )
                                }),
                        )
                        .child(
                            Progress::new("audio-preparation-bar")
                                .value(progress_pct)
                                .loading(loading)
                                .small()
                                .accessibility_label(localized(
                                    cx,
                                    "音声準備の進捗 / Audio preparation progress",
                                )),
                        ),
                );
                content = content.child(
                    Button::new("cancel-preparation")
                        .self_start()
                        .label(localized(
                            cx,
                            "音声準備を取り消す / Cancel audio preparation",
                        ))
                        .disabled(self.store.frozen() || self.retired())
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_preparation(cx))),
                );
            }
            if self.value.kind == "transcribe" && !self.preparations.is_empty() {
                let mut prep_list = column()
                    .gap_2()
                    .p_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border);
                for (index, preparation) in self.preparations.iter().enumerate() {
                    let id = preparation.id.clone();
                    let del_id = preparation.id.clone();
                    let confirming = self.delete_prep_confirmation.as_deref() == Some(id.as_str());
                    let delete_label = localized(cx, "削除 / Delete");
                    let confirm_label = localized(cx, "削除を確定 / Confirm delete");
                    let compatible = self.preparation_matches(preparation, cx);
                    prep_list = prep_list.child(
                        row()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(locale_format!(
                                cx,
                                "{}–{} · {} ブロック",
                                "{}–{} · {} blocks",
                                policy::timestamp(preparation.start_ms),
                                policy::timestamp(preparation.end_ms),
                                preparation.chunk_count,
                            ))
                            .child(status_tag(
                                if compatible {
                                    model.text("再利用可能", "reusable")
                                } else {
                                    model.text(
                                        "現在の選択とは異なる音声",
                                        "Different audio selection",
                                    )
                                },
                                if compatible {
                                    StatusTone::Success
                                } else {
                                    StatusTone::Warning
                                },
                                cx,
                            ))
                            .child(
                                Button::new(("use-preparation", index))
                                    .label(localized(cx, "この音声を使う / Use this audio"))
                                    .disabled(frozen || !compatible)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.estimate(Some(id.clone()), cx)
                                    })),
                            )
                            .child(
                                Button::new(("delete-preparation", index))
                                    .accessibility_label(if confirming {
                                        confirm_label.clone()
                                    } else {
                                        delete_label.clone()
                                    })
                                    .child(crate::ui::style::state_label(
                                        if confirming {
                                            &confirm_label
                                        } else {
                                            &delete_label
                                        },
                                        &[&delete_label, &confirm_label],
                                    ))
                                    .disabled(frozen)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_preparation(del_id.clone(), cx)
                                    })),
                            ),
                    );
                }
                content = content.child(super::DisclosureBox {
                    id: "saved-preparations".into(),
                    label: locale_format!(
                        cx,
                        "保存済み音声（{}件）",
                        "Saved audio ({})",
                        self.preparations.len()
                    ),
                    content: prep_list,
                });
            }
        }
        let unknown_attempts: Vec<_> = model
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.usage.get(&provider))
            .map(|usage| {
                usage
                    .unknown_attempts
                    .iter()
                    .map(|attempt| {
                        let media_label = attempt
                            .media_id
                            .as_deref()
                            .and_then(|media_id| {
                                model
                                    .snapshot
                                    .as_ref()
                                    .and_then(|s| s.media.iter().find(|m| m.id == media_id))
                            })
                            .map(|m| m.title.clone())
                            .filter(|t| !t.is_empty())
                            .unwrap_or_else(|| attempt.job_title.clone());
                        (
                            attempt.id.clone(),
                            attempt.ordinal,
                            attempt.created_at.clone(),
                            media_label,
                            super::job_kind_label(&attempt.kind, cx),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !self.started && !unknown_attempts.is_empty() {
            let mut panel = column()
                .id("request-unknown-attempts")
                .test_support()
                .p_4()
                .gap_3()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.danger)
                .bg(theme.secondary)
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(theme.danger)
                        .child(locale_format!(
                            cx,
                            "結果不明の要求が {} 件あります（利用明細を確認してください）",
                            "{} request(s) with unknown outcomes (acknowledge here to continue)",
                            unknown_attempts.len()
                        )),
                )
                .child(div().text_size(px(13.)).text_color(theme.muted_foreground).child(
                    localized(
                        cx,
                        "処理状況を別に開かなくても、利用明細を確認したうえでここからマークして送信準備を続行できます。 / Acknowledge here after checking provider usage without opening Activity separately.",
                    ),
                ));
            for (attempt_id, ordinal, created_at, title, kind_label) in &unknown_attempts {
                let ack_id = attempt_id.clone();
                panel = panel.child(
                    row()
                        .justify_between()
                        .flex_wrap()
                        .gap_2()
                        .p_2()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(theme.border)
                        .child(div().text_size(px(13.)).child(locale_format!(
                            cx,
                            "{title} · {kind_label} · 要求 {} · {}",
                            "{title} · {kind_label} · request {} · {}",
                            ordinal + 1,
                            super::short_clock(created_at)
                        )))
                        .child(
                            Button::new(format!("request-ack-unknown-{attempt_id}"))
                                .label(localized(
                                    cx,
                                    "利用明細を確認した / Acknowledge provider usage",
                                ))
                                .disabled(frozen)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.resolve_unknown(ack_id.clone(), cx)
                                })),
                        ),
                );
            }
            let mut actions = row().flex_wrap().gap_2();
            if unknown_attempts.len() > 1 {
                actions = actions.child(
                    Button::new("request-ack-all-unknown")
                        .primary()
                        .label(locale_format!(
                            cx,
                            "{} 件の利用明細を確認した",
                            "Acknowledge all {}",
                            unknown_attempts.len()
                        ))
                        .disabled(frozen)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.resolve_all_unknown(provider, cx)
                        })),
                );
            }
            actions = actions.child(
                Button::new("request-open-activity")
                    .label(localized(
                        cx,
                        "入力を残して処理状況を開く / Keep input and open Activity",
                    ))
                    .disabled(frozen)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.persist(cx);
                        this.session
                            .update(cx, |session, cx| session.navigate(Route::Activity, cx));
                    })),
            );
            content = content.child(panel.child(actions));
        }
        let mut blocked_reason = None;
        if let Some(quote) = &self.quote {
            blocked_reason = policy::approval_error(
                quote,
                provider,
                generation,
                chrono::Utc::now().timestamp_millis(),
            );
            content = column()
                .gap_3()
                .child(quote_content(quote, cx))
                .child(content);
            if !quote.is_retry {
                let confirming = self.discard_quote_confirmation.as_ref() == Some(&quote.id);
                let discard = localized(cx, "送信内容を破棄 / Discard request");
                let confirm = localized(cx, "音声も破棄 / Discard unused audio");
                let label = if confirming { &confirm } else { &discard };
                content = content.child(
                    Button::new("discard-free-quote")
                        .self_start()
                        .disabled(frozen)
                        .accessibility_label(label.clone())
                        .child(crate::ui::style::state_label(
                            label.clone(),
                            &[&discard, &confirm],
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.discard_quote(cx))),
                );
            }
        }
        let error = self
            .error
            .clone()
            .or_else(|| self.store.error())
            .map(|error| localized(cx, error));
        let mut footer_actions = row().justify_end().flex_wrap().gap_2().child(
            Button::new("close-ai-request")
                .label(localized(cx, "閉じる / Close"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.session.update(cx, |session, cx| {
                        super::close_detail(session, Some(&this.value.media_id), cx)
                    });
                })),
        );
        if !self.started && self.quote.is_some() && blocked_reason.is_none() {
            footer_actions = footer_actions.child(
                Button::new("approve-ai-quote")
                    .accessibility_id("approve-ai-quote")
                    .primary()
                    .label(super::paid_action(
                        &self.value.kind,
                        Some(&self.value.focus_term),
                        cx,
                    ))
                    .disabled(frozen)
                    .on_click(cx.listener(|this, _, _, cx| this.approve(cx))),
            );
        } else if !self.started
            && self.value.kind == "transcribe"
            && self.quote.is_none()
            && credential_configured
            && model_configured
            && !self.preparing
        {
            footer_actions = footer_actions.child(
                Button::new("prepare-request-audio")
                    .accessibility_id("prepare-request-audio")
                    .label(localized(cx, "音声を準備 / Prepare audio"))
                    .disabled(frozen || self.duration_pending(cx) || self.range(cx).is_err())
                    .on_click(cx.listener(|this, _, _, cx| this.prepare_if_ready(cx))),
            );
        } else if !self.started
            && !self.busy
            && credential_configured
            && model_configured
            && (self.error.is_some() || blocked_reason.is_some())
        {
            footer_actions = footer_actions.child(
                Button::new("refresh-ai-request")
                    .label(localized(cx, "送信内容を更新 / Refresh request"))
                    .on_click(cx.listener(|this, _, _, cx| this.changed(cx))),
            );
        }
        content = content
            .when_some(blocked_reason, |body, reason| {
                body.child(Alert::error("request-blocked", localized(cx, reason)).small())
            })
            .when_some(error, |body, error| {
                body.child(Alert::error("request-error", error).small())
            });
        let footer = column()
            .flex_shrink_0()
            .px_6()
            .py_4()
            .gap_3()
            .border_t_1()
            .border_color(theme.border)
            .child(footer_actions);
        super::super::keyboard::form_tab_navigation(
            column()
                .size_full()
                .gap_0()
                .bg(theme.background)
                .text_color(theme.foreground),
        )
        .child(nav)
        .child(
            gpui_kit::div()
                .id("ai-request-scroll")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(header)
                .child(content),
        )
        .child(footer)
    }
}
