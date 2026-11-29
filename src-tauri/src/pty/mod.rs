//! PTY backend for the hiveField Terminal.
//!
//! This module is responsible for the RUST side of the terminal:
//!
//! 1. Spawning a real shell (e.g. `$SHELL`, `bash`, `pwsh`) inside a
//!    pseudo-terminal using the `portable-pty` crate.
//! 2. Reading the shell's output and forwarding it to the frontend as
//!    `pty://output` events carrying UTF-8 strings. Reads are coalesced into
//!    short batches before emission: each event evaluates a JS snippet in the
//!    webview, so one event per read saturated the UI when several terminals
//!    were flooding output at once (see [`OutputSink`]).
//! 3. Writing user input received from the frontend into the PTY.
//! 4. Resizing the PTY when the xterm.js viewport changes.
//! 5. Emitting a `pty://exit` event (with the exit code) when the shell dies.
//!
//! # IPC contract (must match the frontend exactly)
//!
//! * Events emitted to the frontend:
//!   - `pty://output` payload: `{ sessionId: u64, data: String }`
//!   - `pty://exit`   payload: `{ sessionId: u64, code: i32 }`
//! * Commands invoked by the frontend (registered in `lib.rs`):
//!   - `pty_spawn`  () -> sessionId: u64
//!   - `pty_write`  (sessionId: u64, data: String)
//!   - `pty_resize` (sessionId: u64, cols: u16, rows: u16)
//!   - `pty_kill`   (sessionId: u64)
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
/// read syscalls and fewer channel sends for a flooding shell; it does not add
/// latency, because `read` returns as soon as any data is available.
pub(crate) const READ_BUF_SIZE: usize = 64 * 1024;

/// How long the emitter collects output before sending a batch. Roughly one
/// frame at 144 Hz: low enough to feel instant, high enough to collapse a
/// burst of PTY reads into a single `pty://output` event.
pub(crate) const OUTPUT_COALESCE_WINDOW: Duration = Duration::from_millis(6);

/// Upper bound on a single coalesced batch. Caps the JS payload size and the
/// time output is held back when a shell produces data faster than the
/// coalescing window can absorb it.
pub(crate) const OUTPUT_COALESCE_MAX_BYTES: usize = 64 * 1024;

/// How long after spawn the agent auto-run command is typed into the shell.
pub(crate) const AUTORUN_DELAY_MS: u64 = 500;

mod decoder;
mod output;
mod session;
mod spawn;

#[cfg(test)]
mod tests;

pub use session::{kill, kill_window_sessions, resize, write};
pub use spawn::{editor_command, spawn, PtySession, SpawnParams};
