//! Local-only HTTP control API for AI coding agents.
//!
//! The server binds **127.0.0.1 only** (never `0.0.0.0`) and requires a bearer
//! token so a random local process or a malicious web page cannot drive the
//! user's shells. The token is generated on first launch and stored at
//! `<app_config_dir>/api-token` (mode 0600). `hivefield --api-info` prints the
//! URL and token for agents and scripts.
//!
//! Two kinds of endpoints exist:
//!
//! * **Native** endpoints are handled entirely in Rust — PTY input/output,
//!   settings, git, files, workspaces, notifications, windows.
//! * **UI** endpoints are forwarded to the frontend as an `api://request`
//!   event and answered through the `api_respond` command. They control the
//!   dockview panes, tabs, workspaces and broadcast state that only the
//!   webview knows about.
//!
//! Keeping the listener on loopback is deliberate: panes run the user's real
//! shell, so exposing this API on the network would be remote code execution.

use serde_json::Value;
use tauri::State;

mod bridge;
mod config;
mod helpers;
mod routes;
mod server;

#[cfg(test)]
mod tests;

pub(crate) use bridge::ApiBridge;
pub use server::{info_cli, start};

/// URL for the built-in browser console, with the token in the fragment (the
/// fragment is never sent to a server or a Referer header).
pub(crate) fn dashboard_url(app: &tauri::AppHandle) -> Result<String, String> {
    let config = config::resolve_config(app)?;
    if !config.enabled {
        return Err("the local control API is disabled (apiEnabled=false)".to_string());
    }
    Ok(format!(
        "http://127.0.0.1:{}/#token={}",
        config.port, config.token
    ))
}

/// IPC command: the dashboard URL, used by the command palette's
/// "Open web dashboard" action.
#[tauri::command]
pub fn web_dashboard_url(app: tauri::AppHandle) -> Result<String, String> {
    dashboard_url(&app)
}

/// IPC command: the frontend answers a bridged UI request.
#[tauri::command]
pub fn api_respond(
    bridge: State<'_, ApiBridge>,
    id: u64,
    ok: bool,
    data: Option<Value>,
    error: Option<String>,
) -> bool {
    bridge.respond(id, ok, data, error)
}
