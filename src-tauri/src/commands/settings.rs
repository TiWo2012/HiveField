use crate::settings;
/// IPC command: read all stored settings as a JSON object ({} if none yet).
#[tauri::command]
pub(crate) fn settings_get(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    let store = settings::SettingsStore::load(&app)?;
    Ok(store.read())
}

/// IPC command: persist the full settings object (opaque JSON blob).
#[tauri::command]
pub(crate) fn settings_set(
    app: tauri::AppHandle,
    settings: serde_json::Value,
) -> Result<(), String> {
    let store = settings::SettingsStore::load(&app)?;
    store.write(&settings)
}
