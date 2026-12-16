use super::*;
use surtitle_core::SaveCard;
type IpcResult<T> = std::result::Result<T, String>;
pub(crate) async fn add_reviewed_example(
    state: AppState,
    example: super::ai::scenes::ReviewedExample,
) -> IpcResult<()> {
    let request = example.request(&state).map_err(err)?;
    let destination = surtitle_core::CardDestination::Existing(example.card.card_id.clone());
    save_card_with_audio(state, request, None, destination, None, Some(example)).await
}

pub async fn save_card_with_editor_draft(
    state: AppState,
    request: SaveCard,
    draft: Option<surtitle_core::EditorDraftVersion>,
    destination: surtitle_core::CardDestination,
    operation_id: Option<String>,
) -> IpcResult<()> {
    save_card_with_audio(state, request, draft, destination, operation_id, None).await
}

async fn save_card_with_audio(
    state: AppState,
    request: SaveCard,
    draft: Option<surtitle_core::EditorDraftVersion>,
    destination: surtitle_core::CardDestination,
    operation_id: Option<String>,
    example: Option<super::ai::scenes::ReviewedExample>,
) -> IpcResult<()> {
    async {
        let stream = crate::application::media_tools::ensure_audio_stream_with_context(
            &state,
            &request.media_id,
            &surtitle_tools::CancellationToken::new(),
            operation_id.as_deref(),
        )
        .await?;
        let source = lock(&state.db)?.card_source_snapshot(&request)?;
        let media = source.media();
        let selected_range = source.range();
        let mut segment = source.cues()[0].clone();
        segment.start_ms = selected_range.start_ms;
        segment.end_ms = selected_range.end_ms;
        let clip_range = surtitle_core::replay_range(
            segment.start_ms,
            segment.end_ms,
            media.duration_ms,
            state.settings()?.replay_context_ms,
        )?;
        // FFmpeg is a first-use dependency. Failure leaves no partially saved card.
        let audio = crate::application::media_tools::extract_card_audio(
            &state,
            media,
            &segment,
            clip_range,
            operation_id.as_deref(),
        )
        .await?;
        audio
            .commit_with(|path| {
                let db = lock(&state.db)?;
                if let Some(example) = &example {
                    example.verify(&db, Some(stream))?;
                }
                let saved = db.promote_card_with_source_snapshot(
                    &request,
                    &source,
                    Some(path.to_string_lossy().into_owned()),
                    Some(clip_range),
                    draft.as_ref(),
                    &destination,
                )?;
                // The store returns after tx.commit(). Keep this marker inside
                // the store lock so a fresh GUI snapshot cannot overtake it.
                #[cfg(feature = "e2e-test")]
                if draft.is_some() {
                    crate::candidate_timeline::CandidateEvent::CardCommitReturned.record();
                }
                Ok(saved)
            })
            .map(|_| ())
    }
    .await
    .map_err(err)
}
pub fn rate_card_with_receipt(
    state: AppState,
    expected: surtitle_core::StudyCard,
    example_id: String,
    generation: String,
    rating: String,
) -> IpcResult<surtitle_core::ReviewReceipt> {
    (|| {
        let retention = state.settings()?.retention;
        lock(&state.db)?.rate_card_example_with_receipt(
            &expected,
            &example_id,
            &generation,
            &rating,
            retention,
            time::OffsetDateTime::now_utc(),
        )
    })()
    .map_err(err)
}
pub fn move_card_example(
    state: &AppState,
    card: &str,
    example: &str,
    destination: &surtitle_core::CardDestination,
    generation: &str,
) -> IpcResult<()> {
    lock(&state.db)
        .and_then(|db| {
            db.move_card_example(card, example, destination, generation)
                .map(|_| ())
        })
        .map_err(err)
}
pub fn undo_review(
    state: AppState,
    receipt: surtitle_core::ReviewReceipt,
) -> IpcResult<surtitle_core::StudyCard> {
    lock(&state.db)
        .and_then(|mut db| db.undo_review(&receipt))
        .map_err(err)
}
pub fn get_card_edit_state(
    state: AppState,
    card_id: String,
) -> IpcResult<surtitle_core::store::CardEditState> {
    lock(&state.db)
        .and_then(|db| db.card_edit_state(&card_id))
        .map_err(err)
}
pub fn save_card_edit(
    state: AppState,
    request: surtitle_core::EditCard,
    expected_revision: String,
) -> IpcResult<surtitle_core::store::CardEditState> {
    lock(&state.db)
        .and_then(|mut db| db.edit_card_checked(&request, &expected_revision))
        .map_err(err)
}
pub fn suspend_card(state: AppState, card_id: String, suspended: bool) -> IpcResult<()> {
    lock(&state.db)
        .and_then(|db| db.suspend_card(&card_id, suspended))
        .map_err(err)
}
pub fn delete_card(state: AppState, card_id: String) -> IpcResult<()> {
    // Removing a card never mutates another card's preserved clip. Orphan clip
    // reclamation is deliberately separate from deleting learning records.
    lock(&state.db)
        .and_then(|db| db.delete_card(&card_id).map(|_| ()))
        .map_err(err)
}
