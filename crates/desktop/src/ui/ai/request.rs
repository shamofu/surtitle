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
    operation_id: Option<String>,
    started: bool,
    error: Option<String>,
    source_invalid: bool,
    _subscriptions: Vec<Subscription>,
}
impl RequestDialog {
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
            operation_id: None,
            started: false,
            error: None,
            source_invalid: false,
            _subscriptions: subscriptions,
        };
        this.persist(cx);
        this.load_preparations(cx);
        if this.value.kind != "transcribe"
            && this
                .model(cx)
                .is_some_and(|model| !model.model_id.trim().is_empty())
            && this
                .session
                .read(cx)
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| match snapshot.settings.active_provider {
                    surtitle_core::AiProvider::Vertex => snapshot.settings.credential_configured,
                    surtitle_core::AiProvider::Openai => {
                        snapshot.settings.openai.credential_configured
                    }
                })
        {
            this.estimate(None, cx);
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
        self.quote = None;
        self.value.quote_id = None;
        self.value.preparation_id = None;
        self.persist(cx);
        self.schedule_auto_estimate(cx);
        cx.notify();
    }
    fn schedule_auto_estimate(&mut self, cx: &mut Context<Self>) {
        if self.value.kind == "transcribe" || self.started {
            return;
        }
        let revision = self.revision;
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.revision != revision
                    || this.busy
                    || this.started
                    || this.quote.is_some()
                    || this.value.kind == "transcribe"
                    || !this.credential_configured(cx)
                    || this.range(cx).is_err()
                {
                    return;
                }
                if this
                    .model(cx)
                    .is_some_and(|m| !m.model_id.trim().is_empty() && m.max_output_tokens > 0)
                {
                    this.estimate(None, cx);
                }
            });
        })
        .detach();
    }
    fn refresh_current_quote(&mut self, cx: &mut Context<Self>) {
        let Some(quote_id) = self.quote.as_ref().map(|q| q.id.clone()) else {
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
    fn load_preparations(&mut self, cx: &mut Context<Self>) {
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let media = self.value.media_id.clone();
        run(
            &backend,
            cx,
            async move { commands::transcript::list_transcription_preparations(&state, media) },
            |this, result, cx| match result {
                Ok(values) => {
                    this.preparations = values;
                    if this.value.kind == "transcribe"
                        && this.quote.is_none()
                        && !this.busy
                        && !this.started
                        && this.credential_configured(cx)
                        && this
                            .model(cx)
                            .is_some_and(|m| !m.model_id.trim().is_empty() && m.max_output_tokens > 0)
                    {
                        let (provider, generation) = this.configuration(cx);
                        let target_range = this.range(cx).ok();
                        if let Some(prep) = this.preparations.iter().find(|p| {
                            p.compatible
                                && p.provider == provider
                                && p.ai_configuration_generation == generation
                                && target_range == Some((p.start_ms, p.end_ms))
                                && this.value.whole_media == p.whole_media
                        }) {
                            let id = prep.id.clone();
                            this.estimate(Some(id), cx);
                        }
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
                "先にAI設定で認証情報を設定してください。入力は保存されています。 / Configure AI credentials in Settings before estimating. Your input is saved.",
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
                "見積もり前にAI設定でモデルを選択してください。 / Select a model in Settings before estimating.",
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
            "選択した字幕が変更されました。見積もり前に字幕を選び直してください。 / The selected subtitles changed. Select the source again before estimating.",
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
                    return;
                }
                this.value.preparation_id = preparation;
                this.value.quote_id = Some(quote.id.clone());
                this.quote = Some(Arc::new(quote));
                if !this.store.frozen() {
                    this.persist(cx);
                }
                this.load_preparations(cx);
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
        let unknown = quote.unpriced || quote.maximum_usd.is_none();
        let changed_msg = localized(
            cx,
            "選択した字幕が変更されました。元の字幕から新しい見積もりを確認してください。 / The selected subtitles changed. Review a new estimate from the source.",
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
                        unknown,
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
                        unknown,
                        true,
                        quote.retry_policy.as_ref().map(|p| p.version),
                        Some(quote.ai_configuration_generation),
                    )
                    .await?;
                }
                commands::continuations::discard_ai_continuation(&state, id)?;
                Ok(())
            },
            |this, _, cx| {
                this.started = true;
                this.quote = None;
                this.session.update(cx, |session, cx| session.refresh(cx));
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
        let header = column()
            .flex_shrink_0()
            .px_6()
            .pt_5()
            .pb_4()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .child(div().text_size(px(crate::ui::style::TEXT_HEADING)).font_weight(gpui_kit::FontWeight::SEMIBOLD).child(localized(cx, "AIの見積もり / AI estimate")))
            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(name))
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(localized(
                        cx,
                        "見積もりは送信しません。入力はこの端末に保存されます。 / An estimate does not send a paid request. Unfinished input is saved on this device.",
                    )),
            );
        let mut content = column().p_6().gap_4();
        if let Some(media) = media {
            let audio_track = match media.audio_stream_index {
                Some(index) => locale_format!(cx, "音声トラック {}", "Audio track {}", index),
                None => localized(cx, "既定の音声 / Default audio"),
            };
            content = content.child(div().text_color(theme.muted_foreground).child(format!(
                "{} · {} · {} → {}",
                media.path, audio_track, media.learning_language, media.explanation_language
            )));
        }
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
        if self.value.kind != "transcribe" {
            content = content.child(
                Button::new("reselect-ai-source")
                    .self_start()
                    .label(localized(
                        cx,
                        "入力を残して字幕を選び直す / Keep input and select source subtitles again",
                    ))
                    .disabled(frozen)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.persist(cx);
                        let media = this.value.media_id.clone();
                        let id = this.value.id.clone();
                        let session = this.session.clone();
                        crate::desktop::dialog::close_then(window, cx, move |cx| {
                            session
                                .update(cx, |session, cx| session.request_rebind_ai(id, media, cx));
                        });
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
            content = content.child(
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
                content = content.child(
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
            content = content.child(
                row()
                    .child(
                        column().child(localized(cx, "開始 / From")).child(
                            Input::new(&self.start)
                                .aria_label(localized(
                                    cx,
                                    "AIの対象範囲の開始時刻 / AI source range start time",
                                ))
                                .disabled(frozen)
                                .w(px(220.)),
                        ),
                    )
                    .child(
                        column().child(localized(cx, "終了 / To")).child(
                            Input::new(&self.end)
                                .aria_label(localized(
                                    cx,
                                    "AIの対象範囲の終了時刻 / AI source range end time",
                                ))
                                .disabled(frozen)
                                .w(px(220.)),
                        ),
                    ),
            );
            if self.value.kind == "vocabulary" {
                let label = localized(
                    cx,
                    "解説する表現（空欄なら語彙提案） / Phrase to explain; blank finds expressions",
                );
                content = content.child(
                    column()
                        .child(label.clone())
                        .child(Input::new(&self.focus).aria_label(label).disabled(frozen)),
                );
            }
            content = content.child(self.model_form.clone());
            content = content.child(div().text_color(theme.muted_foreground).child(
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
            let open_ai_settings = Button::new("ai-settings")
                .self_start()
                .label(localized(
                    cx,
                    "入力を残してAI設定へ / Keep input and open Settings",
                ))
                .disabled(frozen)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.persist(cx);
                    let session = this.session.clone();
                    crate::desktop::dialog::close_then(window, cx, move |cx| {
                        session.update(cx, |session, cx| session.open_settings("ai", cx));
                    });
                }));
            if !credential_configured || !model_configured {
                let setup_message = match (credential_configured, model_configured) {
                    (false, false) => localized(
                        cx,
                        "AIの認証情報とモデルが未設定です。見積もりを作成するには、AI設定で認証情報と用途ごとのモデルを設定してください。 / AI credentials and a model are not configured. Set them up in AI Settings before preparing an estimate.",
                    ),
                    (false, true) => localized(
                        cx,
                        "AIの認証情報が未設定です。見積もりを作成するには、AI設定で認証情報を設定してください。 / AI credentials are not configured. Set them up in AI Settings before preparing an estimate.",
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
            } else {
                content = content.child(open_ai_settings);
            }
            if self.preparing {
                let (phase_label, progress_pct, loading, metrics) =
                    if let Some(progress) = model.preparation.as_ref() {
                        let phase = localized(
                            cx,
                            match progress.phase.as_str() {
                                "preparing" => "準備中 / Preparing",
                                "extracting" => "音声を抽出中 / Extracting audio",
                                "detecting" => "発話区間を検出中 / Detecting speech",
                                "encoding" => "音声を圧縮中 / Encoding chunks",
                                other => other,
                            },
                        );
                        let (pct, indeterminate) = if progress.total_ms > 0 {
                            (
                                (progress.processed_ms as f32 / progress.total_ms as f32 * 100.)
                                    .clamp(0., 100.),
                                false,
                            )
                        } else if progress.total_chunks > 0 {
                            (
                                (progress.completed_chunks as f32 / progress.total_chunks as f32
                                    * 100.)
                                    .clamp(0., 100.),
                                false,
                            )
                        } else {
                            (0., true)
                        };
                        let metrics = locale_format!(
                            cx,
                            "{} / {} ms · {} / {} 区間",
                            "{} / {} ms · {} / {} chunks",
                            progress.processed_ms,
                            progress.total_ms,
                            progress.completed_chunks,
                            progress.total_chunks
                        );
                        (phase, pct, indeterminate, Some(metrics))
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
            if self.value.kind == "transcribe" {
                for (index, preparation) in self.preparations.iter().enumerate() {
                    let id = preparation.id.clone();
                    let compatible = preparation.compatible
                        && preparation.provider == provider
                        && preparation.ai_configuration_generation == generation
                        && self.range(cx).ok() == Some((preparation.start_ms, preparation.end_ms))
                        && self.value.whole_media == preparation.whole_media;
                    content = content.child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(locale_format!(
                                cx,
                                "保存した音声準備 · {}–{} · {} 区間",
                                "Prepared audio · {}–{} · {} chunks",
                                policy::timestamp(preparation.start_ms),
                                policy::timestamp(preparation.end_ms),
                                preparation.chunk_count,
                            ))
                            .child(status_tag(
                                if compatible {
                                    model.text("利用可能", "compatible")
                                } else {
                                    model.text("設定変更あり", "settings changed")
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
                                    .label(localized(
                                        cx,
                                        "この準備を見積もる / Estimate this preparation",
                                    ))
                                    .disabled(frozen || !compatible)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.estimate(Some(id.clone()), cx)
                                    })),
                            ),
                    );
                }
            }
        }
        let unknown_attempts: Vec<_> = model
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.budgets.get(&provider))
            .map(|budget| {
                budget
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
                            attempt.held_usd,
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
                            "結果不明の要求が {} 件あります（この画面で確認済みにできます）",
                            "{} request(s) with unknown outcomes (acknowledge here to continue)",
                            unknown_attempts.len()
                        )),
                )
                .child(div().text_size(px(13.)).text_color(theme.muted_foreground).child(
                    localized(
                        cx,
                        "処理状況を別に開かなくても、利用明細を確認したうえでここからマークして見積もりを続行できます。保留額は記録に保持されます。 / Acknowledge here after checking provider usage without opening Activity separately. Retained holds remain recorded.",
                    ),
                ));
            for (attempt_id, ordinal, held_usd, created_at, title, kind_label) in &unknown_attempts
            {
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
                            "{title} · {kind_label} · 要求 {} · 保留 {} · {}",
                            "{title} · {kind_label} · request {} · held {} · {}",
                            ordinal + 1,
                            super::money(*held_usd, cx),
                            super::short_clock(created_at)
                        )))
                        .child(
                            Button::new(format!("request-ack-unknown-{attempt_id}"))
                                .label(localized(cx, "確認済みとしてマーク / Acknowledge"))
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
                            "{} 件をすべて確認済みにする",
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
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.persist(cx);
                        let session = this.session.clone();
                        crate::desktop::dialog::close_then(window, cx, move |cx| {
                            session.update(cx, |session, cx| session.navigate(Route::Activity, cx));
                        });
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
            content = content.child(quote_content(quote, cx));
        }
        let error = self
            .error
            .clone()
            .or_else(|| self.store.error())
            .map(|error| localized(cx, error));
        let mut footer_actions = row().justify_end().flex_wrap().gap_2().child(
            Button::new("close-ai-request")
                .label(if self.started {
                    localized(cx, "閉じる / Close")
                } else {
                    localized(cx, "入力を残して閉じる / Close and keep input")
                })
                .on_click(|_, window, cx| {
                    crate::desktop::dialog::request_close(window, cx);
                }),
        );
        if self.started {
            footer_actions = footer_actions.child(
                Button::new("open-ai-activity")
                    .primary()
                    .label(localized(cx, "処理状況を開く / Open Activity"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let session = this.session.clone();
                        crate::desktop::dialog::close_then(window, cx, move |cx| {
                            session.update(cx, |session, cx| session.navigate(Route::Activity, cx));
                        });
                    })),
            );
        } else {
            let estimate_button = Button::new("estimate-ai")
                .label(if self.preparing {
                    localized(cx, "音声を準備中… / Preparing audio…")
                } else {
                    localized(cx, "見積もりを作成 / Prepare estimate")
                })
                .disabled(frozen);
            let estimate_button = if self.quote.is_none() {
                estimate_button.primary()
            } else {
                estimate_button
            }
            .on_click(cx.listener(|this, _, _, cx| this.estimate(None, cx)));
            footer_actions = footer_actions.child(estimate_button);
            if self.quote.is_some() {
                footer_actions = footer_actions.child(
                    Button::new("approve-ai-quote")
                        .primary()
                        .label(localized(
                            cx,
                            "表示した見積もりを承認して開始 / Approve this estimate and start",
                        ))
                        .disabled(frozen || blocked_reason.is_some())
                        .on_click(cx.listener(|this, _, _, cx| this.approve(cx))),
                );
            }
        }
        let footer = column()
            .flex_shrink_0()
            .px_6()
            .py_4()
            .gap_3()
            .border_t_1()
            .border_color(theme.border)
            .when_some(blocked_reason, |footer, reason| {
                footer.child(Alert::error("request-blocked", localized(cx, reason)).small())
            })
            .when_some(error, |footer, error| {
                footer.child(Alert::error("request-error", error).small())
            })
            .child(footer_actions);
        super::super::keyboard::form_tab_navigation(
            column()
                .size_full()
                .gap_0()
                .bg(theme.background)
                .text_color(theme.foreground),
        )
        .child(header)
        .child(
            gpui_kit::div()
                .id("ai-request-scroll")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(content),
        )
        .child(footer)
    }
}
