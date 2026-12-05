use super::{locale_format, localized};
use crate::ui::style::Button;
use gpui_kit::base::{Disableable, TestSupportExt};
// SPDX-License-Identifier: GPL-3.0-or-later
use super::{
    AiIntent, AiKind, AiView,
    manual::{Binding, ManualForm},
    persistence::Persistence,
    policy, quote_content,
};
use crate::{
    application::{
        ai::{AiQuote, SavedAiResult, VocabularyCandidate},
        transcript::TranscriptReview,
    },
    commands,
    ui::{
        session::{Session, UiEvent, run},
        style::{column, row},
    },
};
use gpui_kit::component::{
    ActiveTheme, Sizable,
    button::ButtonVariants,
    input::{Textarea, TextareaState},
    progress::Progress,
};
use gpui_kit::{
    AppContext, Context, Entity, Subscription, WeakEntity, Window, div, prelude::*, px,
};
use std::{collections::BTreeMap, future::Future, sync::Arc, time::Duration};
use surtitle_ai::{BoundaryChoice, TranscriptRangeSelection, TranscriptResultReview};
struct Loaded {
    quote: AiQuote,
    saved: Vec<SavedAiResult>,
    candidates: Vec<BoundCandidate>,
    review: Option<TranscriptReview>,
    review_error: Option<String>,
    runtime: Option<crate::application::ai::runtime::RuntimeSnapshot>,
}
struct CandidateReceipt {
    candidate: String,
    reference: surtitle_core::EditorDraftVersion,
    created: bool,
}
struct BoundCandidate {
    value: Arc<VocabularyCandidate>,
    cues: Vec<surtitle_core::SubtitleSegment>,
    media_signature: String,
}
impl std::ops::Deref for BoundCandidate {
    type Target = VocabularyCandidate;
    fn deref(&self) -> &Self::Target {
        &self.value
    }
}
pub(super) struct ReviewDialog {
    session: Entity<Session>,
    store: Persistence,
    generation: u64,
    owner: WeakEntity<AiView>,
    job: String,
    stage: Option<super::WorkStage>,
    source_media: Option<String>,
    result_page: usize,
    quote: Option<Arc<AiQuote>>,
    pending_quote: Option<Arc<AiQuote>>,
    refresh_pending: bool,
    saved: Vec<SavedAiResult>,
    candidates: Vec<BoundCandidate>,
    candidate_receipt: Option<CandidateReceipt>,
    saved_candidate_examples: BTreeMap<String, String>,
    review: Option<Arc<TranscriptReview>>,
    runtime: Option<crate::application::ai::runtime::RuntimeSnapshot>,
    details: BTreeMap<u32, TranscriptResultReview>,
    evidence: Option<(u32, Entity<TextareaState>)>,
    pending_evidence: Option<(u32, String)>,
    forms: BTreeMap<String, Entity<ManualForm>>,
    selected: Option<String>,
    recovery_target: Option<String>,
    busy: bool,
    loading: bool,
    delete_confirmation: bool,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}
