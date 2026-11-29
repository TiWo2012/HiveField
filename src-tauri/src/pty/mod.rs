//! PTY backend for the hiveField Terminal.
//!
//! This module is responsible for the RUST side of the terminal:
//!
//! 1. Spawning a real shell (e.g. `$SHELL`, `bash`, `pwsh`) inside a
//!    pseudo-terminal using the `portable-pty` crate.
//! 2. Reading the shell's output and forwarding it to the frontend as
//!    `pty://output` events carrying UTF-8 strings. All sessions feed one
//!    [`OutputHub`], which emits at most one event per window per animation
//!    frame and applies backpressure: output is held back until the frontend
//!    confirms (acks) that xterm parsed what was already sent. Without the
//!    frame cap a flooding shell produced thousands of JS evaluations per
//!    second, and the cost multiplied with every open pane.
//! 3. Writing user input received from the frontend into the PTY.
//! 4. Resizing the PTY when the xterm.js viewport changes.
//! 5. Emitting a `pty://exit` event (with the exit code) when the shell dies.
//!
//! # IPC contract (must match the frontend exactly)
//!
//! * Events emitted to the frontend:
//!   - `pty://output` payload: `{ outputs: [{ sessionId, data, sent }] }`
//!     (one frame's worth of output, possibly for several sessions; `sent` is
//!     the cumulative byte count to ack once the chunk has been parsed)
//!   - `pty://exit`   payload: `{ sessionId: u64, code: i32 }`
//! * Commands invoked by the frontend (registered in `lib.rs`):
//!   - `pty_spawn`  () -> sessionId: u64
//!   - `pty_write`  (sessionId: u64, data: String)
//!   - `pty_resize` (sessionId: u64, cols: u16, rows: u16)
//!   - `pty_kill`   (sessionId: u64)
//!   - `pty_ack`    (acks: [{ sessionId: u64, sent: u64 }])
//!
//! # Unicode
//!
//! Shell output is raw bytes. Byte chunks can split a multi-byte UTF-8
//! sequence across reads, so decoding each chunk independently with
//! `String::from_utf8_lossy` would corrupt characters (mojibake). Use an
//! incremental decoder that buffers incomplete trailing bytes and only emits
//! complete characters (see [`Utf8StreamDecoder`]).
//!
//! * The spawned shell is given a UTF-8 locale (`LC_ALL`/`LC_CTYPE`/`LANG` set
//!   to `C.UTF-8`) when none is configured, so it emits full Unicode (emoji,
//!   CJK, Nerd Font codepoints, etc.).
use std::time::Duration;

/// Initial PTY size until the frontend's first resize lands.
pub(crate) const INITIAL_PTY_ROWS: u16 = 30;
pub(crate) const INITIAL_PTY_COLS: u16 = 120;

/// Size of each raw read from the PTY master. A larger buffer means fewer
/// read syscalls for a flooding shell; it does not add latency, because `read`
/// returns as soon as any data is available.
pub(crate) const READ_BUF_SIZE: usize = 64 * 1024;

/// How often the shared output hub flushes. Roughly one frame at 120 Hz: low
/// enough to feel instant, and it caps the IPC event rate at one per window
/// per frame no matter how many panes are streaming.
pub(crate) const OUTPUT_FRAME_INTERVAL: Duration = Duration::from_millis(8);

/// Upper bound on the output one session contributes to a single frame. Leftover
/// data waits for the next frame; this keeps one flooding pane from building
/// an unbounded JS payload.
pub(crate) const OUTPUT_FRAME_MAX_BYTES: usize = 128 * 1024;

/// Unacknowledged output (bytes sent to the frontend but not yet parsed by
/// xterm) above which a session's reader blocks. Bounds how far the terminal
/// can fall behind, keeping input latency flat.
pub(crate) const OUTPUT_HIGH_WATER: u64 = 1024 * 1024;

/// Buffered-but-unemitted output above which a session's reader blocks. Keeps
/// a shell that produces faster than the frame cadence from growing memory
/// without bound.
pub(crate) const OUTPUT_PENDING_MAX: usize = 1024 * 1024;

/// Longest a reader waits for room before proceeding anyway. A wedged (or
/// fully throttled, e.g. minimized) webview must slow the shell down rather
/// than deadlock it: this bounds the wait while still letting a background
/// window's acks — which may arrive only once a second — make progress.
pub(crate) const OUTPUT_WAIT_TIMEOUT: Duration = Duration::from_millis(250);

/// How long after spawn the agent auto-run command is typed into the shell.
pub(crate) const AUTORUN_DELAY_MS: u64 = 500;

/// Get (creating on first use) the app-wide output hub, starting its dispatcher
/// thread. All windows share one hub; events are still routed per window.
mod decoder;
mod log;
mod output;
mod session;
mod spawn;

#[cfg(test)]
mod tests;

pub use log::{OutputChunk, OutputLog, SessionInfo};
pub(crate) use output::OutputHub;
pub use output::{ack, OutputAck};
pub use session::{kill, kill_window_sessions, output_log, resize, sessions_info, write};
pub use spawn::{editor_command, spawn, PtySession, SpawnParams};
