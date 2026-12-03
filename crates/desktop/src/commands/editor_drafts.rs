use crate::application::AppState;
use surtitle_core::{
    EditorDraftVersion, EditorDraftView, SaveCard, SaveEditorDraft, SubtitleSegment,
};
type IpcResult<T> = std::result::Result<T, String>;

pub fn capture_candidate(
    state: &AppState,
    cues: Vec<SubtitleSegment>,
    term: Option<String>,
) -> IpcResult<surtitle_core::CaptureResult> {
    let media_id = cues.first().map(|cue| cue.media_id.clone());
    let candidate =
        crate::application::editor_drafts::capture_candidate(state, &cues, term.as_deref())?;
    state
        .changes
        .publish(crate::application::changes::ChangeDomain::Cards, media_id);
    Ok(candidate)
}

pub fn prepare_candidate_editor_draft(
    state: &AppState,
    candidate: &crate::application::ai::VocabularyCandidate,
    source_cues: Vec<SubtitleSegment>,
    expected_media_signature: String,
) -> IpcResult<surtitle_core::CaptureResult> {
    let draft = crate::application::editor_drafts::prepare_candidate_editor_draft(
        state,
        candidate,
        source_cues,
        expected_media_signature,
    )?;
    state.changes.publish(
        crate::application::changes::ChangeDomain::Cards,
        Some(candidate.media_id.clone()),
    );
    Ok(draft)
}

pub fn list_editor_drafts(state: &AppState, media_id: String) -> IpcResult<Vec<EditorDraftView>> {
    crate::application::editor_drafts::list_editor_drafts(state.clone(), media_id)
}
pub fn save_editor_draft(state: &AppState, request: SaveEditorDraft) -> IpcResult<EditorDraftView> {
    crate::application::editor_drafts::save_editor_draft(state.clone(), request)
}
pub fn delete_editor_draft(state: &AppState, reference: EditorDraftVersion) -> IpcResult<()> {
    crate::application::editor_drafts::delete_editor_draft(state.clone(), reference)?;
    state
        .changes
        .publish(crate::application::changes::ChangeDomain::Cards, None);
    Ok(())
}
pub fn rebind_editor_draft(
    state: &AppState,
    reference: EditorDraftVersion,
    source_cues: Vec<SubtitleSegment>,
) -> IpcResult<EditorDraftView> {
    crate::application::editor_drafts::rebind_editor_draft(state.clone(), reference, source_cues)
}
pub fn commit_subtitle_editor_draft(
    state: &AppState,
    reference: EditorDraftVersion,
    segment: SubtitleSegment,
) -> IpcResult<Option<String>> {
    let committed_changes = state.changes.clone();
    let changed_subtitles = None;
    let changed_media = None;
    let result = crate::application::editor_drafts::commit_subtitle_editor_draft(
        state.clone(),
        reference,
        segment,
    );
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Subtitles,
            changed_subtitles,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Media,
            changed_media,
        );
    }
    result
}
pub async fn save_phrase_editor_draft(
    state: &AppState,
    reference: EditorDraftVersion,
    request: SaveCard,
    destination: surtitle_core::CardDestination,
    operation_id: Option<String>,
) -> IpcResult<()> {
    let committed_changes = state.changes.clone();
    let changed_cards = None;
    let result = crate::application::editor_drafts::save_phrase_editor_draft(
        state.clone(),
        reference,
        request,
        destination,
        operation_id,
    )
    .await;
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Cards,
            changed_cards,
        );
    }
    result
}
