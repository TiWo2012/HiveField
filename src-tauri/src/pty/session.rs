use std::io::{self, Write};
use std::sync::Arc;

use portable_pty::PtySize;
use tauri::Runtime;

use crate::{PtyState, Unpoisoned};

use super::log::{OutputLog, SessionInfo};
use super::tmux;

/// Send input from the frontend into the session's PTY.
pub fn write<R: Runtime>(state: &PtyState<R>, session_id: u64, data: &str) -> io::Result<()> {
    let mut guard = state.sessions.lock_unpoisoned();
    let session = guard.get_mut(&session_id).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("no pty session with id {session_id}"),
        )
    })?;
    session.writer.write_all(data.as_bytes())?;
    session.writer.flush()?;
    session.hub.mark_ready(session_id);
    Ok(())
}

/// Resize the session's PTY to match the frontend terminal viewport.
pub fn resize<R: Runtime>(
    state: &PtyState<R>,
    session_id: u64,
    cols: u16,
    rows: u16,
) -> io::Result<()> {
    let mut guard = state.sessions.lock_unpoisoned();
    let session = guard.get_mut(&session_id).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("no pty session with id {session_id}"),
        )
    })?;
    session
        .master
        .resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(io::Error::other)?;
    session.hub.mark_ready(session_id);
    Ok(())
}
/// Metadata for every live PTY session (sorted by id).
pub fn sessions_info<R: Runtime>(state: &PtyState<R>) -> Vec<SessionInfo> {
    let guard = state.sessions.lock_unpoisoned();
    let mut out: Vec<SessionInfo> = guard.iter().map(|(id, s)| s.info(*id)).collect();
    out.sort_by_key(|s| s.id);
    out
}

/// Clone the output log of a session, or `NotFound` when it is gone.
pub fn output_log<R: Runtime>(state: &PtyState<R>, session_id: u64) -> io::Result<Arc<OutputLog>> {
    let guard = state.sessions.lock_unpoisoned();
    guard
        .get(&session_id)
        .map(|s| s.output.clone())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("no pty session with id {session_id}"),
            )
        })
}

/// Kill the session's shell process and remove the session. Idempotent: a
/// session that is already gone (or was never created) is not an error.
pub fn kill<R: Runtime>(state: &PtyState<R>, session_id: u64) -> io::Result<()> {
    // Drop buffered output first: the user closed the pane, so nothing queued
    // for it should still be delivered.
    let hub = state.hub.lock_unpoisoned().clone();
    if let Some(hub) = hub {
        hub.remove(session_id);
    }
    let mut guard = state.sessions.lock_unpoisoned();
    if let Some(mut session) = guard.remove(&session_id) {
        let _ = session.child.kill();
        // A persistent session is a tmux client: closing the pane really
        // closes it, so kill the backing session too (the agent included).
        if let Some(name) = session.tmux_name.take() {
            tmux::kill_session(&name);
        }
    }
    Ok(())
}

/// Remove the session and kill only its local process, leaving a backing tmux
/// session running. Used when a window is destroyed: the shell/agent should
/// keep running in the background (that is the point of persistent sessions),
/// and a later launch re-attaches to it.
pub fn detach<R: Runtime>(state: &PtyState<R>, session_id: u64) {
    let hub = state.hub.lock_unpoisoned().clone();
    if let Some(hub) = hub {
        hub.remove(session_id);
    }
    let mut guard = state.sessions.lock_unpoisoned();
    if let Some(mut session) = guard.remove(&session_id) {
        let _ = session.child.kill();
    }
}

/// Tear down every session spawned by the window with the given label. Called
/// when a window is destroyed.
///
/// Plain sessions are killed (closing a terminal window ends its shells, like
/// any terminal emulator). Persistent sessions are only *detached*: the tmux
/// client goes away but the shell/agent keeps running so it can be re-attached
/// on the next launch.
pub fn kill_window_sessions<R: Runtime>(state: &PtyState<R>, window_label: &str) {
    // Collect (id, persistent) under the lock, then act outside it.
    let ids: Vec<(u64, bool)> = {
        let guard = state.sessions.lock_unpoisoned();
        guard
            .iter()
            .filter(|(_, s)| s.window_label.as_deref() == Some(window_label))
            .map(|(id, s)| (*id, s.tmux_name.is_some()))
            .collect()
    };
    for (id, persistent) in ids {
        if persistent {
            detach(state, id);
        } else {
            let _ = kill(state, id);
        }
    }
}
