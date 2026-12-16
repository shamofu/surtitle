//! Typed desktop facades; application services own all business logic.
use crate::application::AppState;

pub async fn list_vertex_models(
    state: &AppState,
    location: Option<String>,
) -> std::result::Result<Vec<surtitle_ai::DiscoveredModel>, String> {
    crate::application::models::list_vertex_models(state.clone(), location).await
}

type IpcResult<T> = std::result::Result<T, String>;
#[cfg(test)]
pub fn update_settings(state: &AppState, settings: surtitle_core::AppSettings) -> IpcResult<()> {
    let committed_changes = state.changes.clone();
    let changed_settings = None;
    let changed_jobs = None;
    let result = crate::application::models::update_settings(state.clone(), settings);
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Settings,
            changed_settings,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Jobs,
            changed_jobs,
        );
    }
    result
}
pub fn get_settings_state(
    state: &AppState,
) -> IpcResult<crate::application::models::SettingsState> {
    crate::application::models::get_settings_state(state.clone())
}
pub fn update_settings_patch(
    state: &AppState,
    expected_revision: String,
    patch: crate::application::models::SettingsPatch,
) -> IpcResult<crate::application::models::SettingsState> {
    let committed_changes = state.changes.clone();
    let changed_settings = None;
    let changed_jobs = None;
    let result =
        crate::application::models::update_settings_patch(state.clone(), expected_revision, patch);
    if result.is_ok() {
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Settings,
            changed_settings,
        );
        committed_changes.publish(
            crate::application::changes::ChangeDomain::Jobs,
            changed_jobs,
        );
    }
    result
}
