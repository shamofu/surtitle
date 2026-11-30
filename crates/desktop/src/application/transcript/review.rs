use super::*;

pub(super) fn load_draft(
    state: &AppState,
    binding: &TranscriptJob,
) -> Result<(AudioPreparationReceipt, TranscriptDraft, String)> {
    load_draft_with_source(state, binding, true)
}

pub(super) fn load_draft_with_source(
    state: &AppState,
    binding: &TranscriptJob,
    use_selected: bool,
) -> Result<(AudioPreparationReceipt, TranscriptDraft, String)> {
    let receipt = receipt_for_job(state, binding)?;
    let mut responses = Vec::new();
    let mut reparsed = Vec::new();
    for ordinal in 0..receipt.chunks.len() {
        let ordinal = ordinal as u32;
        let original = state.ai.response(&binding.job_id, ordinal)?;
        let selected = if use_selected {
            state
                .ai
                .selected_transcript_reparse(&binding.job_id, ordinal)?
        } else {
            None
        };
        let output = match selected {
            Some(output) => {
                reparsed.push(ordinal);
                Some(output)
            }
            None => original,
        };
        if let Some(output) = output {
            responses.push(ChunkResponse { ordinal, output });
        }
    }
    let base = build_transcript_draft(&receipt, &responses)?;
    let edits = range_edits(state, binding, &receipt)?;
    let versions = edits
        .iter()
        .map(|e| (e.ordinal, e.version))
        .collect::<Vec<_>>();
    let selected = edits
        .into_iter()
        .filter_map(|e| e.selected_revision)
        .collect::<Vec<_>>();
    let effective = apply_manual_transcript_ranges(&base, &reparsed, &selected, &versions, None)?;
    let base_digest = effective.digest.clone();
    let saved: Option<TranscriptDraft> =
        lock(&state.db)?.latest_transcript_draft(&binding.job_id, &binding.job_digest)?;
    let draft =
        apply_manual_transcript_ranges(&base, &reparsed, &selected, &versions, saved.as_ref())?;
    Ok((receipt, draft, base_digest))
}

