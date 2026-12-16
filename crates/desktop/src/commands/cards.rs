use crate::application::AppState;
type IpcResult<T> = std::result::Result<T, String>;
pub(crate) async fn add_reviewed_example(
    state: &AppState,
    example: crate::application::ai::scenes::ReviewedExample,
) -> IpcResult<()> {
    let id = example.card.card_id.clone();
    crate::application::cards::add_reviewed_example(state.clone(), example).await?;
    state
        .changes
        .publish(crate::application::changes::ChangeDomain::Cards, Some(id));
    Ok(())
}
pub fn rate_card_with_receipt(
    state: &AppState,
    expected: surtitle_core::StudyCard,
    example_id: String,
    generation: String,
    rating: String,
) -> IpcResult<surtitle_core::ReviewReceipt> {
    let committed_changes = state.changes.clone();
    let changed_cards = Some(expected.id.clone());
    let result = crate::application::cards::rate_card_with_receipt(
        state.clone(),
        expected,
        example_id,
        generation,
        rating,
    );
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Cards,
            changed_cards.clone(),
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Review,
            changed_cards,
        );
    }
    result
}
pub fn move_card_example(
    state: &AppState,
    card: &str,
    example: &str,
    destination: &surtitle_core::CardDestination,
    generation: &str,
) -> IpcResult<()> {
    crate::application::cards::move_card_example(state, card, example, destination, generation)?;
    state
        .changes
        .publish(crate::application::changes::ChangeDomain::Cards, None);
    Ok(())
}
pub fn undo_review(
    state: &AppState,
    receipt: surtitle_core::ReviewReceipt,
) -> IpcResult<surtitle_core::StudyCard> {
    let committed_changes = state.changes.clone();
    let changed_cards = Some(receipt.card.id.clone());
    let result = crate::application::cards::undo_review(state.clone(), receipt);
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Cards,
            changed_cards.clone(),
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Review,
            changed_cards,
        );
    }
    result
}
pub fn get_card_edit_state(
    state: &AppState,
    card_id: String,
) -> IpcResult<surtitle_core::store::CardEditState> {
    crate::application::cards::get_card_edit_state(state.clone(), card_id)
}
pub fn save_card_edit(
    state: &AppState,
    request: surtitle_core::EditCard,
    expected_revision: String,
) -> IpcResult<surtitle_core::store::CardEditState> {
    let committed_changes = state.changes.clone();
    let changed_cards = None;
    let result =
        crate::application::cards::save_card_edit(state.clone(), request, expected_revision);
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Cards,
            changed_cards,
        );
    }
    result
}
pub fn suspend_card(state: &AppState, card_id: String, suspended: bool) -> IpcResult<()> {
    let committed_changes = state.changes.clone();
    let changed_cards = Some(card_id.clone());
    let result = crate::application::cards::suspend_card(state.clone(), card_id, suspended);
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Cards,
            changed_cards,
        );
    }
    result
}
pub fn delete_card(state: &AppState, card_id: String) -> IpcResult<()> {
    let committed_changes = state.changes.clone();
    let changed_cards = Some(card_id.clone());
    let result = crate::application::cards::delete_card(state.clone(), card_id);
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Cards,
            changed_cards,
        );
    }
    result
}
