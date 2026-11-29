use std::io::{self, Write};
use std::sync::Arc;

use portable_pty::PtySize;
use tauri::Runtime;

use crate::{PtyState, Unpoisoned};

use super::log::{OutputLog, SessionInfo};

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
    }
    Ok(())
}

/// Kill every session spawned by the window with the given label. Called when
/// a window is destroyed so its shells do not keep running orphaned in the
/// background (closing a terminal window ends its sessions, like any terminal
/// emulator).
pub fn kill_window_sessions<R: Runtime>(state: &PtyState<R>, window_label: &str) {
    // Collect ids under the lock, then kill outside it (kill takes the lock).
    let ids: Vec<u64> = {
        let guard = state.sessions.lock_unpoisoned();
        guard
            .iter()
            .filter(|(_, s)| s.window_label.as_deref() == Some(window_label))
            .map(|(id, _)| *id)
            .collect()
    };
    for id in ids {
        let _ = kill(state, id);
    }
}