impl ReviewDialog {
    pub(super) fn media_id(&self) -> Option<&str> {
        self.quote
            .as_ref()
            .map(|quote| quote.media_id.as_str())
            .or(self.source_media.as_deref())
    }
    pub(super) fn bind_source(&mut self, media: Option<String>) {
        self.source_media = media;
    }
    pub fn open_raw(&mut self, draft: &surtitle_core::workspace::UiDraft, cx: &mut Context<Self>) {
        self.stage = Some(super::WorkStage::Results);
        self.recovery_target = draft.fields.get("target").cloned();
        cx.notify();
    }
    pub fn retire_raw(&mut self, id: &str, cx: &mut Context<Self>) {
        self.forms.remove(id);
        if self.selected.as_deref() == Some(id) {
            self.selected = None;
        }
        self.notify_forms(cx);
    }
    pub fn notify_forms(&self, cx: &mut Context<Self>) {
        for form in self.forms.values() {
            form.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }
    pub fn new(
        session: Entity<Session>,
        store: Persistence,
        owner: WeakEntity<AiView>,
        job: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let generation = store.generation();
        let observed = cx.observe(&session, |_, _, cx| cx.notify());
        let changed = cx.subscribe(&session, |this, _, event: &UiEvent, cx| {
            use crate::application::changes::ChangeDomain;
            if let UiEvent::Changed(change) = event
                && matches!(change.domain, ChangeDomain::Jobs | ChangeDomain::Review)
                && change.entity_id.as_deref().is_none_or(|id| id == this.job)
                && this.owner.upgrade().is_some_and(|owner| matches!(
                    owner.read(cx).current_panel(), Some(super::AiPanel::Result(id)) if id == &this.job
                ))
            {
                this.refresh(cx);
            }
        });
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if view.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            session,
            store,
            generation,
            owner,
            job,
            stage: None,
            source_media: None,
            result_page: 0,
            quote: None,
            pending_quote: None,
            refresh_pending: false,
            saved: vec![],
            candidates: vec![],
            candidate_receipt: None,
            saved_candidate_examples: BTreeMap::new(),
            review: None,
            runtime: None,
            details: BTreeMap::new(),
            evidence: None,
            pending_evidence: None,
            forms: BTreeMap::new(),
            selected: None,
            recovery_target: None,
            busy: false,
            loading: false,
            delete_confirmation: false,
            error: None,
            _subscriptions: vec![observed, changed],
        }
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.store.retired(self.generation) {
            return;
        }
        if self.loading || self.busy {
            self.refresh_pending = true;
            return;
        }
        self.refresh_pending = false;
        self.loading = true;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let job = self.job.clone();
        let source_changed = localized(
            cx,
            "候補の読み込み中に元データが変更されました。保存前に再読み込みしてください。 / Source data changed while reading candidates; refresh before saving.",
        );
        let missing_candidate = localized(
            cx,
            "候補の元字幕が見つかりません。結果を再読み込みしてください。 / Candidate source is missing; refresh results.",
        );
        run(
            &backend,
            cx,
            async move {
                let quote = commands::ai::review_ai_job(&state, job.clone())?;
                let saved = commands::ai::list_saved_ai_results(&state, job.clone())?;
                let before = commands::synchronization::get_change_checkpoint(&state)?;
                let snapshot = commands::ai::get_app_snapshot(&state)?;
                let (source, media_signature, candidates) = if let Some(media) = snapshot
                    .media
                    .iter()
                    .find(|media| media.id == quote.media_id)
                {
                    let signature = serde_json::to_string(&(
                        &media.path,
                        media.audio_stream_index,
                        &media.learning_language,
                        &media.explanation_language,
                    ))
                    .map_err(|error| error.to_string())?;
                    let source =
                        commands::subtitles::list_segments(&state, quote.media_id.clone())?;
                    let candidates = if quote.kind == "vocabulary" {
                        commands::ai::list_job_vocabulary_candidates(
                            &state,
                            quote.media_id.clone(),
                            &job,
                        )?
                    } else {
                        vec![]
                    };
                    (source, signature, candidates)
                } else {
                    (vec![], String::new(), vec![])
                };
                if before != commands::synchronization::get_change_checkpoint(&state)? {
                    return Err(source_changed);
                }
                let candidates = candidates
                    .into_iter()
                    .map(|candidate| {
                        let ids = if candidate.source_cue_ids.is_empty() {
                            vec![candidate.segment_id.clone()]
                        } else {
                            candidate.source_cue_ids.clone()
                        };
                        let cues = ids
                            .iter()
                            .map(|id| {
                                source
                                    .iter()
                                    .find(|cue| &cue.id == id)
                                    .cloned()
                                    .ok_or_else(|| missing_candidate.clone())
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        Ok(BoundCandidate {
                            value: Arc::new(candidate),
                            cues,
                            media_signature: media_signature.clone(),
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                let runtime = commands::ai::get_ai_runtime(&state, job.clone())?;
                let (review, review_error) = if quote.kind == "transcribe" {
                    match commands::transcript::get_transcript_review(&state, job).await {
                        Ok(review) => (Some(review), None),
                        Err(error) => (None, Some(error)),
                    }
                } else {
                    (None, None)
                };
                Ok(Loaded {
                    quote,
                    saved,
                    candidates,
                    review,
                    review_error,
                    runtime,
                })
            },
            |this, result, cx| {
                this.loading = false;
                match result {
                    Ok(loaded) => {
                        this.quote = Some(Arc::new(loaded.quote));
                        this.saved = loaded.saved;
                        this.candidates = loaded.candidates;
                        this.review = loaded.review.map(Arc::new);
                        this.runtime = loaded.runtime;
                        this.error = loaded.review_error;
                    }
                    Err(error) => this.error = Some(error),
                }
                if this.refresh_pending {
                    this.refresh(cx);
                }
            },
        );
    }
    pub fn adopt(&mut self, review: TranscriptReview, cx: &mut Context<Self>) {
        self.review = Some(Arc::new(review));
        self.session.update(cx, |session, cx| session.refresh(cx));
        cx.notify();
    }
    fn perform<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        future: impl Future<Output = Result<T, String>> + Send + 'static,
        apply: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if self.busy || (self.store.frozen() || self.store.retired(self.generation)) {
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
                match result {
                    Ok(value) => apply(this, value, cx),
                    Err(error) => this.error = Some(error),
                }
                if this.refresh_pending && !this.loading {
                    this.refresh(cx);
                }
                this.session.update(cx, |session, cx| session.refresh(cx));
            },
        );
    }
    fn is_unapproved(&self, session: &Session) -> bool {
        self.quote.as_ref().is_some_and(|q| !q.is_retry)
            || session
                .snapshot
                .as_ref()
                .is_some_and(|s| s.prepared_requests.iter().any(|q| q.id == self.job))
    }
    fn delete_this_job(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.store.frozen() || self.store.retired(self.generation) {
            return;
        }
        if !self.delete_confirmation {
            self.delete_confirmation = true;
            cx.notify();
            return;
        }
        self.delete_confirmation = false;
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let job = self.job.clone();
        let owner = self.owner.clone();
        let removed = self.job.clone();
        let unapproved = self.is_unapproved(self.session.read(cx));
        self.perform(
            cx,
            async move {
                if unapproved {
                    commands::ai::discard_ai_quote(&state, job)
                } else {
                    commands::ai::delete_ai_job(&state, job)
                }
            },
            move |_, _, cx| {
                let _ = owner.update(cx, |owner, cx| owner.job_deleted(&removed, cx));
            },
        );
    }
    fn job_action(&mut self, action: &str, cx: &mut Context<Self>) {
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let job = self.job.clone();
        match action {
            "pause" => self.perform(
                cx,
                async move { commands::ai::pause_ai_job(&state, job) },
                |this, _, cx| this.refresh(cx),
            ),
            "cancel" => self.perform(
                cx,
                async move { commands::ai::cancel_ai_job(&state, job) },
                |this, _, cx| this.refresh(cx),
            ),
            "retry-local" => self.perform(
                cx,
                async move { commands::ai::retry_ai_application(&state, job) },
                |this, _, cx| this.refresh(cx),
            ),
            "retry-quote" => self.perform(
                cx,
                async move { commands::ai::create_retry_quote(&state, job) },
                |this, quote, _| {
                    this.pending_quote = Some(Arc::new(quote));
                    this.stage = None;
                },
            ),
            _ => {}
        }
    }
    fn resolve_unknown(&mut self, attempt_id: String, cx: &mut Context<Self>) {
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.perform(
            cx,
            async move { commands::ai::resolve_unknown_attempt(&state, attempt_id) },
            |this, _, cx| this.after_acknowledgment(cx),
        );
    }
    fn resolve_all_unknown(&mut self, provider: surtitle_core::AiProvider, cx: &mut Context<Self>) {
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        self.perform(
            cx,
            async move { commands::ai::resolve_all_unknown_attempts(&state, provider).map(|_| ()) },
            |this, _, cx| this.after_acknowledgment(cx),
        );
    }
    fn after_acknowledgment(&mut self, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| session.refresh(cx));
        if let Some(quote) = &self.pending_quote {
            let id = quote.id.clone();
            let state = self.session.read(cx).backend.state.clone();
            self.perform(
                cx,
                async move { commands::ai::review_ai_job(&state, id) },
                |this, quote, cx| {
                    this.pending_quote = Some(Arc::new(quote));
                    this.stage = None;
                    this.refresh(cx);
                },
            );
        } else {
            self.refresh(cx);
        }
    }
    fn approve(&mut self, cx: &mut Context<Self>) {
        let Some(quote) = self
            .pending_quote
            .clone()
            .or_else(|| self.quote.clone().filter(|q| !q.is_retry))
        else {
            return;
        };
        let Some(snapshot) = &self.session.read(cx).snapshot else {
            return;
        };
        if let Some(error) = policy::approval_error(
            &quote,
            snapshot.settings.active_provider,
            snapshot.settings.ai_configuration_generation,
            surtitle_core::datetime::now_ms(),
        ) {
            self.error = Some(error);
            return;
        }
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();

        let approved = quote.id.clone();
        self.perform(
            cx,
            async move {
                if quote.is_retry {
                    commands::ai::reapprove_quote(
                        &state,
                        quote.id.clone(),
                        quote.digest.clone(),
                        true,
                        quote.retry_policy.as_ref().map(|p| p.version),
                        Some(quote.ai_configuration_generation),
                    )
                    .await
                } else {
                    commands::ai::approve_quote(
                        &state,
                        quote.id.clone(),
                        quote.digest.clone(),
                        true,
                        quote.retry_policy.as_ref().map(|p| p.version),
                        Some(quote.ai_configuration_generation),
                    )
                    .await
                }
            },
            move |this, _, cx| {
                this.pending_quote = None;
                this.stage = None;
                this.session.update(cx, |session, cx| {
                    session.refresh(cx);
                    cx.emit(UiEvent::AiApproved {
                        source: super::AiPanel::Result(this.job.clone()),
                        job_id: approved,
                    });
                });
                this.refresh(cx);
            },
        );
    }
    fn apply_translation_button(
        &self,
        index: usize,
        ordinal: u32,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Button {
        Button::new(("apply-saved-translation", index))
            .self_start()
            .label(localized(
                cx,
                "字幕の訳文を更新（追加送信なし） / Update subtitle translations locally",
            ))
            .disabled(disabled)
            .on_click(cx.listener(move |this, _, _, cx| this.apply_saved(ordinal, cx)))
    }
    fn apply_saved(&mut self, ordinal: u32, cx: &mut Context<Self>) {
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let job = self.job.clone();
        self.perform(
            cx,
            async move { commands::ai::apply_saved_ai_result(&state, job, ordinal) },
            |this, _, cx| this.refresh(cx),
        );
    }
    fn save_candidate(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.busy || self.store.frozen() || self.store.retired(self.generation) {
            return;
        }
        let Some(c) = self.candidates.get(index) else {
            return;
        };
        let candidate = c.value.as_ref().clone();
        let candidate_id = candidate.id.clone();
        let cues = c.cues.clone();
        let signature = c.media_signature.clone();
        let receiver = self.session.update(cx, |session, cx| {
            session.prepare_candidate(candidate, cues, signature, cx)
        });
        self.busy = true;
        self.error = None;
        let generation = self.generation;
        // Root owns the combined source-writer gate; counting this receiver as
        // an in-flight domain operation would make that gate await itself.
        cx.spawn(async move |view, cx| {
            let result = receiver.await.unwrap_or_else(|_| Err(String::new()));
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                if this.store.retired(generation) {
                    return;
                }
                match result {
                    Ok(surtitle_core::CaptureResult::Candidate {
                        view: draft,
                        created,
                    }) => {
                        this.candidate_receipt = Some(CandidateReceipt {
                            candidate: candidate_id,
                            reference: surtitle_core::EditorDraftVersion {
                                id: draft.draft.id,
                                version: draft.draft.version,
                            },
                            created,
                        });
                        this.session.update(cx, |session, cx| session.refresh(cx));
                    }
                    Ok(surtitle_core::CaptureResult::AlreadySaved { example_id, .. }) => {
                        this.candidate_receipt = None;
                        this.saved_candidate_examples
                            .insert(candidate_id, example_id);
                    }
                    Err(error) => {
                        this.error = Some(if error.is_empty() {
                            localized(
                                cx,
                                "候補の準備が中断されました。 / Candidate preparation stopped.",
                            )
                        } else {
                            error
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn undo_candidate(&mut self, cx: &mut Context<Self>) {
        let Some(receipt) = self
            .candidate_receipt
            .as_ref()
            .filter(|receipt| receipt.created)
        else {
            return;
        };
        let reference = receipt.reference.clone();
        let state = self.session.read(cx).backend.state.clone();
        self.perform(
            cx,
            async move { commands::editor_drafts::delete_editor_draft(&state, reference) },
            |this, (), cx| {
                this.candidate_receipt = None;
                this.session.update(cx, |session, cx| session.refresh(cx));
            },
        );
    }
    fn update_review(&mut self, action: ReviewAction, cx: &mut Context<Self>) {
        let Some(review) = self.review.clone() else {
            return;
        };
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let host = backend.host.clone();
        let job = self.job.clone();
        let digest = review.draft.digest.clone();
        match action {
            ReviewAction::Apply => {
                self.perform(
                    cx,
                    async move {
                        commands::transcript::apply_transcript_review(&state, job, digest).await
                    },
                    |this, value, cx| this.adopt(value, cx),
                )
            }
            ReviewAction::Warning(id) => self.perform(
                cx,
                async move {
                    commands::transcript::acknowledge_transcript_warning(&state, job, digest, id)
                        .await
                },
                |this, value, cx| this.adopt(value, cx),
            ),
            ReviewAction::Boundary(id, choice) => self.perform(
                cx,
                async move {
                    commands::transcript::resolve_transcript_boundary(
                        &state, job, digest, id, choice,
                    )
                    .await
                },
                |this, value, cx| this.adopt(value, cx),
            ),
            ReviewAction::Select(ordinal, version, source) => self.perform(
                cx,
                async move {
                    commands::transcript::select_transcript_range_source(
                        &state, job, digest, ordinal, version, source,
                    )
                    .await
                },
                |this, value, cx| this.adopt(value, cx),
            ),
            ReviewAction::Reparse(ordinal, evidence) => self.perform(
                cx,
                async move {
                    let review = commands::transcript::reparse_transcript_evidence(
                        &state,
                        job.clone(),
                        ordinal,
                        evidence,
                    )
                    .await?;
                    let detail =
                        commands::transcript::get_transcript_result_detail(&state, job, ordinal)
                            .await?;
                    Ok((review, detail))
                },
                move |this, (review, detail), cx| {
                    this.details.insert(ordinal, detail);
                    this.adopt(review, cx);
                },
            ),
            ReviewAction::Candidate(ordinal, candidate) => self.perform(
                cx,
                async move {
                    let review = commands::transcript::select_transcript_reparse(
                        &state,
                        job.clone(),
                        ordinal,
                        candidate,
                        digest,
                    )
                    .await?;
                    let detail =
                        commands::transcript::get_transcript_result_detail(&state, job, ordinal)
                            .await?;
                    Ok((review, detail))
                },
                move |this, (review, detail), cx| {
                    this.details.insert(ordinal, detail);
                    this.adopt(review, cx);
                },
            ),
            ReviewAction::Repair(boundary) => self.perform(
                cx,
                async move {
                    commands::transcript::prepare_boundary_repair(
                        host, &state, job, digest, boundary,
                    )
                    .await
                },
                |this, quote, _| {
                    this.pending_quote = Some(Arc::new(quote));
                    this.stage = None;
                },
            ),
        }
    }
    fn show_parse(&mut self, ordinal: u32, candidate: Option<&str>, cx: &mut Context<Self>) {
        let Some(detail) = self.details.get(&ordinal) else {
            return;
        };
        let rows = match candidate {
            None => detail.original_rows.as_deref(),
            Some(id) => detail.reparses.iter().find(|c| c.id == id).and_then(|c| {
                match c.output.as_ref()? {
                    surtitle_ai::ParsedOutput::Transcript { cues } => Some(cues.as_slice()),
                    _ => None,
                }
            }),
        };
        if let Some(rows) = rows {
            use std::fmt::Write;
            let mut text = String::new();
            let untimed = localized(cx, "時刻未確定 / Untimed");
            for cue in rows {
                if cue.timing_precision == "cue" {
                    let _ = writeln!(
                        text,
                        "{}–{}  {}",
                        policy::timestamp(cue.start_ms),
                        policy::timestamp(cue.end_ms),
                        cue.text
                    );
                } else {
                    let _ = writeln!(text, "{untimed}  {}", cue.text);
                }
            }
            self.pending_evidence = Some((ordinal, text));
            cx.notify();
        }
    }
    fn detail(&mut self, ordinal: u32, cx: &mut Context<Self>) {
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let job = self.job.clone();
        if self.details.remove(&ordinal).is_some() {
            if self
                .evidence
                .as_ref()
                .is_some_and(|(shown, _)| *shown == ordinal)
            {
                self.evidence = None;
            }
            cx.notify();
            return;
        }
        self.perform(
            cx,
            async move {
                commands::transcript::get_transcript_result_detail(&state, job, ordinal).await
            },
            move |this, detail, _| {
                this.details.insert(ordinal, detail);
            },
        );
    }
    fn comparison(
        &self,
        ordinal: u32,
        detail: &TranscriptResultReview,
        disabled: bool,
        cx: &Context<Self>,
    ) -> gpui_kit::Div {
        let theme = cx.theme();
        let detail_state = super::transcript_result_state_label(detail.state, cx);
        let detail_reason = detail
            .reason
            .map(|reason| super::transcript_result_reason_label(reason, cx))
            .unwrap_or_else(|| localized(cx, "問題なし / None"));
        let mut section =
            column()
                .p_3()
                .border_1()
                .border_color(theme.border)
                .child(locale_format!(
                    cx,
                    "保存応答の詳細 #{} · {detail_state} · {detail_reason}",
                    "Saved evidence #{} · {detail_state} · {detail_reason}",
                    ordinal + 1
                ));
        if let Some(evidence) = &detail.evidence {
            if let (Some(text), Some(review)) = (
                policy::original_transcript_text(&evidence.response),
                self.review.as_ref(),
            ) && let Some(chunk) = review
                .draft
                .chunks
                .iter()
                .find(|chunk| chunk.ordinal == ordinal)
            {
                let binding = Binding {
                    job: self.job.clone(),
                    digest: review.draft.digest.clone(),
                    target: format!("range:{ordinal}"),
                    version: chunk.range_version,
                    start: chunk.request_start_ms,
                    end: chunk.request_end_ms,
                };
                section = section.child(Button::new(("copy-provider-text",ordinal as usize)).self_start().label(localized(cx, "本文だけを手動欄へコピー（時刻は自分で確認） / Copy transcript text; review timing manually")).disabled(disabled || review.applied).on_click(cx.listener(move |this,_,window,cx|this.copy_into_form(binding.clone(),vec![policy::RawRow{start:String::new(),end:String::new(),text:text.clone()}],false,window,cx))));
            }
            section = section.child(locale_format!(
                cx,
                "モデル {} · パーサー {} · {}",
                "Model {} · parser {} · {}",
                evidence.model_id,
                evidence.parser_revision,
                if evidence.complete {
                    localized(cx, "完全な応答 / Complete")
                } else {
                    localized(cx, "不完全な応答 / Incomplete")
                }
            ));
            if let Some(diag) = &detail.timing_diagnostics {
                let diag_summary = locale_format!(
                    cx,
                    "応答の単語 {} 件・有効 {} 件。同期字幕 {} 行、時刻未確定 {} 行。逆転 {}、順序異常 {}、範囲外 {}、表記不一致 {}、時刻欠落 {}、長すぎる単語 {}",
                    "Words returned {}, valid {}. Timed rows {}, untimed rows {}. Reversed {}, out of order {}, outside {}, unaligned {}, invalid offsets {}, overlong words {}",
                    diag.total_words,
                    diag.valid_anchors,
                    diag.timed_cues,
                    diag.source_blocks,
                    diag.reversed_time,
                    diag.out_of_order,
                    diag.outside_audio,
                    diag.unaligned_words,
                    diag.invalid_offset,
                    diag.overlong_words
                );
                if diag.missing_words {
                    section = section.child(localized(cx, "単語時刻がない本文があります / Some transcript text has no word timestamps"));
                }
                section = section.child(
                    div()
                        .text_size(px(13.))
                        .text_color(theme.muted_foreground)
                        .child(diag_summary),
                );
            }
            section = section.child(
                Button::new(("view-raw-evidence", ordinal as usize))
                    .self_start()
                    .label(localized(cx, "応答JSONを表示 / Show response JSON"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(evidence) = this
                            .details
                            .get(&ordinal)
                            .and_then(|detail| detail.evidence.as_ref())
                        {
                            match serde_json::to_string_pretty(&evidence.response) {
                                Ok(text) => this.pending_evidence = Some((ordinal, text)),
                                Err(error) => this.error = Some(error.to_string()),
                            }
                            cx.notify();
                        }
                    })),
            );
        }
        if let Some(rows) = &detail.original_rows {
            let timed = rows.iter().filter(|r| r.timing_precision == "cue").count();
            let untimed = rows.len() - timed;

            section = section.child(
                Button::new(("view-original-parse", ordinal as usize))
                    .self_start()
                    .label(localized(
                        cx,
                        "当初の字幕をすべて表示 / View all original rows",
                    ))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.show_parse(ordinal, None, cx)),
                    ),
            );
            section = section.child(locale_format!(
                cx,
                "当初の解析　同期字幕 {} 行・時刻未確定 {} 行",
                "Original parse · {} timed, {} untimed rows",
                timed,
                untimed
            ));
        }
        for candidate in &detail.reparses {
            let id = candidate.id.clone();
            let cand_state = super::transcript_result_state_label(candidate.state, cx);
            let cand_reason = candidate
                .reason
                .map(|reason| super::transcript_result_reason_label(reason, cx))
                .unwrap_or_else(|| localized(cx, "問題なし / None"));
            if let Some(surtitle_ai::ParsedOutput::Transcript { cues }) = &candidate.output {
                let timed = cues
                    .iter()
                    .filter(|cue| cue.timing_precision == "cue")
                    .count();
                section = section.child(locale_format!(
                    cx,
                    "再解析候補　同期字幕 {} 行・時刻未確定 {} 行",
                    "Candidate · {} timed, {} untimed rows",
                    timed,
                    cues.len() - timed
                ));
                let compare_id = id.clone();
                section = section.child(
                    Button::new(format!("preview-candidate-{id}"))
                        .self_start()
                        .label(localized(
                            cx,
                            "候補の字幕をすべて表示 / View all candidate rows",
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_parse(ordinal, Some(&compare_id), cx)
                        })),
                );
                for cue in cues.iter().take(3) {
                    section = section.child(cue.text.chars().take(160).collect::<String>());
                }
            }
            section = section
                .child(locale_format!(
                    cx,
                    "パーサー {} · {cand_state} · {cand_reason} · {}",
                    "Parser {} · {cand_state} · {cand_reason} · {}",
                    candidate.parser_revision,
                    if candidate.selected {
                        localized(cx, "選択中 / Selected")
                    } else {
                        localized(cx, "未選択 / Not selected")
                    }
                ))
                .child(
                    Button::new(format!("select-reparse-{id}"))
                        .self_start()
                        .label(localized(
                            cx,
                            "この解析候補を選択 / Select this parser candidate",
                        ))
                        .disabled(disabled || candidate.selected || candidate.output.is_none())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update_review(ReviewAction::Candidate(ordinal, id.clone()), cx)
                        })),
                );
        }
        if let Some((_, evidence)) = self
            .evidence
            .as_ref()
            .filter(|(shown, _)| *shown == ordinal)
        {
            let label = localized(
                cx,
                "選択した字幕・保存応答の詳細 / Selected transcript or saved response",
            );
            section = section.child(label.clone()).child(
                Textarea::new(evidence)
                    .aria_label(label)
                    .readonly(true)
                    .h(px(280.)),
            );
        }
        section
    }
    fn open_form(
        &mut self,
        binding: Binding,
        segments: Vec<surtitle_ai::ReviewText>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = binding.id();
        if !self.forms.contains_key(&id) {
            let session = self.session.clone();
            let store = self.store.clone();
            let parent = cx.entity().downgrade();
            let entity = cx.new(|cx| {
                ManualForm::new(
                    session,
                    store,
                    parent,
                    binding,
                    policy::rows(&segments),
                    window,
                    cx,
                )
            });
            self.forms.insert(id.clone(), entity);
        }
        self.selected = Some(id);
        cx.notify();
    }
    fn copy_into_form(
        &mut self,
        binding: Binding,
        rows: Vec<policy::RawRow>,
        replace: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = binding.id();
        self.open_form(binding, vec![], window, cx);
        if let Some(form) = self.forms.get(&id) {
            form.update(cx, |form, cx| form.copy_rows(rows, replace, cx));
        }
    }
    fn play(&mut self, media: String, start: u64, end: u64, cx: &mut Context<Self>) {
        let backend = self.session.read(cx).backend.clone();
        let state = backend.state.clone();
        let host = backend.host.clone();
        let not_ready_msg = localized(
            cx,
            "再生の準備が完了しませんでした。 / The player did not become ready.",
        );
        self.perform(
            cx,
            async move {
                commands::playback::load_media(host.clone(), &state, media).await?;
                let deadline = std::time::Instant::now() + Duration::from_secs(15);
                loop {
                    let player = commands::playback::get_player_state(&state)?;
                    if let Some(error) = player.error {
                        return Err(error);
                    }
                    if player.ready {
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        return Err(not_ready_msg);
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                commands::playback::player_control(
                    host,
                    &state,
                    crate::player::Control {
                        action: "seek".into(),
                        value: None,
                        start_ms: Some(start),
                        end_ms: Some(end),
                        bounds: None,
                        track_kind: None,
                    },
                )
                .await
            },
            |_, _, _| {},
        );
    }
}
enum ReviewAction {
    Apply,
    Warning(String),
    Boundary(String, BoundaryChoice),
    Select(u32, u64, TranscriptRangeSelection),
    Reparse(u32, String),
    Candidate(u32, String),
    Repair(String),
}
impl Render for ReviewDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(review) = self.review.clone()
            && let Some(target) = self.recovery_target.take()
        {
            if let Some(ordinal) = target
                .strip_prefix("range:")
                .and_then(|ordinal| ordinal.parse::<u32>().ok())
            {
                if let Some(chunk) = review
                    .draft
                    .chunks
                    .iter()
                    .find(|chunk| chunk.ordinal == ordinal)
                {
                    self.open_form(
                        Binding {
                            job: self.job.clone(),
                            digest: review.draft.digest.clone(),
                            target: target.clone(),
                            version: chunk.range_version,
                            start: chunk.request_start_ms,
                            end: chunk.request_end_ms,
                        },
                        chunk.segments.clone(),
                        window,
                        cx,
                    );
                }
            } else if let Some(id) = target.strip_prefix("boundary:")
                && let Some(boundary) = review
                    .draft
                    .conflicts
                    .iter()
                    .find(|boundary| boundary.id == id)
            {
                self.open_form(
                    Binding {
                        job: self.job.clone(),
                        digest: review.draft.digest.clone(),
                        target: target.clone(),
                        version: 0,
                        start: boundary.start_ms,
                        end: boundary.end_ms,
                    },
                    boundary.left_alternative.clone(),
                    window,
                    cx,
                );
            }
        }
        if let Some((ordinal, text)) = self.pending_evidence.take() {
            self.evidence = Some((
                ordinal,
                cx.new(|cx| TextareaState::new(window, cx).default_value(text)),
            ));
        }
        let theme = cx.theme().clone();
        let disabled = self.busy || (self.store.frozen() || self.store.retired(self.generation));
        let session = self.session.read(cx);
        let job = session
            .snapshot
            .as_ref()
            .and_then(|s| s.jobs.iter().find(|j| j.id == self.job));
        let job_kind = job.map(|j| j.kind.clone());
        let media_title = job
            .and_then(|job| job.media_id.as_ref())
            .or_else(|| self.quote.as_ref().map(|quote| &quote.media_id))
            .and_then(|id| {
                session
                    .snapshot
                    .as_ref()?
                    .media
                    .iter()
                    .find(|media| &media.id == id)
            })
            .map(|media| media.title.clone());
        let unapproved = self.is_unapproved(session);
        let can_delete_job = unapproved || job.is_some_and(super::can_remove_job);
        let (delete_job_label, confirm_delete_job_label) = if unapproved {
            (
                localized(cx, "送信内容を破棄 / Discard request"),
                localized(cx, "音声も破棄 / Discard unused audio"),
            )
        } else {
            (
                localized(cx, "保存結果を削除 / Delete saved result"),
                localized(cx, "削除を確定 / Confirm delete"),
            )
        };
        let current_delete_label = if self.delete_confirmation {
            &confirm_delete_job_label
        } else {
            &delete_job_label
        };
        use super::WorkStage;
        let approval = self
            .pending_quote
            .clone()
            .or_else(|| self.quote.clone().filter(|q| !q.is_retry));
        let has_readable_results = !self.saved.is_empty()
            || !self.candidates.is_empty()
            || self
                .review
                .as_ref()
                .is_some_and(|r| !r.draft.segments.is_empty());
        let has_results = has_readable_results
            || job.is_some_and(|j| {
                j.has_transcript_result || j.pending_results > 0 || j.request_counts.succeeded > 0
            })
            || self
                .review
                .as_ref()
                .is_some_and(|r| !r.draft.pending_ranges.is_empty());
        let live = job.is_some_and(|j| matches!(j.status.as_str(), "queued" | "running"));
        let default_stage = if approval.is_some() || unapproved {
            WorkStage::Send
        } else if live || !has_results {
            WorkStage::Running
        } else {
            WorkStage::Results
        };
        let has_scope = self.quote.is_some() || approval.is_some();
        let available = move |stage| match stage {
            WorkStage::Send => has_scope,
            WorkStage::Running => !unapproved,
            WorkStage::Results => !unapproved && has_results,
        };
        let stage = self
            .stage
            .filter(|stage| available(*stage))
            .unwrap_or(default_stage);
        let view = cx.entity().downgrade();
        let nav = stage.navigation(
            available,
            move |target| {
                !unapproved
                    && (target == WorkStage::Send
                        || target == WorkStage::Running && !live && has_results)
            },
            move |target, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.stage = Some(target);
                    cx.notify();
                });
            },
        );
        let header = column()
            .px_3()
            .py_2()
            .gap_2()
            .when_some(media_title, |header, title| {
                header.child(
                    super::heading("ai-review-heading",title)
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD),
                )
            })
            .when_some(job, |header, job| {
                let counts = &job.request_counts;
                header
                    .child(super::readable_text("ai-review-job-state",format!(
                        "{} · {} · {} · {}",
                        super::provider_name(job.provider),
                        super::job_kind_label(&job.kind, cx),
                        super::job_status_label(&job.status, cx),
                        super::result_state_label(job.result_state, cx)
                    )).text_color(theme.muted_foreground))
                    .when(stage == WorkStage::Running && counts.total > 0 && job.progress > 0., |header| header.child(
                        Progress::new("review-job-progress").value((job.progress * 100.).clamp(0.,100.) as f32)
                            .small()
                            .accessibility_label(localized(cx, "処理の進捗 / Job progress"))
                    ))
                    .when(counts.total > 0, |h| {
                        h.child(super::readable_text("ai-review-block-count",locale_format!(
                                cx,
                                "成功 {} / {} ブロック",
                                "Successful blocks {} / {}",
                                counts.succeeded,
                                counts.total
                            )).font_features(super::tabular_numbers()))
                    })
                    .when(has_readable_results && job.execution_outcome.as_deref() == Some("partial"), |header| {
                        header.child(localized(cx, "一部の処理が未完了です。「結果」から届いた内容を使えます。 / Some work is unfinished. Open Results to use what has arrived."))
                    })
                    .when(!live && matches!(job.status.as_str(), "failed" | "unknown") && counts.succeeded == 0, |header| {
                        header.child(localized(cx, "利用できる結果はまだありません。再送信する場合は対象を確認してください。 / No results are available yet. Review the remaining scope before sending again."))
                    })
                    .child(super::readable_text("ai-review-reported-usage",super::usage_summary(&job.usage, cx)))
                    .when_some(job.message.as_ref(), |h, message| {
                        h.child(
                            super::readable_text("ai-review-progress-message",localized(cx, message)).text_color(theme.muted_foreground),
                        )
                    })
            }).when(stage == WorkStage::Running && live, |header| {
                header.child(super::readable_text("ai-review-background",localized(cx,
                    "このパネルを閉じて視聴を続けられます。処理は続きます。 / You can close this panel and keep watching while processing continues.")))
            });
        let actions = row()
            .flex_wrap()
            .gap_2()
            .child(
                Button::new("refresh-ai-job")
                    .label(localized(cx, "再読込 / Refresh"))
                    .disabled(disabled || self.loading)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .when(
                job.is_some_and(|job| {
                    job.issue
                        .as_ref()
                        .is_some_and(|issue| issue.next_action == "retry_local")
                }),
                |bar| {
                    bar.child(
                        Button::new("retry-local-ai")
                            .label(localized(
                                cx,
                                "保存結果の反映を再試行 / Retry local application",
                            ))
                            .disabled(disabled)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.job_action("retry-local", cx)),
                            ),
                    )
                },
            )
            .when(can_delete_job, |bar| {
                bar.child(
                    Button::new("review-delete-job")
                        .accessibility_label(current_delete_label.clone())
                        .child(crate::ui::style::state_label(
                            current_delete_label.clone(),
                            &[&delete_job_label, &confirm_delete_job_label],
                        ))
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, _, cx| this.delete_this_job(cx))),
                )
            });
        let mut content = column().p_3().gap_3();
        if let Some(job) = job
            && stage == WorkStage::Running
        {
            if job.status == "running" {
                content = content.child(
                    Button::new("pause-ai-job")
                        .label(localized(
                            cx,
                            "次の要求前に一時停止 / Pause before next request",
                        ))
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, _, cx| this.job_action("pause", cx))),
                );
            }
            if ["queued", "paused", "running"].contains(&job.status.as_str()) {
                content = content.child(
                    Button::new("cancel-ai-job")
                        .label(localized(cx, "中止 / Cancel"))
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, _, cx| this.job_action("cancel", cx))),
                );
            }
            if ["paused", "failed", "unknown"].contains(&job.status.as_str())
                && job.request_counts.succeeded < job.request_counts.total
            {
                content = content.child(
                    Button::new("retry-ai-estimate")
                        .label(localized(
                            cx,
                            "残りの送信内容を確認 / Review unfinished work",
                        ))
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, _, cx| this.job_action("retry-quote", cx))),
                );
            }
            for (index, range) in job
                .transcription_ranges
                .iter()
                .filter(|r| r.state == "failed")
                .enumerate()
            {
                let owner = self.owner.clone();
                let media = job.media_id.clone().unwrap_or_default();
                let start = range.start_ms;
                let end = range.end_ms;
                content = content.child(
                    Button::new(("failed-range-retry", index))
                        .self_start()
                        .label(locale_format!(
                            cx,
                            "失敗区間を確認 {}–{}",
                            "Review failed range {}–{}",
                            policy::timestamp(start),
                            policy::timestamp(end)
                        ))
                        .disabled(disabled)
                        .on_click(move |_, window, cx| {
                            let _ = owner.update(cx, |owner, cx| {
                                owner.request(
                                    AiIntent {
                                        media_id: media.clone(),
                                        kind: AiKind::Transcription,
                                        start_ms: start,
                                        end_ms: end,
                                        focus_term: None,
                                    },
                                    window,
                                    cx,
                                )
                            });
                        }),
                );
            }
        }
        let mut quote_blocked = None;
        if let Some(quote) = approval.as_ref().or(self.quote.as_ref()) {
            let unknown_attempts: Vec<_> = session
                .snapshot
                .as_ref()
                .and_then(|s| s.usage.get(&quote.provider))
                .map(|b| {
                    b.unknown_attempts
                        .iter()
                        .filter(|a| approval.is_some() || a.job_id == self.job)
                        .map(|a| (a.id.clone(), a.ordinal, a.created_at.clone()))
                        .collect()
                })
                .unwrap_or_default();
            if !unknown_attempts.is_empty() {
                let provider = quote.provider;
                let mut panel = column()
                    .id("review-unknown-attempts")
                    .test_support()
                    .p_3()
                    .gap_2()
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
                                "{} request(s) with unknown outcomes (acknowledge here)",
                                unknown_attempts.len()
                            )),
                    );
                for (attempt_id, ordinal, created_at) in &unknown_attempts {
                    let ack_id = attempt_id.clone();
                    panel = panel.child(
                        row()
                            .justify_between()
                            .flex_wrap()
                            .gap_2()
                            .child(div().text_size(px(13.)).child(locale_format!(
                                cx,
                                "要求 {} · {}",
                                "Request {} · {}",
                                ordinal + 1,
                                super::short_clock(created_at)
                            )))
                            .child(
                                Button::new(format!("review-ack-unknown-{attempt_id}"))
                                    .label(localized(
                                        cx,
                                        "利用明細を確認した / Acknowledge provider usage",
                                    ))
                                    .disabled(disabled)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.resolve_unknown(ack_id.clone(), cx)
                                    })),
                            ),
                    );
                }
                if approval.is_some() && unknown_attempts.len() > 1 {
                    panel = panel.child(
                        Button::new("review-ack-all-unknown")
                            .self_start()
                            .primary()
                            .label(locale_format!(
                                cx,
                                "{} 件の利用明細を確認した",
                                "Acknowledge all {}",
                                unknown_attempts.len()
                            ))
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.resolve_all_unknown(provider, cx)
                            })),
                    );
                }
                content = content.child(panel);
            }
        }
        if stage == WorkStage::Send
            && let Some(quote) = approval.clone()
        {
            content = content.child(quote_content(&quote, cx));
            let settings = session.snapshot.as_ref().map(|s| &s.settings);
            quote_blocked = settings
                .and_then(|s| {
                    policy::approval_error(
                        &quote,
                        s.active_provider,
                        s.ai_configuration_generation,
                        surtitle_core::datetime::now_ms(),
                    )
                })
                .or_else(|| {
                    settings
                        .is_none()
                        .then(|| localized(cx, "設定を読み込み中です。 / Settings are loading."))
                });
        }
        if stage == WorkStage::Send
            && let Some(quote) = &self.quote
            && let Some(scope) = &quote.approved_scope
        {
            content = content.child(super::approved_quote_content(quote, scope, cx));
        }
        let mut review_blocked = None;
        if stage == WorkStage::Results {
            if !self.loading
                && self.candidates.is_empty()
                && job.is_some_and(|j| j.kind == "vocabulary" && j.request_counts.succeeded > 0)
            {
                content = content.child(super::readable_text("ai-review-empty-suggestions", localized(cx,
                    "この範囲で保存できる提案はありません。 / There are no suggestions to save for this range.")));
            }
            const PER_PAGE: usize = 4;
            let items = self
                .review
                .as_ref()
                .map_or(0, |r| r.draft.segments.len())
                .max(self.saved.len())
                .max(self.candidates.len());
            let pages = items.div_ceil(PER_PAGE).max(1);
            self.result_page = self.result_page.min(pages - 1);
            let offset = self.result_page * PER_PAGE;
            if pages > 1 {
                content = content.child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("previous-ai-results")
                                .label(localized(cx, "前へ / Previous"))
                                .disabled(self.result_page == 0)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.result_page = this.result_page.saturating_sub(1);
                                    cx.notify();
                                })),
                        )
                        .child(format!("{} / {pages}", self.result_page + 1))
                        .child(
                            Button::new("next-ai-results")
                                .label(localized(cx, "次へ / Next"))
                                .disabled(self.result_page + 1 >= pages)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.result_page += 1;
                                    cx.notify();
                                })),
                        ),
                );
            }
            for (index, result) in self.saved.iter().enumerate().skip(offset).take(PER_PAGE) {
                let ordinal = result.ordinal;
                let mut section = column().border_1().border_color(theme.border).p_3().child(
                    super::readable_text(
                        format!("ai-translation-{ordinal}-summary"),
                        locale_format!(
                            cx,
                            "保存済み翻訳 #{} · {}（原文と時刻は保持）",
                            "Saved translation #{} · {} (source text and timing stay the same)",
                            ordinal + 1,
                            if result.applied {
                                localized(cx, "適用済み / applied")
                            } else {
                                localized(cx, "未適用 / not applied")
                            }
                        ),
                    ),
                );
                for (row, text) in result.translations.iter().enumerate() {
                    let id = format!("ai-translation-{ordinal}-{row}");
                    section = section.child(
                        column()
                            .gap_0()
                            .child(super::readable_text(
                                format!("{id}-range"),
                                format!(
                                    "{}—{}",
                                    policy::timestamp(text.start_ms),
                                    policy::timestamp(text.end_ms)
                                ),
                            ))
                            .child(super::readable_text(
                                format!("{id}-source"),
                                text.source.clone(),
                            ))
                            .child(super::readable_text(
                                format!("{id}-text"),
                                text.translation.clone(),
                            )),
                    );
                }
                if let Some(reason) = &result.blocked_reason {
                    section = section.child(div().text_color(theme.danger).child(reason.clone()));
                }
                if self.saved.len() > 1 {
                    section = section.child(self.apply_translation_button(
                        index,
                        ordinal,
                        disabled || !result.can_apply,
                        cx,
                    ));
                }
                content = content.child(section);
            }
            if let Some(quote) = &self.quote {
                for (index, candidate) in self
                    .candidates
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.start_ms < quote.end_ms && c.end_ms > quote.start_ms)
                    .skip(offset)
                    .take(PER_PAGE)
                {
                    let example_saved = self
                        .saved_candidate_examples
                        .get(&candidate.id)
                        .is_some_and(|id| {
                            session.snapshot.as_ref().is_some_and(|snapshot| {
                                snapshot.cards.iter().any(|card| {
                                    card.examples.iter().any(|example| &example.id == id)
                                })
                            })
                        });
                    let receipt = self.candidate_receipt.as_ref().filter(|receipt| {
                        receipt.candidate == candidate.id
                            && session.snapshot.as_ref().is_some_and(|s| {
                                s.candidates
                                    .iter()
                                    .any(|draft| draft.draft.id == receipt.reference.id)
                            })
                    });
                    content = content.child(
                        column()
                            .p_3()
                            .border_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .text_size(px(crate::ui::style::TEXT_SUBHEADING))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(super::readable_text(
                                        format!("ai-suggestion-{}-phrase", candidate.id),
                                        candidate.term.clone(),
                                    )),
                            )
                            .child(super::readable_text(
                                format!("ai-suggestion-{}-meaning", candidate.id),
                                candidate.meaning.clone(),
                            ))
                            .child(super::readable_text(
                                format!("ai-suggestion-{}-example", candidate.id),
                                candidate.example.clone(),
                            ))
                            .child(super::readable_text(
                                format!("ai-suggestion-{}-explanation", candidate.id),
                                candidate.explanation.clone(),
                            ))
                            .when_some(candidate.translation.clone(), |row, translation| {
                                row.child(super::readable_text(
                                    format!("ai-suggestion-{}-translation", candidate.id),
                                    translation,
                                ))
                            })
                            .child(locale_format!(
                                cx,
                                "元の字幕 {}件 · {}–{}",
                                "{} source cues · {}–{}",
                                candidate.source_cue_ids.len(),
                                policy::timestamp(candidate.start_ms),
                                policy::timestamp(candidate.end_ms)
                            ))
                            .child(
                                row()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        Button::new(("save-ai-vocabulary", index))
                                            .label(if example_saved {
                                                localized(
                                                    cx,
                                                    "用例は保存済み / Example already saved",
                                                )
                                            } else if receipt.is_some() {
                                                localized(
                                                    cx,
                                                    "候補に保存済み / Saved to candidates",
                                                )
                                            } else {
                                                localized(cx, "候補に保存 / Save to candidates")
                                            })
                                            .disabled(
                                                disabled || receipt.is_some() || example_saved,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.save_candidate(index, cx)
                                            })),
                                    )
                                    .when(
                                        receipt.is_some_and(|receipt| {
                                            receipt.created
                                                && session.snapshot.as_ref().is_some_and(|s| {
                                                    s.candidates.iter().any(|d| {
                                                        d.draft.id == receipt.reference.id
                                                            && d.draft.version
                                                                == receipt.reference.version
                                                    })
                                                })
                                        }),
                                        |row| {
                                            row.child(
                                                Button::new(("undo-ai-candidate", index))
                                                    .label(localized(
                                                        cx,
                                                        "保存を取り消す / Undo save",
                                                    ))
                                                    .disabled(disabled)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.undo_candidate(cx)
                                                    })),
                                            )
                                        },
                                    ),
                            ),
                    );
                }
            }
            if let Some(review) = self.review.clone() {
                let draft = &review.draft;
                review_blocked = review.blocked_reason.clone();
                if review.skipped_refinement_ranges > 0 {
                    content = content.child(locale_format!(
                        cx,
                        "編集・置換済みの {} 区間は現在の字幕を保持しました。",
                        "Kept current subtitles in {} edited or replaced ranges.",
                        review.skipped_refinement_ranges
                    ));
                }
                content = content
                .child(div().text_size(px(crate::ui::style::TEXT_HEADING)).font_weight(gpui_kit::FontWeight::SEMIBOLD).child(localized(
                    cx,
                    "文字起こしの確認 / Transcript review",
                )))
                .child(localized(
                    cx,
                    "内容の確認と編集はこの端末で行えます。 / Review and edit these results on this device.",
                ))
                .child(locale_format!(
                    cx,
                    "{}–{} · {}件の字幕 · {}件の未確定区間",
                    "{}–{} · {} subtitles · {} pending ranges",
                    policy::timestamp(draft.start_ms),
                    policy::timestamp(draft.end_ms),
                    draft.segments.len(),
                    draft.pending_ranges.len()
                ));
                for warning in &draft.warnings {
                    let id = warning.id.clone();
                    let media = review.media_id.clone();
                    let start = warning.start_ms;
                    let end = warning.end_ms;
                    let kind_label = localized(
                        cx,
                        match warning.kind.as_str() {
                            "forced_chunk_boundary" => "休止のない分割 / Split without a pause",
                            "boundary_conflict" => "境界の競合 / Boundary conflict",
                            other => other,
                        },
                    );
                    content = content.child(
                        row()
                            .child(format!(
                                "{kind_label} · {}–{} · {}",
                                policy::timestamp(start),
                                policy::timestamp(end),
                                if warning.acknowledged {
                                    localized(cx, "区切り位置を確認済み / Boundary reviewed")
                                } else {
                                    localized(cx, "原音を聞いて確認 / listen and review")
                                }
                            ))
                            .child(
                                Button::new(format!("warning-audio-{id}"))
                                    .label(localized(cx, "原音 / Original audio"))
                                    .disabled(disabled)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.play(media.clone(), start, end, cx)
                                    })),
                            )
                            .child(
                                Button::new(format!("ack-warning-{id}"))
                                    .label(localized(
                                        cx,
                                        "区切り位置を確認済みにする / Mark boundary reviewed",
                                    ))
                                    .disabled(disabled || warning.acknowledged || review.applied)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_review(ReviewAction::Warning(id.clone()), cx)
                                    })),
                            ),
                    );
                }
                for chunk in &draft.chunks {
                    let ordinal = chunk.ordinal;
                    let version = chunk.range_version;
                    let binding = Binding {
                        job: self.job.clone(),
                        digest: draft.digest.clone(),
                        target: format!("range:{ordinal}"),
                        version,
                        start: chunk.request_start_ms,
                        end: chunk.request_end_ms,
                    };
                    let original = &chunk.original_segments;
                    let segments = chunk.segments.clone();
                    let media = review.media_id.clone();
                    let start = chunk.request_start_ms;
                    let end = chunk.request_end_ms;
                    let chunk_source = super::range_source_label(chunk.source, cx);
                    let chunk_status = localized(
                        cx,
                        match chunk.status.as_str() {
                            "received"
                                if chunk.source == surtitle_ai::TranscriptRangeSource::Manual =>
                            {
                                "手動修正を保存済み / Manual edit saved"
                            }
                            "received" => "受信済み / Received",
                            "pending" => "待機中 / Pending",
                            _ => "状態不明 / Unknown status",
                        },
                    );
                    let mut section = column()
                        .p_3()
                        .border_1()
                        .border_color(theme.border)
                        .child(locale_format!(
                            cx,
                            "音声ブロック {} · {chunk_source} · {chunk_status} · {}–{} · 版 {}",
                            "Audio block {} · {chunk_source} · {chunk_status} · {}–{} · version {}",
                            ordinal + 1,
                            policy::timestamp(start),
                            policy::timestamp(end),
                            version
                        ))
                        .child(
                            row()
                                .flex_wrap()
                                .child(
                                    Button::new(("range-audio", ordinal as usize))
                                        .label(localized(cx, "原音を再生 / Play audio"))
                                        .disabled(disabled)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.play(media.clone(), start, end, cx)
                                        })),
                                )
                                .child(
                                    Button::new(("manual-range", ordinal as usize))
                                        .label(localized(cx, "手動で修正 / Correct manually"))
                                        .disabled(
                                            disabled
                                                || review.applied
                                                || review.manual_editing_blocked_reason.is_some(),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_form(
                                                binding.clone(),
                                                segments.clone(),
                                                window,
                                                cx,
                                            )
                                        })),
                                )
                                .child(
                                    Button::new(("original-range", ordinal as usize))
                                        .label(localized(
                                            cx,
                                            "元の結果を選択 / Select original result",
                                        ))
                                        .disabled(disabled || review.applied)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.update_review(
                                                ReviewAction::Select(
                                                    ordinal,
                                                    version,
                                                    TranscriptRangeSelection::Original,
                                                ),
                                                cx,
                                            )
                                        })),
                                ),
                        );
                    for cue in original.iter().take(3) {
                        let timing = if cue.timing_precision == "cue" {
                            format!(
                                "{}–{}",
                                policy::timestamp(cue.start_ms),
                                policy::timestamp(cue.end_ms)
                            )
                        } else {
                            localized(cx, "時刻未確定 / Untimed")
                        };
                        let mut chars = cue.text.chars();
                        let mut preview = chars.by_ref().take(160).collect::<String>();
                        if chars.next().is_some() {
                            preview.push('…');
                        }
                        section = section.child(format!("{timing} · {preview}"));
                    }
                    if let Some(edit) = review
                        .range_edits
                        .iter()
                        .find(|edit| edit.ordinal == ordinal)
                    {
                        for revision in [
                            edit.latest_revision.as_ref(),
                            edit.selected_revision.as_ref(),
                        ]
                        .into_iter()
                        .flatten()
                        {
                            let id = revision.id.clone();
                            section = section.child(
                                Button::new(format!("select-manual-{}-{}", ordinal, id))
                                    .label(locale_format!(
                                        cx,
                                        "保存した手動修正を選択 · {}",
                                        "Select manual revision · {}",
                                        revision.created_at
                                    ))
                                    .disabled(disabled || review.applied)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_review(
                                            ReviewAction::Select(
                                                ordinal,
                                                version,
                                                TranscriptRangeSelection::Manual {
                                                    revision_id: id.clone(),
                                                },
                                            ),
                                            cx,
                                        )
                                    })),
                            );
                        }
                    }
                    if let Some(result) = review.results.iter().find(|r| r.ordinal == ordinal) {
                        let result_state = super::transcript_result_state_label(result.state, cx);
                        let result_reason = result
                            .reason
                            .map(|reason| super::transcript_result_reason_label(reason, cx))
                            .unwrap_or_else(|| localized(cx, "問題なし / None"));
                        let attempt_state = localized(
                            cx,
                            match result.attempt_state.as_deref() {
                                Some("settled") => "精算済み / settled",
                                Some("released") => "解放済み / released",
                                Some("rejected_429") => "利用制限 (429) / rate limited (429)",
                                Some("reserved") => "送信待ち / Awaiting dispatch",
                                Some("unknown") => "結果不明 / unknown",
                                Some(other) => other,
                                None => "未試行 / none",
                            },
                        );
                        if let Some(hash) = result.evidence_sha256.clone()
                            && result.evidence.as_ref().is_some_and(|e| e.complete)
                        {
                            section = section.child(
                                Button::new(("reparse-evidence", ordinal as usize))
                                    .self_start()
                                    .label(localized(
                                        cx,
                                        "保存応答を再解析して比較 / Reparse and compare",
                                    ))
                                    .disabled(disabled)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.update_review(
                                            ReviewAction::Reparse(ordinal, hash.clone()),
                                            cx,
                                        );
                                    })),
                            );
                        }
                        section = section
                        .child(locale_format!(
                            cx,
                            "受信結果 {result_state} · 理由 {result_reason} · 試行 {attempt_state}",
                            "Provider result {result_state} · reason {result_reason} · attempt {attempt_state}"
                        ))
                        .child(
                            Button::new(("result-evidence", ordinal as usize))
                                .label(localized(
                                    cx,
                                    if self.details.contains_key(&ordinal) {
                                        "比較・詳細を閉じる / Hide comparison and details"
                                    } else {
                                        "当初の字幕・応答の詳細 / Original rows and response details"
                                    },
                                ))
                                .disabled(disabled)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.detail(ordinal, cx)
                                })),
                        );
                    }
                    section = section.children(crate::ui::motion_controls::collapsible_reveal(
                        ("ai-review-detail", ordinal as usize),
                        self.details.get(&ordinal).map(|detail| {
                            self.comparison(ordinal, detail, disabled, cx)
                                .into_any_element()
                        }),
                        false,
                        window,
                        cx,
                    ));
                    content = content.child(section);
                }
                for conflict in &draft.conflicts {
                    let id = conflict.id.clone();
                    let binding = Binding {
                        job: self.job.clone(),
                        digest: draft.digest.clone(),
                        target: format!("boundary:{id}"),
                        version: 0,
                        start: conflict.start_ms,
                        end: conflict.end_ms,
                    };
                    let left = conflict.left_alternative.clone();
                    let resolution = match &conflict.resolution {
                        None => localized(cx, "未解決 / Unresolved"),
                        Some(BoundaryChoice::Left) => {
                            localized(cx, "前の結果を選択 / Earlier chosen")
                        }
                        Some(BoundaryChoice::Right) => {
                            localized(cx, "次の結果を選択 / Later chosen")
                        }
                        Some(BoundaryChoice::KeepBoth) => localized(cx, "両方保持 / Keep both"),
                        Some(BoundaryChoice::Manual { .. }) => localized(cx, "手動編集 / Manual"),
                    };
                    let mut section =
                        column()
                            .p_3()
                            .border_1()
                            .border_color(theme.border)
                            .child(locale_format!(
                                cx,
                                "境界 {} · {}–{} · {resolution}",
                                "Boundary {} · {}–{} · {resolution}",
                                policy::timestamp(conflict.at_ms),
                                policy::timestamp(conflict.start_ms),
                                policy::timestamp(conflict.end_ms)
                            ));
                    for (label, segments) in [
                        (
                            localized(cx, "前の結果 / Earlier result"),
                            &conflict.left_alternative,
                        ),
                        (
                            localized(cx, "次の結果 / Later result"),
                            &conflict.right_alternative,
                        ),
                    ] {
                        section = section.child(label);
                        for cue in segments {
                            section = section.child(format!(
                                "{}–{} · {}",
                                policy::timestamp(cue.start_ms),
                                policy::timestamp(cue.end_ms),
                                cue.text
                            ));
                        }
                    }
                    let mut actions = row();
                    for (kind, label) in [
                        (0, localized(cx, "前の結果 / Earlier")),
                        (1, localized(cx, "次の結果 / Later")),
                        (2, localized(cx, "両方 / Keep both")),
                    ] {
                        let id = id.clone();
                        actions = actions.child(
                            Button::new(format!("resolve-{id}-{kind}"))
                                .label(label)
                                .disabled(disabled || review.applied)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.update_review(
                                        ReviewAction::Boundary(
                                            id.clone(),
                                            match kind {
                                                0 => BoundaryChoice::Left,
                                                1 => BoundaryChoice::Right,
                                                _ => BoundaryChoice::KeepBoth,
                                            },
                                        ),
                                        cx,
                                    )
                                })),
                        );
                    }
                    let repair = id.clone();
                    section = section
                        .child(actions)
                        .child(
                            Button::new(format!("manual-boundary-{id}"))
                                .label(localized(cx, "手動で境界を整える / Edit boundary manually"))
                                .disabled(disabled || review.applied)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_form(binding.clone(), left.clone(), window, cx)
                                })),
                        )
                        .child(
                            Button::new(format!("repair-boundary-{id}"))
                                .label(localized(cx, "修復する音声を確認 / Review repair audio"))
                                .disabled(disabled || review.applied)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.update_review(ReviewAction::Repair(repair.clone()), cx)
                                })),
                        );
                    content = content.child(section);
                }
                for repair in &review.repair_alternatives {
                    let Some(conflict) =
                        draft.conflicts.iter().find(|c| c.id == repair.boundary_id)
                    else {
                        continue;
                    };
                    let binding = Binding {
                        job: self.job.clone(),
                        digest: draft.digest.clone(),
                        target: format!("boundary:{}", repair.boundary_id),
                        version: 0,
                        start: conflict.start_ms,
                        end: conflict.end_ms,
                    };
                    let segments: Vec<surtitle_ai::ReviewText> = repair
                        .draft
                        .segments
                        .iter()
                        .map(|s| surtitle_ai::ReviewText {
                            start_ms: s.start_ms,
                            end_ms: s.end_ms,
                            text: s.text.clone(),
                            reading: s.reading,
                            timing_precision: s.timing_precision.clone(),
                            word_anchors: vec![],
                        })
                        .collect();
                    content=content.child(Button::new(format!("copy-repair-{}",repair.job_id)).self_start().label(localized(cx, "受信した修復候補を手動確認用にコピー / Copy received repair into manual review")).disabled(disabled||!repair.draft.can_adopt).on_click(cx.listener(move|this,_,window,cx|this.copy_into_form(binding.clone(),policy::rows(&segments),true,window,cx))));
                }
                content = content.child(div().text_size(px(20.)).child(localized(
                    cx,
                    "全体のプレビュー / Complete subtitle preview",
                )));
                let owner = self.owner.clone();
                content = content.child(
                    column().gap_2().children(
                        draft
                            .segments
                            .iter()
                            .enumerate()
                            .skip(offset)
                            .take(PER_PAGE)
                            .map(|(index, cue)| {
                                let job = review.job_id.clone();
                                let cue_id = cue.id.clone();
                                let owner = owner.clone();
                                let status_label = localized(
                                    cx,
                                    match cue.status.as_str() {
                                        "draft" => "下書き / Draft",
                                        "confirmed" => "本文あり / Text available",
                                        "edited" => "編集済み / Edited",
                                        other => other,
                                    },
                                );
                                let precision_label =
                                    super::timing_precision_label(&cue.timing_precision, cx);
                                column()
                                    .gap_2()
                                    .border_b_1()
                                    .border_color(theme.border)
                                    .py_2()
                                    .child(
                                        column()
                                            .w_full()
                                            .child(format!(
                                                "{}–{} · {status_label} · {precision_label}",
                                                policy::timestamp(cue.start_ms),
                                                policy::timestamp(cue.end_ms)
                                            ))
                                            .child(super::readable_text(
                                                format!("ai-transcript-{}-text", cue.id),
                                                cue.text.clone(),
                                            )),
                                    )
                                    .child(
                                        Button::new(("study-received-cue", index))
                                            .label(localized(
                                                cx,
                                                "この一節から学ぶ / Study this excerpt",
                                            ))
                                            .disabled(disabled)
                                            .on_click(move |_, window, cx| {
                                                let _ = owner.update(cx, |owner, cx| {
                                                    owner.prepare_draft_study(
                                                        job.clone(),
                                                        Some(vec![cue_id.clone()]),
                                                        None,
                                                        window,
                                                        cx,
                                                    )
                                                });
                                            }),
                                    )
                            }),
                    ),
                );
            }
            if let Some(id) = &self.selected
                && let Some(form) = self.forms.get(id)
            {
                content = content.child(form.clone());
            }
        }
        let session = self.session.read(cx);
        let runtime = session.ai_runtime(&self.job).or(self.runtime.as_ref());
        if stage == WorkStage::Running
            && let Some(runtime) = runtime
        {
            content = content
                .child(div().text_size(px(20.)).child(localized(
                    cx,
                    "リアルタイム進捗・実行ログ / Live progress and runtime log",
                )))
                .when_some(
                    super::format_live_runtime_status(runtime, cx),
                    |body, status| {
                        body.child(
                            div()
                                .id("review-live-status")
                                .test_support()
                                .p_3()
                                .rounded(px(8.))
                                .bg(theme.secondary)
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .font_features(super::tabular_numbers())
                                .child(status),
                        )
                    },
                );
            if let Some(preview) = &runtime.preview {
                let (label, notice) = match preview.state.as_str() {
                    "validated" => (
                        "受信した内容 / Received content",
                        "応答の形式を確認しました。字幕やカードへの反映状況は処理結果を確認してください。 / Response format checked. See the job result for application status.",
                    ),
                    "rejected" => (
                        "利用できなかった応答 / Unusable response",
                        "このプレビューは保存・適用できません。 / This preview cannot be saved or applied.",
                    ),
                    _ if preview.phase == "thinking" => (
                        "モデルが思考中… / Model is thinking…",
                        "思考本文は非表示のまま進捗のみ追跡しています。出力が始まるとプレビューが表示されます。 / Thinking text stays private; preview appears once output streams.",
                    ),
                    _ => (
                        "生成中・未確定 / Generating · provisional",
                        "このプレビューは保存・適用できません。 / This preview cannot be saved or applied.",
                    ),
                };
                let shown_preview = super::runtime_preview_text(preview).to_owned();
                content = content.child(
                    column()
                        .p_3()
                        .gap_2()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(localized(cx, label)),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(theme.muted_foreground)
                                .child(localized(cx, notice)),
                        )
                        .when(preview.truncated, |body| {
                            body.child(localized(
                                cx,
                                "プレビューは途中までの表示です。 / This preview is truncated.",
                            ))
                        })
                        .when(!shown_preview.is_empty(), |body| {
                            body.child(
                                div()
                                    .id("review-live-preview-text")
                                    .max_h(px(220.))
                                    .overflow_y_scroll()
                                    .p_2()
                                    .rounded(px(6.))
                                    .bg(theme.background)
                                    .child(shown_preview),
                            )
                        }),
                );
            }
            let mut log_list = column()
                .id("review-runtime-log")
                .test_support()
                .p_3()
                .gap_1()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .font_features(super::tabular_numbers());
            for event in &runtime.events {
                log_list = log_list.child(
                    div()
                        .text_size(px(13.))
                        .text_color(theme.muted_foreground)
                        .child(super::format_runtime_event(event, cx)),
                );
            }
            content = content.child(super::DisclosureBox {
                id: format!("result-log-{}", self.job).into(),
                label: localized(cx, "送信ログ / Request log"),
                content: div().child(log_list),
            });
        }
        let error = self
            .error
            .clone()
            .or_else(|| self.store.error())
            .map(|error| localized(cx, error));
        let mut footer_actions = row().justify_end().flex_wrap().gap_2().child(
            Button::new("close-ai-review")
                .label(localized(cx, "閉じる / Close"))
                .on_click(cx.listener(|this, _, _, cx| {
                    let media = this.media_id().map(str::to_owned).or_else(|| {
                        let snapshot = this.session.read(cx).snapshot.as_ref()?;
                        snapshot
                            .jobs
                            .iter()
                            .find(|job| job.id == this.job)
                            .and_then(|job| job.media_id.clone())
                            .or_else(|| {
                                snapshot
                                    .prepared_requests
                                    .iter()
                                    .find(|job| job.id == this.job)
                                    .map(|job| job.media_id.clone())
                            })
                    });
                    this.session.update(cx, |session, cx| {
                        super::close_detail(session, media.as_deref(), cx)
                    });
                })),
        );
        if stage == WorkStage::Send
            && let Some(quote) = approval
        {
            footer_actions = footer_actions.child(
                Button::new("approve-reviewed-quote")
                    .primary()
                    .label(if quote.is_retry {
                        localized(cx, "有料で残りを送信 / Send remaining work (paid)")
                    } else {
                        super::paid_action(&quote.kind, quote.focus_term.as_deref(), cx)
                    })
                    .disabled(disabled || quote_blocked.is_some())
                    .on_click(cx.listener(|this, _, _, cx| this.approve(cx))),
            );
        } else if stage == WorkStage::Running && has_readable_results {
            let label = match job_kind
                .as_deref()
                .or_else(|| self.quote.as_ref().map(|q| q.kind.as_str()))
            {
                Some("translate") => "保存済みの翻訳を読む / Read saved translations",
                Some("transcribe") => "届いた字幕を読む / Read received subtitles",
                _ => "届いた提案を読む / Read received suggestions",
            };
            footer_actions = footer_actions.child(
                Button::new("review-received-results")
                    .accessibility_id("review-received-results")
                    .primary()
                    .label(localized(cx, label))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.stage = Some(WorkStage::Results);
                        cx.notify();
                    })),
            );
        } else if stage == WorkStage::Results && self.saved.len() == 1 {
            let result = &self.saved[0];
            footer_actions = footer_actions.child(
                self.apply_translation_button(0, result.ordinal, disabled || !result.can_apply, cx)
                    .primary(),
            );
        } else if stage == WorkStage::Results
            && let Some(review) = &self.review
        {
            footer_actions = footer_actions.child(
                Button::new("adopt-transcript-review")
                    .accessibility_id("adopt-transcript-review")
                    .primary()
                    .label(if review.refinement {
                        localized(
                            cx,
                            "未編集の字幕に再解析を反映 / Apply reparse to unedited subtitles",
                        )
                    } else if review.applied {
                        localized(cx, "字幕に反映済み / Applied to subtitles")
                    } else {
                        localized(cx, "字幕に反映 / Apply to subtitles")
                    })
                    .disabled(disabled || !review.can_apply)
                    .on_click(
                        cx.listener(|this, _, _, cx| this.update_review(ReviewAction::Apply, cx)),
                    ),
            );
        }
        content = content
            .when_some(quote_blocked, |body, reason| {
                body.child(div().text_color(theme.danger).child(localized(cx, reason)))
            })
            .when_some(review_blocked, |body, reason| {
                body.child(div().text_color(theme.danger).child(reason))
            })
            .when_some(error, |body, error| {
                body.child(div().text_color(theme.danger).child(error))
            });
        let footer = column()
            .flex_shrink_0()
            .px_3()
            .py_2()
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
        .child({
            let scroll = div()
                .id("ai-review-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll();
            if unapproved {
                scroll.child(header.child(actions)).child(content)
            } else {
                let (scroll, details) = if stage == WorkStage::Running {
                    (scroll.child(header).child(content), column().child(actions))
                } else {
                    (scroll.child(content), header.child(actions))
                };
                scroll.child(super::DisclosureBox {
                    id: format!("job-metadata-{}", self.job).into(),
                    label: localized(cx, "処理の詳細と操作 / Job details and actions"),
                    content: details,
                })
            }
        })
        .child(footer)
    }
}
