use std::sync::atomic::Ordering;

use tauri::{Manager, State};

use crate::{pty, windows, PtyState};
/// IPC command: spawn a new PTY shell session, returns its session id.
///
/// `mode` controls what the session auto-runs. `"raw"` runs a plain shell;
/// any other value is treated as a coding-agent id and auto-runs `<mode>` as
/// the command (codex, copilot, claude, ...). `autorun` optionally pins the
/// exact command: a built-in whose CLI binary differs from its mode id (e.g.
/// mode `cursor` -> `cursor-agent`), a user-configured custom agent's full
/// command line, or the Editor agent's resolved `$EDITOR` command. It is
/// supplied by the frontend agent registry. Default mode (when omitted) is
/// `"opencode"`.
///
/// `cwd` optionally pins the directory the shell starts in (e.g. a git
/// worktree path). When omitted the shell starts in the invoking window's
/// launch directory (see [`window_cwd`]), which is the directory the app was
/// launched from for the main window.
// Tauri maps each JS `invoke` argument to a separate function parameter, so
// this command's flat signature grows with the spawn options. Keep it flat to
// preserve the existing frontend contract rather than nesting a payload.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) fn pty_spawn(
    window: tauri::WebviewWindow,
    state: State<'_, PtyState>,
    mode: Option<String>,
    cwd: Option<String>,
    autorun: Option<String>,
    cols: Option<u16>,
    rows: Option<u16>,
    environment: Option<crate::environment::EnvironmentSpec>,
    persistent: Option<bool>,
    session_key: Option<String>,
) -> Result<u64, String> {
    let session_id = state.next_id.fetch_add(1, Ordering::Relaxed);
    let mode = mode.unwrap_or_else(|| "opencode".to_string());
    // Default the start directory to the window's own launch directory so a
    // project window's sessions land in the project, not the process cwd.
    let cwd = cwd
        .map(std::path::PathBuf::from)
        .or_else(|| windows::window_cwd(&window));
    let window_label = window.label().to_string();
    pty::spawn(
        window.app_handle(),
        session_id,
        pty::SpawnParams {
            mode,
            start_dir: cwd,
            autorun_override: autorun,
            cols,
            rows,
            window_label: Some(window_label),
            environment,
            persistent: persistent.unwrap_or(false),
            session_key,
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(session_id)
}

/// Status of the optional tmux backend for persistent sessions.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TmuxStatus {
    /// Whether tmux is installed/runnable on this machine.
    available: bool,
    /// `tmux -V` output when available.
    version: Option<String>,
}

/// IPC command: report whether tmux is available (Settings shows a hint when
/// persistence is enabled without it).
#[tauri::command]
pub(crate) fn tmux_status() -> TmuxStatus {
    let version = pty::tmux::version();
    TmuxStatus {
        available: version.is_some(),
        version,
    }
}

/// IPC command: list every hiveField-owned tmux session (attached to a pane or
/// running detached in the background), so the palette can re-attach orphans.
#[tauri::command]
pub(crate) fn tmux_sessions() -> Vec<pty::tmux::TmuxSession> {
    pty::tmux::list_sessions()
}

/// IPC command: kill a persistent session by its frontend key, including every
/// process running in it.
#[tauri::command]
pub(crate) fn tmux_kill(key: String) -> Result<(), String> {
    let name =
        pty::tmux::session_name(&key).ok_or_else(|| format!("invalid session key {key:?}"))?;
    pty::tmux::kill_session(&name);
    Ok(())
}

/// IPC command: send input (keystrokes) from the frontend to a session's PTY.
#[tauri::command]
pub(crate) fn pty_write(
    state: State<'_, PtyState>,
    session_id: u64,
    data: String,
) -> Result<(), String> {
    pty::write(&state, session_id, &data).map_err(|e| e.to_string())
}

/// IPC command: resize a session's PTY to match the frontend terminal viewport.
#[tauri::command]
pub(crate) fn pty_resize(
    state: State<'_, PtyState>,
    session_id: u64,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    pty::resize(&state, session_id, cols, rows).map_err(|e| e.to_string())
}

/// IPC command: kill a PTY session by id.
#[tauri::command]
pub(crate) fn pty_kill(state: State<'_, PtyState>, session_id: u64) -> Result<(), String> {
    pty::kill(&state, session_id).map_err(|e| e.to_string())
}

/// IPC command: acknowledge that the frontend parsed output up to each
/// session's cumulative byte count. This releases the backend's flow-control
/// throttle, so xterm never builds an unbounded queue behind a flooding pane.
#[tauri::command]
pub(crate) fn pty_ack(state: State<'_, PtyState>, acks: Vec<pty::OutputAck>) {
    pty::ack(&state, &acks);
}

/// IPC command: resolve the command the built-in "Editor" agent auto-runs
/// (honors `$EDITOR` with a per-platform fallback; see `pty::editor_command`).
#[tauri::command]
pub(crate) fn editor_command() -> String {
    pty::editor_command()
}
