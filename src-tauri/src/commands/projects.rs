use std::path::PathBuf;

use crate::windows;
use tauri::Manager;

use crate::workspace;

use super::window_cwd;
/// IPC command: resolve the canonical absolute path of the invoking window's
/// launch directory — its registered cwd when it has one (a window opened via
/// `window_new` on a project), otherwise the process's working directory,
/// falling back to the home directory when that is gone or unreadable. The
/// value keys the window's workspace persistence.
#[tauri::command]
pub(crate) fn workspace_cwd(window: tauri::WebviewWindow) -> Result<String, String> {
    window_cwd(&window)
}

/// IPC command: re-scope the invoking window to another project directory.
///
/// This is what "Open Directory…" and the splash's recent-projects list use:
/// the chosen folder becomes the window's launch directory, so every session
/// started afterwards spawns there, agent worktrees are created in *that*
/// repo, the git sidebar follows it, and the workspace document is keyed by
/// it — exactly as if hiveField had been launched from a terminal in that
/// folder. The path is canonicalized (matching what `workspace_cwd` returns
/// for the main window) and must exist as a directory. Returns the canonical
/// path; the frontend reloads that directory's saved workspace.
#[tauri::command]
pub(crate) fn window_set_cwd(window: tauri::WebviewWindow, cwd: String) -> Result<String, String> {
    if cwd.trim().is_empty() {
        return Err("directory must not be empty".to_string());
    }
    let path = PathBuf::from(&cwd);
    if !path.is_dir() {
        return Err(format!("not a directory: {cwd}"));
    }
    let canonical = path.canonicalize().unwrap_or(path);
    window
        .state::<windows::WindowState>()
        .register(window.label(), canonical.clone());
    Ok(canonical.to_string_lossy().into_owned())
}

/// IPC command: read the stored layout for a launch directory (`cwd`), or
/// `null` when none has been saved.
#[tauri::command]
pub(crate) fn workspace_get(
    app: tauri::AppHandle,
    cwd: String,
) -> Result<serde_json::Value, String> {
    let store = workspace::WorkspaceStore::load(&app)?;
    Ok(store.get(&cwd))
}

/// IPC command: persist a layout for a launch directory (`cwd`); a `null`
/// layout clears that directory's saved workspace.
#[tauri::command]
pub(crate) fn workspace_set(
    app: tauri::AppHandle,
    cwd: String,
    layout: serde_json::Value,
) -> Result<(), String> {
    let store = workspace::WorkspaceStore::load(&app)?;
    store.set(&cwd, &layout)
}

/// One entry in the recent-projects list shown on the welcome/splash screen.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectInfo {
    cwd: String,
    /// Epoch ms when the project was last opened (0 when unknown).
    last_opened: u64,
    /// Whether the directory still exists on disk.
    exists: bool,
}

/// IPC command: list recent projects — directories with a saved workspace —
/// most recently opened first. Missing directories are still listed (the UI
/// greys them out) so the user can forget them.
#[tauri::command]
pub(crate) fn projects_list(app: tauri::AppHandle) -> Vec<ProjectInfo> {
    let store = match workspace::WorkspaceStore::load(&app) {
        Ok(store) => store,
        Err(_) => return Vec::new(),
    };
    let mut projects: Vec<ProjectInfo> = store
        .list()
        .into_iter()
        .map(|(cwd, doc)| ProjectInfo {
            exists: std::path::Path::new(&cwd).is_dir(),
            last_opened: workspace::last_opened(&doc),
            cwd,
        })
        .collect();
    projects.sort_by(|a, b| {
        b.last_opened
            .cmp(&a.last_opened)
            .then_with(|| a.cwd.cmp(&b.cwd))
    });
    projects
}

/// IPC command: record that a project was just opened from the splash screen
/// (updates its `lastOpened` stamp without touching the saved layout).
#[tauri::command]
pub(crate) fn project_touch(app: tauri::AppHandle, cwd: String) -> Result<(), String> {
    let store = workspace::WorkspaceStore::load(&app)?;
    store.touch(&cwd)
}

/// IPC command: open a new app window. `cwd` optionally pins the new window's
/// launch directory (its sessions default there and its workspace document is
/// keyed by it); when omitted the process working directory is used. Returns
/// the new window's label. The frontend passes the invoking window's own
/// launch directory so "New Window" opens a second window on the same project.
///
/// `start_mode` optionally requests a session the new window should open
/// right away instead of showing the splash — used when an agent is dragged
/// out of a window to open it there. The mode is handed to the new window via
/// its URL (`?start=<mode>`), which the frontend reads during init.
///
/// Async on purpose: on Windows, building a window inside a synchronous
/// command deadlocks (see [`tauri::WebviewWindowBuilder`] docs).
#[tauri::command]
pub(crate) async fn window_new(
    app: tauri::AppHandle,
    cwd: Option<String>,
    start_mode: Option<String>,
) -> Result<String, String> {
    windows::new_window(&app, cwd, start_mode)
}
/// IPC command: whether the given path exists on disk as a directory. Used by
/// the frontend to decide whether a restored session's saved worktree path is
/// still valid before reusing it.
#[tauri::command]
pub(crate) fn dir_exists(path: String) -> bool {
    std::path::Path::new(&path).is_dir()
}