/// A paused, partially published job may refine a previously successful block
/// without adopting or marking its remaining requests complete.
fn partial_refinement(
    state: &AppState,
    binding: &TranscriptJob,
    draft: &TranscriptDraft,
) -> Result<bool> {
    if !binding.progressive || draft.pending_ranges.is_empty() {
        return Ok(false);
    }
    for chunk in draft
        .chunks
        .iter()
        .filter(|chunk| chunk.source == surtitle_ai::TranscriptRangeSource::LocalReparse)
    {
        if state.ai.response(&binding.job_id, chunk.ordinal)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn view(state: &AppState, job_id: &str) -> Result<TranscriptReview> {
    let binding = load_binding(state, job_id)?;
    let (receipt, draft, _) = load_draft(state, &binding)?;
    let applied = state
        .ai
        .transcript_application_recorded(job_id, &binding.job_digest)?
        || lock(&state.db)?
            .transcript_adopted(job_id, &binding.job_digest)?
            .is_some();
    let refining = (applied || partial_refinement(state, &binding, &draft)?)
        && !binding.publication_detached
        && draft
            .chunks
            .iter()
            .any(|chunk| chunk.source == surtitle_ai::TranscriptRangeSource::LocalReparse)
        && lock(&state.db)?.can_refine_transcript(job_id, &binding.job_digest, &draft.digest)?;
    let checked = if applied || refining {
        Ok(())
    } else if binding.repair_parent.is_some() {
        Err(anyhow::anyhow!(
            "修復結果は比較用の候補です。親の境界レビューで内容と時刻を確認して選択してください。"
        ))
    } else {
        (|| {
            manual_editing_allowed(state, &binding)?;
            validate_transcript_adoption(&draft, &draft.digest)?;
            verify_source(state, &receipt, false)?;
            Ok(())
        })()
    };
    let mut repair_alternatives = Vec::new();
    for repair in job_bindings(state)?
        .into_iter()
        .filter(|b| b.repair_parent.as_ref().is_some_and(|p| p.job_id == job_id))
    {
        let (_, alternative, _) = load_draft(state, &repair)?;
        repair_alternatives.push(RepairAlternative {
            job_id: repair.job_id,
            boundary_id: repair.repair_parent.unwrap().boundary_id,
            draft: alternative,
        });
    }
    let skipped_refinement_ranges =
        lock(&state.db)?.unchanged_refinement_ranges(job_id, &draft.digest)?;
    Ok(TranscriptReview {
        job_id: job_id.into(),
        media_id: draft.media_id.clone(),
        skipped_refinement_ranges,
        draft,
        applied,
        refinement: refining,
        can_apply: (!applied || refining) && checked.is_ok(),
        blocked_reason: checked.err().map(|e| e.to_string()),
        repair_alternatives,
        results: state.ai.transcript_result_reviews(job_id)?,
        range_edits: range_edits(state, &binding, &receipt)?,
        manual_editing_blocked_reason: manual_editing_allowed(state, &binding)
            .err()
            .map(|e| e.to_string()),
    })
}
pub async fn get_transcript_review(
    state: AppState,
    job_id: String,
) -> std::result::Result<TranscriptReview, String> {
    let state = state.clone();
    state
        .runtime
        .clone()
        .spawn_blocking(move || {
            let _review = lock(&state.ai_session.transcript_review)?;
            view(&state, &job_id)
        })
        .await
        .map_err(|_| "transcript review was interrupted".to_string())?
        .map_err(err)
}

pub async fn get_transcript_result_detail(
    state: AppState,
    job_id: String,
    ordinal: u32,
) -> std::result::Result<TranscriptResultReview, String> {
    let state = state.clone();
    state
        .runtime
        .clone()
        .spawn_blocking(move || {
            let _review = lock(&state.ai_session.transcript_review)?;
            load_binding(&state, &job_id)?;
            state
                .ai
                .transcript_comparison(&job_id, ordinal)
                .map_err(anyhow::Error::from)
        })
        .await
        .map_err(|_| "Transcript evidence loading was interrupted".to_string())?
        .map_err(err)
}

pub async fn reparse_transcript_evidence(
    state: AppState,
    job_id: String,
    ordinal: u32,
    evidence_sha256: String,
) -> std::result::Result<TranscriptReview, String> {
    let state = state.clone();
    state
        .runtime
        .clone()
        .spawn_blocking(move || {
            let _review = lock(&state.ai_session.transcript_review)?;
            load_binding(&state, &job_id)?;
            state
                .ai
                .reparse_transcript_evidence(&job_id, ordinal, &evidence_sha256)?;
            view(&state, &job_id)
        })
        .await
        .map_err(|_| "Local transcript reparse was interrupted".to_string())?
        .map_err(err)
}

pub async fn select_transcript_reparse(
    state: AppState,
    job_id: String,
    ordinal: u32,
    candidate_id: String,
    draft_digest: String,
) -> std::result::Result<TranscriptReview, String> {
    let state = state.clone();
    state
        .runtime
        .clone()
        .spawn_blocking(move || {
            let _review = lock(&state.ai_session.transcript_review)?;
            let binding = load_binding(&state, &job_id)?;
            let (_, draft, _) = load_draft(&state, &binding)?;
            ensure!(
                draft.digest == draft_digest,
                "The transcript review changed; reload it before selecting a candidate"
            );
            let quote = state.ai.quote(&job_id)?;
            ensure!(
                quote.state != "approved" && quote.request_counts.in_flight == 0,
                "Pause execution and resolve unknown requests before selecting a local parse"
            );
            ensure!(
                !draft.chunks.iter().any(|c| c.ordinal == ordinal
                    && c.source == surtitle_ai::TranscriptRangeSource::Manual),
                "This block uses an authored revision. Compare the candidate in the saved result."
            );
            state
                .ai
                .select_transcript_reparse(&job_id, ordinal, &candidate_id)?;
            view(&state, &job_id)
        })
        .await
        .map_err(|_| "Local transcript selection was interrupted".to_string())?
        .map_err(err)
}
pub async fn resolve_transcript_boundary(
    state: AppState,
    job_id: String,
    draft_digest: String,
    boundary_id: String,
    choice: BoundaryChoice,
) -> std::result::Result<TranscriptReview, String> {
    let state = state.clone();
    state
        .runtime
        .clone()
        .spawn_blocking(move || {
            resolve_review(&state, &job_id, &draft_digest, &boundary_id, choice)
        })
        .await
        .map_err(|_| "boundary resolution was interrupted".to_string())?
        .map_err(err)
}
pub(super) fn resolve_review(
    state: &AppState,
    job_id: &str,
    draft_digest: &str,
    boundary_id: &str,
    choice: BoundaryChoice,
) -> Result<TranscriptReview> {
    let _review = lock(&state.ai_session.transcript_review)?;
    let binding = load_binding(state, job_id)?;
    let (_, draft, base_digest) = load_draft(state, &binding)?;
    ensure!(
        lock(&state.db)?
            .transcript_adopted(job_id, &binding.job_digest)?
            .is_none(),
        "adopted transcript decisions cannot be replaced"
    );
    let updated =
        surtitle_ai::resolve_transcript_boundary(&draft, draft_digest, boundary_id, choice)?;
    lock(&state.db)?.save_transcript_draft(job_id, &binding.job_digest, &base_digest, &updated)?;
    view(state, job_id)
}

pub async fn acknowledge_transcript_warning(
    state: AppState,
    job_id: String,
    draft_digest: String,
    warning_id: String,
) -> std::result::Result<TranscriptReview, String> {
    let state = state.clone();
    state
        .runtime
        .clone()
        .spawn_blocking(move || {
            acknowledge_review_warning(&state, &job_id, &draft_digest, &warning_id)
        })
        .await
        .map_err(|_| "Transcript review was interrupted".to_string())?
        .map_err(err)
}
pub(super) fn acknowledge_review_warning(
    state: &AppState,
    job_id: &str,
    draft_digest: &str,
    warning_id: &str,
) -> Result<TranscriptReview> {
    let _review = lock(&state.ai_session.transcript_review)?;
    let binding = load_binding(state, job_id)?;
    ensure!(
        lock(&state.db)?
            .transcript_adopted(job_id, &binding.job_digest)?
            .is_none(),
        "Adopted transcript decisions cannot be replaced"
    );
    let (_, draft, base_digest) = load_draft(state, &binding)?;
    let updated = surtitle_ai::acknowledge_transcript_warning(&draft, draft_digest, warning_id)?;
    lock(&state.db)?.save_transcript_draft(job_id, &binding.job_digest, &base_digest, &updated)?;
    view(state, job_id)
}
pub(super) fn apply_review(
    state: &AppState,
    job_id: &str,
    expected_digest: &str,
) -> Result<TranscriptReview> {
    let _review = lock(&state.ai_session.transcript_review)?;
    let binding = load_binding(state, job_id)?;
    ensure!(
        binding.repair_parent.is_none(),
        "repair results are alternatives; resolve the parent boundary explicitly"
    );
    let adopted = lock(&state.db)?.transcript_adopted(job_id, &binding.job_digest)?;
    let (receipt, draft, _) = load_draft(state, &binding)?;
    ensure!(
        draft.digest == expected_digest,
        "Transcript comparison changed. Reload the saved result."
    );
    if adopted.is_some()
        || state
            .ai
            .transcript_application_recorded(job_id, &binding.job_digest)?
        || partial_refinement(state, &binding, &draft)?
    {
        let ranges: Vec<_> = draft
            .chunks
            .iter()
            .filter(|c| c.source == surtitle_ai::TranscriptRangeSource::LocalReparse)
            .map(|c| surtitle_core::store::TranscriptPublicationRange {
                start_ms: c.request_start_ms,
                end_ms: c.request_end_ms,
            })
            .collect();
        if !ranges.is_empty() {
            ensure!(!binding.publication_detached, "This source was replaced");
            let quote = state.ai.quote(job_id)?;
            ensure!(
                quote.state != "approved" && quote.request_counts.in_flight == 0,
                "Pause the job before applying a reparse"
            );
            let identity = verify_publication_audio(state, &receipt, true)?;
            let (_, original, _) = load_draft_with_source(state, &binding, false)?;
            let mut db = lock(&state.db)?;
            let media = db.media(&draft.media_id)?;
            ensure!(
                media.path == identity.path
                    && media.learning_language == identity.language
                    && media.audio_stream_index == receipt.audio_stream_index,
                AiError::PreparationChanged
            );
            db.refine_transcript(
                job_id,
                &binding.job_digest,
                &draft.digest,
                &draft.media_id,
                &ranges,
                &automatic::generated_segments(job_id, &original),
                &automatic::generated_segments(job_id, &draft),
            )?;
            drop(db);
            crate::application::playback::refresh_current_subtitles(state, &draft.media_id)?;
        } else if let Some(previous) = adopted {
            ensure!(
                previous == expected_digest,
                "This job was adopted with a different draft"
            );
        }
        return view(state, job_id);
    }
    manual_editing_allowed(state, &binding)?;
    validate_transcript_adoption(&draft, expected_digest)?;
    let source_identity = verify_source_identity(state, &receipt, true)?;
    let mut db = lock(&state.db)?;
    let current_media = db.media(&draft.media_id)?;
    ensure!(
        current_media.path == source_identity.path
            && current_media.learning_language == source_identity.language
            && current_media.audio_stream_index == receipt.audio_stream_index,
        "media was relinked or its language changed during transcript verification"
    );
    db.begin_transcript_publication(
        job_id,
        &binding.job_digest,
        &draft.media_id,
        &draft.source_revision,
        draft.start_ms,
        draft.end_ms,
    )?;
    db.activate_transcript_publication(job_id, &binding.job_digest)?;
    let received = draft
        .chunks
        .iter()
        .map(|chunk| surtitle_core::store::TranscriptPublicationRange {
            start_ms: chunk.core_start_ms,
            end_ms: chunk.core_end_ms,
        })
        .collect::<Vec<_>>();
    db.publish_transcript_progress(
        job_id,
        &binding.job_digest,
        &received,
        &automatic::generated_segments(job_id, &draft),
        &automatic::issue_records(job_id, &draft),
    )?;
    db.record_published_transcript_adoption(job_id, &binding.job_digest, &draft.digest)?;
    drop(db);
    crate::application::playback::refresh_current_subtitles(state, &draft.media_id)?;
    state.ai.clear_job_issue(job_id)?;
    view(state, job_id)
}
pub async fn apply_transcript_review(
    state: AppState,
    job_id: String,
    draft_digest: String,
) -> std::result::Result<TranscriptReview, String> {
    let state = state.clone();
    state
        .runtime
        .clone()
        .spawn_blocking(move || apply_review(&state, &job_id, &draft_digest))
        .await
        .map_err(|_| "transcript adoption was interrupted".to_string())?
        .map_err(err)
}
