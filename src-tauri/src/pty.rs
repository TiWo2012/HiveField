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

use crate::{PtyState, Unpoisoned};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use tauri::{AppHandle, Emitter, Manager, Runtime};

/// Maximum number of output bytes retained per session for the local HTTP API
/// (`GET /v1/sessions/:id/output`). Old bytes are dropped from the front, so a
/// long-running agent cannot grow the buffer without bound.
const OUTPUT_LOG_MAX_BYTES: usize = 2 * 1024 * 1024;

/// A bounded, append-only log of a session's raw output bytes.
///
/// The terminal scrollback is capped by xterm.js and owned by the webview; the
/// HTTP API needs a backend copy so an agent driving the app can read what a
/// pane printed even when nobody is watching. Each byte has an absolute
/// offset; readers can poll incrementally with `since`.
pub struct OutputLog {
    inner: Mutex<OutputLogInner>,
}

struct OutputLogInner {
    data: VecDeque<u8>,
    /// Absolute offset of `data[0]` (bytes dropped from the front are counted).
    start: u64,
}

/// A slice read from an [`OutputLog`].
pub struct OutputChunk {
    /// Absolute offset of the first returned byte.
    pub start: u64,
    /// Offset the next read should pass as `since`.
    pub next: u64,
    /// Whether bytes before `start` were dropped (the reader fell behind).
    pub truncated: bool,
    pub data: String,
}

impl Default for OutputLog {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputLog {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(OutputLogInner {
                data: VecDeque::new(),
                start: 0,
            }),
        }
    }

    /// Append decoded output, evicting the oldest bytes past the cap.
    pub fn append(&self, text: &str) {
        let bytes = text.as_bytes();
        let mut inner = self.inner.lock_unpoisoned();
        inner.data.extend(bytes.iter().copied());
        let excess = inner.data.len().saturating_sub(OUTPUT_LOG_MAX_BYTES);
        if excess > 0 {
            inner.data.drain(..excess);
            inner.start += excess as u64;
        }
    }

    /// Absolute offset one past the last byte written.
    pub fn end(&self) -> u64 {
        let inner = self.inner.lock_unpoisoned();
        inner.start + inner.data.len() as u64
    }

    /// Read from `since` (defaults to the beginning) up to `limit` bytes.
    ///
    /// The returned string always ends on a UTF-8 character boundary, so a
    /// caller polling a live stream never receives half a codepoint.
    pub fn read(&self, since: Option<u64>, limit: Option<usize>) -> OutputChunk {
        let inner = self.inner.lock_unpoisoned();
        let end = inner.start + inner.data.len() as u64;
        let requested = since.unwrap_or(inner.start);
        let truncated = requested < inner.start;
        let from = requested.max(inner.start);
        if from >= end {
            // Nothing new (or a caller-supplied offset past the end): never
            // underflow, just report the current end as the next offset.
            return OutputChunk {
                start: end,
                next: end,
                truncated,
                data: String::new(),
            };
        }
        let available = (end - from) as usize;
        let take = limit.unwrap_or(available).min(available);
        let start_idx = (from - inner.start) as usize;
        let mut slice: Vec<u8> = inner
            .data
            .iter()
            .skip(start_idx)
            .take(take)
            .copied()
            .collect();
        // Trim a partial trailing UTF-8 sequence unless we reached the end.
        if take < available {
            while !slice.is_empty() && std::str::from_utf8(&slice).is_err() {
                slice.pop();
            }
        }
        let next = from + slice.len() as u64;
        OutputChunk {
            start: from,
            next,
            truncated,
            data: String::from_utf8_lossy(&slice).into_owned(),
        }
    }
}

/// Public description of a live PTY session (used by the local HTTP API).
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: u64,
    pub mode: String,
    pub cwd: Option<String>,
    pub window: Option<String>,
    pub started_at_ms: u64,
}

/// A live PTY session: the master end of the pseudo-terminal plus the shell
/// child process and a handle used to emit events to the frontend.
pub struct PtySession<R: tauri::Runtime = tauri::Wry> {
    /// The window that spawned this session (its label), so closing that
    /// window can tear the session down. `None` for sessions from before
    /// multi-window support (should not happen at runtime).
    window_label: Option<String>,
    /// The session type the PTY was spawned as (agent id or `"raw"`).
    mode: String,
    /// Directory the shell was started in, when it differed from the default.
    start_dir: Option<PathBuf>,
    /// Wall-clock spawn time (epoch ms), for `GET /v1/sessions`.
    started_at_ms: u64,
    /// Bounded copy of everything the session printed, for the HTTP API.
    output: Arc<OutputLog>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    /// The process-wide output hub this session feeds.
    hub: Arc<OutputHub<R>>,
}

impl<R: Runtime> PtySession<R> {
    /// Metadata for `GET /v1/sessions`.
    pub fn info(&self, id: u64) -> SessionInfo {
        SessionInfo {
            id,
            mode: self.mode.clone(),
            cwd: self
                .start_dir
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            window: self.window_label.clone(),
            started_at_ms: self.started_at_ms,
        }
    }

    /// The session's bounded output log.
    pub fn output(&self) -> &Arc<OutputLog> {
        &self.output
    }
}

/// Per-session state in the [`OutputHub`].
struct SessionOutput {
    /// The window that owns this session (never broadcast), if known.
    window_label: Option<String>,
    /// Bounded transcript shared with the HTTP API.
    output: Arc<OutputLog>,
    /// Set once the frontend has contacted the backend for this session (first
    /// write/resize). Until then, output is buffered so the initial prompt is
    /// not lost while the webview is still registering its event listeners.
    ready: bool,
    /// Decoded output not emitted yet.
    pending: String,
    /// Cumulative bytes handed to the frontend for this session.
    sent: u64,
    /// Cumulative bytes the frontend has confirmed xterm parsed.
    acked: u64,
}

impl SessionOutput {
    /// Bytes sent to the frontend but not parsed yet.
    fn outstanding(&self) -> u64 {
        self.sent.saturating_sub(self.acked)
    }
}

/// Process-wide output buffering and delivery for every PTY session.
///
/// The reader threads push decoded chunks here; one dispatcher thread emits at
/// most one `pty://output` event per window per [`OUTPUT_FRAME_INTERVAL`],
/// carrying the output of every session owned by that window. Each emitted
/// event evaluates a JS snippet in the webview, so the old one-event-per-read
/// scheme produced thousands of evaluations per second per flooding shell —
/// and the cost multiplied with every open pane. A fixed frame cadence keeps
/// the IPC cost constant no matter how many panes stream at once.
///
/// This is also the *single* output-buffering point in the app until the
/// frontend is ready. The frontend registers its session entry *before* its
/// first contact (the first `pty_resize` only fires after the session is
/// registered), so every event is delivered to a terminal that already exists —
/// the frontend must never re-buffer output on its side, or it would
/// re-order/drop it across session handoffs.
///
/// # Flow control
///
/// Delivering output faster than xterm can parse it is what makes the UI lag:
/// the webview's queue grows without bound and every interaction waits behind
/// it. The frontend therefore acks each chunk's cumulative byte count once
/// xterm has parsed it, and [`push`](Self::push) blocks its session's reader
/// while too much output is unacknowledged. The PTY's kernel buffer then fills
/// and the shell itself is throttled, so latency stays bounded no matter how
/// fast a pane produces output.
pub(crate) struct OutputHub<R: Runtime> {
    app: AppHandle<R>,
    state: Mutex<HubState>,
    /// Notified whenever pending output is drained or acked, waking blocked
    /// readers.
    drained: Condvar,
    /// Serializes draining + emission so a session's final flush (on exit) and
    /// the frame dispatcher can never deliver batches out of order. Never held
    /// while a reader waits for backpressure.
    emit_lock: Mutex<()>,
}

struct HubState {
    sessions: HashMap<u64, SessionOutput>,
}

impl<R: Runtime> OutputHub<R> {
    fn new(app: AppHandle<R>) -> Self {
        Self {
            app,
            state: Mutex::new(HubState {
                sessions: HashMap::new(),
            }),
            drained: Condvar::new(),
            emit_lock: Mutex::new(()),
        }
    }

    /// Start tracking a freshly spawned session. Output pushed before
    /// [`mark_ready`](Self::mark_ready) is buffered but not emitted.
    fn register(&self, session_id: u64, window_label: Option<String>, output: Arc<OutputLog>) {
        self.state.lock_unpoisoned().sessions.insert(
            session_id,
            SessionOutput {
                window_label,
                output,
                ready: false,
                pending: String::new(),
                sent: 0,
                acked: 0,
            },
        );
    }

    /// Accept decoded output for a session, blocking while the frontend is too
    /// far behind. Dropped silently when the session was already removed.
    fn push(&self, session_id: u64, data: String) {
        if data.is_empty() {
            return;
        }
        let mut state = self.state.lock_unpoisoned();
        loop {
            match state.sessions.get(&session_id) {
                None => return,
                Some(session)
                    if session.outstanding() <= OUTPUT_HIGH_WATER
                        && session.pending.len() <= OUTPUT_PENDING_MAX =>
                {
                    break;
                }
                // The frontend (or the dispatcher) will make room; wait for it.
                Some(_) => {}
            }
            let (next, timeout) = self
                .drained
                .wait_timeout(state, OUTPUT_WAIT_TIMEOUT)
                .unwrap_or_else(|e| e.into_inner());
            state = next;
            // A wedged webview must not stall the shell forever: give up
            // waiting and let the backlog drain as best it can.
            if timeout.timed_out() {
                break;
            }
        }
        if let Some(session) = state.sessions.get_mut(&session_id) {
            session.pending.push_str(&data);
            // The HTTP transcript is independent of the frontend's ack state:
            // it records everything the PTY produced, even while backpressure
            // holds delivery back.
            session.output.append(&data);
        }
    }

    /// Mark a session ready (first frontend contact) so its buffered output is
    /// emitted on the next frame.
    fn mark_ready(&self, session_id: u64) {
        if let Some(session) = self.state.lock_unpoisoned().sessions.get_mut(&session_id) {
            session.ready = true;
        }
    }

    /// Record that the frontend parsed output through cumulative byte `sent`.
    fn ack(&self, acks: &[OutputAck]) {
        if acks.is_empty() {
            return;
        }
        {
            let mut state = self.state.lock_unpoisoned();
            for ack in acks {
                if let Some(session) = state.sessions.get_mut(&ack.session_id) {
                    // Acks can arrive out of order across threads; only move
                    // the mark forward.
                    session.acked = session.acked.max(ack.sent);
                }
            }
        }
        self.drained.notify_all();
    }

    /// Emit one frame's worth of output for every ready session, grouped per
    /// window, then wake any readers waiting for room.
    fn flush_frame(&self) {
        let _emit = self.emit_lock.lock_unpoisoned();
        let groups = {
            let mut state = self.state.lock_unpoisoned();
            let mut groups: HashMap<Option<String>, Vec<OutputPayload>> = HashMap::new();
            for (&session_id, session) in state.sessions.iter_mut() {
                if !session.ready || session.pending.is_empty() {
                    continue;
                }
                let data = take_batch(&mut session.pending);
                session.sent += data.len() as u64;
                groups
                    .entry(session.window_label.clone())
                    .or_default()
                    .push(OutputPayload {
                        session_id,
                        data,
                        sent: session.sent,
                    });
            }
            groups
        };
        if groups.is_empty() {
            return;
        }
        for (window_label, outputs) in groups {
            emit_batch(&self.app, &window_label, outputs);
        }
        self.drained.notify_all();
    }

    /// Emit any output still pending for a finished session, then stop
    /// tracking it. Called before the `pty://exit` event so the last chunk is
    /// never lost or delivered after the exit notice.
    fn close(&self, session_id: u64) {
        let _emit = self.emit_lock.lock_unpoisoned();
        let removed = self.state.lock_unpoisoned().sessions.remove(&session_id);
        if let Some(session) = removed {
            if session.ready && !session.pending.is_empty() {
                emit_batch(
                    &self.app,
                    &session.window_label,
                    vec![OutputPayload {
                        session_id,
                        data: session.pending,
                        sent: session.sent,
                    }],
                );
            }
        }
        self.drained.notify_all();
    }

    /// Forget a session immediately (killed via `pty_kill`), dropping buffered
    /// output that belongs to a terminal the user already closed.
    fn remove(&self, session_id: u64) {
        self.state.lock_unpoisoned().sessions.remove(&session_id);
        self.drained.notify_all();
    }
}

/// Take at most [`OUTPUT_FRAME_MAX_BYTES`] off the front of `pending`, cutting
/// only on a UTF-8 character boundary so a multi-byte character is never split
/// across events.
fn take_batch(pending: &mut String) -> String {
    if pending.len() <= OUTPUT_FRAME_MAX_BYTES {
        return std::mem::take(pending);
    }
    let cut = floor_char_boundary(pending, OUTPUT_FRAME_MAX_BYTES);
    let tail = pending.split_off(cut);
    std::mem::replace(pending, tail)
}

/// The largest index `<= index` that is a UTF-8 character boundary of `s`.
fn floor_char_boundary(s: &str, index: usize) -> usize {
    if index >= s.len() {
        return s.len();
    }
    let mut i = index;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// One chunk of session output inside a [`OutputBatch`].
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputPayload {
    session_id: u64,
    data: String,
    /// Cumulative bytes emitted for this session through this chunk. The
    /// frontend sends it back in `pty_ack` once xterm has parsed the chunk.
    sent: u64,
}

/// Payload for the `pty://output` event: one frame of output for a window.
#[derive(Clone, serde::Serialize)]
pub struct OutputBatch {
    outputs: Vec<OutputPayload>,
}

/// One session's parse acknowledgement in the `pty_ack` command.
#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputAck {
    pub session_id: u64,
    /// Cumulative bytes parsed, as carried by the chunk's `sent` field.
    pub sent: u64,
}

/// Payload for the `pty://exit` event emitted to the frontend.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExitPayload {
    session_id: u64,
    code: i32,
}

/// Incremental UTF-8 decoder: buffers trailing bytes that may be the prefix of
/// a multi-byte sequence, and returns only complete characters.
pub struct Utf8StreamDecoder {
    pending: Vec<u8>,
}

impl Default for Utf8StreamDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Utf8StreamDecoder {
    pub fn new() -> Self {
        Self {
            pending: Vec::new(),
        }
    }

    /// Feed raw bytes, return the maximal prefix of complete UTF-8 characters.
    ///
    /// Incomplete trailing sequences are buffered and prepended to the next
    /// chunk; invalid bytes are replaced with U+FFFD.
    pub fn push(&mut self, bytes: &[u8]) -> String {
        if bytes.is_empty() {
            return String::new();
        }

        let mut combined = Vec::with_capacity(self.pending.len() + bytes.len());
        combined.extend_from_slice(&self.pending);
        combined.extend_from_slice(bytes);
        self.pending.clear();

        let mut out = String::new();
        let mut rest: &[u8] = &combined;

        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    break;
                }
                Err(e) => {
                    let valid = e.valid_up_to();
                    if valid > 0 {
                        // `valid` is `e.valid_up_to()`, so `rest[..valid]` is
                        // guaranteed valid UTF-8; decode it without panicking
                        // even if that invariant were ever violated (skip the
                        // chunk rather than crash the reader thread).
                        if let Ok(prefix) = std::str::from_utf8(&rest[..valid]) {
                            out.push_str(prefix);
                        } else {
                            log::warn!("utf8 decoder: invalid prefix despite valid_up_to");
                        }
                    }
                    match e.error_len() {
                        Some(_) => {
                            out.push('\u{FFFD}');
                            rest = &rest[valid + 1..];
                        }
                        None => {
                            self.pending.extend_from_slice(&rest[valid..]);
                            break;
                        }
                    }
                }
            }
        }

        out
    }
}

/// Parameters for [`spawn`]: the session type, where it starts, the command it
/// auto-runs, its initial size, and the window that owns it.
pub struct SpawnParams {
    /// Session type: any coding-agent id, or `"raw"` for a plain shell.
    pub mode: String,
    /// Directory the shell should launch in; `None` uses the launch directory.
    pub start_dir: Option<PathBuf>,
    /// Exact command to auto-run, overriding `mode` (see [`spawn`]).
    pub autorun_override: Option<String>,
    /// Initial PTY columns; `None` uses a default until the first resize.
    pub cols: Option<u16>,
    /// Initial PTY rows; `None` uses a default until the first resize.
    pub rows: Option<u16>,
    /// Label of the window that owns the session, if known.
    pub window_label: Option<String>,
}

/// Spawn a shell in a fresh PTY, store the session in Tauri state under
/// `session_id`, and start a reader thread that forwards output to the frontend.
///
/// `mode` is the session type: any coding-agent id (`opencode`, `pi`, `codex`,
/// `copilot`, `claude`, ...) auto-runs that agent in the session, and
/// `"raw"` gives a plain shell with no auto-run. `autorun_override` optionally
/// pins the exact command to run: a built-in whose CLI binary differs from its
/// mode id (e.g. mode `cursor` -> `cursor-agent`), a user-configured custom
/// agent's full command line, or the Editor agent's resolved `$EDITOR`
/// command. New agents work without a Rust change: any non-`"raw"` mode
/// auto-runs the mode itself as the command.
///
/// `start_dir` is the directory the shell should launch in. When `None`, the
/// directory the app was launched from is used (falling back to `$HOME`); when
/// `Some`, that directory is used when it is readable, otherwise the same
/// fallback chain applies. This lets a session open inside a specific git
/// worktree (or any other directory) instead of always sharing the launch dir.
///
/// `cols` and `rows` set the initial PTY size. When `None` (the frontend
/// hasn't laid out the terminal yet), a reasonable default is used; the
/// frontend sends a `pty_resize` once the real viewport dimensions are known,
/// so the initial size only needs to be close enough to avoid reflowing the
/// shell's startup output.
///
/// `window_label` records which window spawned this session (its label), so
/// closing that window can tear the session down with it.
pub fn spawn<R: Runtime>(
    app: &AppHandle<R>,
    session_id: u64,
    params: SpawnParams,
) -> Result<(), Box<dyn std::error::Error>> {
    let SpawnParams {
        mode,
        start_dir,
        autorun_override,
        cols,
        rows,
        window_label,
    } = params;

    let shell = if cfg!(windows) {
        std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".to_string())
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "bash".to_string())
    };

    let pty_system = native_pty_system();
    let pair = pty_system.openpty(PtySize {
        rows: rows.unwrap_or(INITIAL_PTY_ROWS),
        cols: cols.unwrap_or(INITIAL_PTY_COLS),
        pixel_width: 0,
        pixel_height: 0,
    })?;
    let (master, slave) = (pair.master, pair.slave);

    let mut cmd = CommandBuilder::new(shell);
    cmd.env("TERM", "xterm-256color");

    // Ensure a UTF-8 locale is visible to the shell so it emits full Unicode
    // (emoji, CJK, Nerd Font codepoints, etc.). Only set vars the user has not
    // configured, so an explicit locale is never clobbered.
    for var in ["LC_ALL", "LC_CTYPE", "LANG"] {
        if std::env::var_os(var).is_none() {
            cmd.env(var, "C.UTF-8");
        }
    }

    // Start the shell in the requested directory (e.g. a git worktree), or in
    // the directory the app was launched from, falling back to the user's home
    // directory if the candidate is gone or unreadable.
    if let Some(dir) = resolve_start_dir(start_dir.as_deref()) {
        cmd.cwd(dir);
    }

    let child = slave.spawn_command(cmd)?;
    let mut reader = master.try_clone_reader()?;
    let writer = master.take_writer()?;

    // Events go only to the window that spawned the session (never broadcast),
    // so another window's frontend never buffers output it does not own.
    let hub = output_hub(app);
    let output = Arc::new(OutputLog::new());
    hub.register(session_id, window_label.clone(), output.clone());
    let session = PtySession {
        window_label,
        mode: mode.clone(),
        start_dir,
        started_at_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
        output,
        master,
        child,
        writer,
        hub: hub.clone(),
    };
    app.state::<crate::PtyState<R>>()
        .sessions
        .lock_unpoisoned()
        .insert(session_id, session);

    let reader_app = app.clone();
    std::thread::spawn(move || {
        // Decode on the reader thread; the shared hub coalesces and emits so a
        // slow webview never stalls the PTY drain. `push` applies backpressure
        // by blocking this thread while the frontend is too far behind.
        let mut decoder = Utf8StreamDecoder::new();
        let mut buf = [0u8; READ_BUF_SIZE];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let data = decoder.push(&buf[..n]);
                    if !data.is_empty() {
                        hub.push(session_id, data);
                    }
                }
                Err(_) => break,
            }
        }

        // Flush the last chunk before `pty://exit` so it can never arrive
        // after the exit notice.
        hub.close(session_id);

        let session = reader_app
            .state::<crate::PtyState<R>>()
            .sessions
            .lock_unpoisoned()
            .remove(&session_id);
        match session {
            Some(mut session) => {
                let code = session
                    .child
                    .wait()
                    .ok()
                    .map(|status| status.exit_code())
                    .unwrap_or(0) as i32;
                let payload = ExitPayload { session_id, code };
                match &session.window_label {
                    Some(label) => {
                        let _ = reader_app.emit_to(label, "pty://exit", payload);
                    }
                    None => {
                        let _ = reader_app.emit("pty://exit", payload);
                    }
                }
            }
            None => {
                // Session was killed/removed via `pty_kill`: no spurious exit.
            }
        }
    });

    // For agent sessions, auto-run the agent shortly after the shell starts so
    // each tab opens straight into the agent. The shell stays alive underneath,
    // so quitting the agent returns to the prompt. Writes go through the same
    // sessions mutex as `pty_write`, so input cannot interleave. `raw` sessions
    // skip this entirely.
    if let Some(cmd) = autorun_command(&mode, autorun_override.as_deref()) {
        let bytes = format!("{cmd}\r\n").into_bytes();
        let autorun_app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(AUTORUN_DELAY_MS));
            let state = autorun_app.state::<crate::PtyState<R>>();
            let mut guard = state.sessions.lock_unpoisoned();
            if let Some(session) = guard.get_mut(&session_id) {
                let _ = session.writer.write_all(&bytes);
                let _ = session.writer.flush();
            }
        });
    }

    Ok(())
}

/// Initial PTY size until the frontend's first resize lands.
const INITIAL_PTY_ROWS: u16 = 30;
const INITIAL_PTY_COLS: u16 = 120;

/// Size of each raw read from the PTY master. A larger buffer means fewer
/// read syscalls for a flooding shell; it does not add latency, because `read`
/// returns as soon as any data is available.
const READ_BUF_SIZE: usize = 64 * 1024;

/// How often the shared output hub flushes. Roughly one frame at 120 Hz: low
/// enough to feel instant, and it caps the IPC event rate at one per window
/// per frame no matter how many panes are streaming.
const OUTPUT_FRAME_INTERVAL: Duration = Duration::from_millis(8);

/// Upper bound on the output one session contributes to a single frame. Leftover
/// data waits for the next frame; this keeps one flooding pane from building
/// an unbounded JS payload.
const OUTPUT_FRAME_MAX_BYTES: usize = 128 * 1024;

/// Unacknowledged output (bytes sent to the frontend but not yet parsed by
/// xterm) above which a session's reader blocks. Bounds how far the terminal
/// can fall behind, keeping input latency flat.
const OUTPUT_HIGH_WATER: u64 = 1024 * 1024;

/// Buffered-but-unemitted output above which a session's reader blocks. Keeps
/// a shell that produces faster than the frame cadence from growing memory
/// without bound.
const OUTPUT_PENDING_MAX: usize = 1024 * 1024;

/// Longest a reader waits for room before proceeding anyway. A wedged (or
/// fully throttled, e.g. minimized) webview must slow the shell down rather
/// than deadlock it: this bounds the wait while still letting a background
/// window's acks — which may arrive only once a second — make progress.
const OUTPUT_WAIT_TIMEOUT: Duration = Duration::from_millis(250);

/// How long after spawn the agent auto-run command is typed into the shell.
const AUTORUN_DELAY_MS: u64 = 500;

/// Get (creating on first use) the app-wide output hub, starting its dispatcher
/// thread. All windows share one hub; events are still routed per window.
fn output_hub<R: Runtime>(app: &AppHandle<R>) -> Arc<OutputHub<R>> {
    let state = app.state::<crate::PtyState<R>>();
    let mut slot = state.hub.lock_unpoisoned();
    if let Some(hub) = slot.as_ref() {
        return hub.clone();
    }
    let hub = Arc::new(OutputHub::new(app.clone()));
    let dispatcher = hub.clone();
    std::thread::Builder::new()
        .name("pty-output-hub".into())
        .spawn(move || loop {
            std::thread::sleep(OUTPUT_FRAME_INTERVAL);
            dispatcher.flush_frame();
        })
        .expect("failed to spawn the PTY output dispatcher thread");
    *slot = Some(hub.clone());
    hub
}

/// Map a session mode to the command auto-run in its shell.
///
/// `"raw"` runs nothing (a plain shell). Every other mode auto-runs the mode
/// itself as the command (`codex`, `copilot`, `claude`, ...), so new agents
/// work without a Rust change. `autorun` overrides the command: either a
/// built-in's bare-word override (e.g. mode `cursor` -> `cursor-agent`) or a
/// user-configured custom agent's full command line (`opencode --model
/// gpt-5`, `${EDITOR:-vi}`, ...).
///
/// Two validation tiers, deliberately:
///  - An explicit `autorun` is trusted as a full command line (arguments and
///    shell expansions allowed) — the frontend is its only producer and it
///    derives it from the user's own agent registry, never from saved
///    workspace data, so custom agents can pass args.
///  - The fallback (mode id as command) is restricted to a bare command word
///    — no whitespace or shell metacharacters — so a crafted workspace layout
///    cannot smuggle extra arguments or shell syntax through the PTY.
fn autorun_command(mode: &str, autorun: Option<&str>) -> Option<String> {
    if mode == "raw" {
        return None;
    }
    if let Some(cmd) = autorun {
        let trimmed = cmd.trim();
        return if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    let cmd = mode.trim();
    if !cmd.is_empty()
        && cmd
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        Some(cmd.to_string())
    } else {
        None
    }
}

/// Resolve the command the built-in "Editor" agent auto-runs.
///
/// On unix this returns a shell-expandable string (`${EDITOR:-vi}`) so a
/// profile-defined `$EDITOR` (e.g. exported in `.bashrc`/`.zshrc`) is honored
/// by the session shell, with `vi` as the POSIX fallback. On Windows the PTY
/// shell is `cmd.exe`/powershell, which does not expand `$EDITOR`, so the
/// value is resolved here (quoted so paths with spaces survive) with a
/// `notepad` fallback.
pub fn editor_command() -> String {
    if cfg!(windows) {
        match std::env::var("EDITOR") {
            Ok(v) if !v.trim().is_empty() => format!("\"{}\"", v.trim()),
            _ => "notepad".to_string(),
        }
    } else {
        "${EDITOR:-vi}".to_string()
    }
}

/// Resolve the directory a session's shell should start in.
///
/// Preference order:
/// 1. The explicitly requested `preferred` directory, when canonicalizable and
///    readable (e.g. a git worktree path from the UI).
/// 2. The directory the app was launched from (the process cwd).
/// 3. The user's home directory.
///
/// Returns `None` only when every candidate is missing or unreadable.
fn resolve_start_dir(preferred: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = preferred {
        if let Some(canonical) = dir
            .canonicalize()
            .ok()
            .filter(|d| std::fs::read_dir(d).is_ok())
        {
            return Some(canonical);
        }
    }
    std::env::current_dir()
        .ok()
        .filter(|d| std::fs::read_dir(d).is_ok())
        .or_else(|| {
            let home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            std::env::var(home_var)
                .ok()
                .map(PathBuf::from)
                .filter(|d| std::fs::read_dir(d).is_ok())
        })
}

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

/// Emit one frame of output to the window that owns it (falling back to a
/// broadcast for sessions without an owner, i.e. pre-multi-window sessions).
fn emit_batch<R: Runtime>(
    app: &AppHandle<R>,
    window_label: &Option<String>,
    outputs: Vec<OutputPayload>,
) {
    let payload = OutputBatch { outputs };
    match window_label {
        Some(label) => {
            let _ = app.emit_to(label, "pty://output", payload);
        }
        None => {
            let _ = app.emit("pty://output", payload);
        }
    }
}

/// Record the frontend's parse acknowledgements (see [`OutputAck`]), releasing
/// throttled readers.
pub fn ack<R: Runtime>(state: &PtyState<R>, acks: &[OutputAck]) {
    let hub = state.hub.lock_unpoisoned().clone();
    if let Some(hub) = hub {
        hub.ack(acks);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PtyState;
    use tauri::test::MockRuntime;

    // ---- PTY session registry (error paths, no real PTY needed) ----

    fn empty_state() -> PtyState<MockRuntime> {
        PtyState::<MockRuntime>::default()
    }

    // ---- output log (bounded transcript for the local HTTP API) ----

    #[test]
    fn output_log_reads_incrementally() {
        let log = OutputLog::new();
        log.append("hello ");
        log.append("world");
        let chunk = log.read(Some(0), None);
        assert_eq!(chunk.start, 0);
        assert_eq!(chunk.next, 11);
        assert_eq!(chunk.data, "hello world");
        assert!(!chunk.truncated);
        assert_eq!(log.read(Some(6), None).data, "world");
        assert_eq!(log.end(), 11);
    }

    #[test]
    fn output_log_evicts_old_bytes_and_reports_truncation() {
        let log = OutputLog::new();
        let big = "x".repeat(OUTPUT_LOG_MAX_BYTES + 10);
        log.append(&big);
        let chunk = log.read(Some(0), Some(16));
        assert!(chunk.truncated, "reader behind the buffer must be told");
        assert_eq!(chunk.start, 10);
        assert_eq!(chunk.data, "x".repeat(16));
        assert_eq!(log.read(None, Some(4)).data, "xxxx");
    }

    #[test]
    fn output_log_never_splits_a_utf8_character() {
        let log = OutputLog::new();
        log.append("aé");
        // "a" is 1 byte, "é" is 2; a 2-byte window must stop after "a".
        let chunk = log.read(Some(0), Some(2));
        assert_eq!(chunk.data, "a");
        assert_eq!(chunk.next, 1);
        assert_eq!(log.read(Some(1), Some(2)).data, "é");
    }

    #[test]
    fn output_log_offset_past_end_is_empty_not_a_panic() {
        let log = OutputLog::new();
        log.append("abc");
        let chunk = log.read(Some(99), None);
        assert_eq!(chunk.data, "");
        assert_eq!(chunk.next, 3);
        assert!(!chunk.truncated);
    }

    #[test]
    fn write_to_unknown_session_returns_not_found() {
        let state = empty_state();
        let err = write(&state, 42, "hello").expect_err("write should fail");
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(err.to_string().contains("42"), "unexpected error: {err}");
    }

    #[test]
    fn resize_unknown_session_returns_not_found() {
        let state = empty_state();
        let err = resize(&state, 42, 80, 24).expect_err("resize should fail");
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn kill_unknown_session_is_idempotent() {
        let state = empty_state();
        assert!(kill(&state, 42).is_ok(), "first kill should be a no-op");
        assert!(
            kill(&state, 42).is_ok(),
            "second kill should also be a no-op"
        );
    }

    #[test]
    fn kill_window_sessions_on_empty_state_is_a_noop() {
        let state = empty_state();
        kill_window_sessions(&state, "win-1");
        assert!(state.sessions.lock().unwrap().is_empty());
    }

    #[test]
    fn session_map_starts_empty() {
        assert!(empty_state().sessions.lock().unwrap().is_empty());
    }

    // ---- autorun_command ----

    #[test]
    fn autorun_command_runs_any_agent_mode() {
        for mode in ["opencode", "pi", "codex", "copilot", "claude", "gemini"] {
            assert_eq!(autorun_command(mode, None).as_deref(), Some(mode), "{mode}");
        }
    }

    #[test]
    fn autorun_command_never_runs_for_raw() {
        assert_eq!(autorun_command("raw", None), None);
        assert_eq!(autorun_command("raw", Some("codex")), None);
    }

    #[test]
    fn autorun_command_honors_override() {
        // Mode id differs from the CLI binary (e.g. cursor -> cursor-agent).
        assert_eq!(
            autorun_command("cursor", Some("cursor-agent")).as_deref(),
            Some("cursor-agent")
        );
        assert_eq!(
            autorun_command("qwen", Some("qwen-code")).as_deref(),
            Some("qwen-code")
        );
    }

    #[test]
    fn autorun_command_rejects_shell_syntax_in_mode_fallback() {
        // No explicit autorun → the mode id itself must be a bare command
        // word, so a crafted workspace layout cannot smuggle shell syntax.
        assert_eq!(autorun_command("codex; rm -rf /", None), None);
        assert_eq!(autorun_command("codex --dangerous", None), None);
        assert_eq!(autorun_command("$(evil)", None), None);
        assert_eq!(autorun_command("", None), None);
        assert_eq!(autorun_command(" ", None), None);
        assert_eq!(autorun_command("pi", None).as_deref(), Some("pi"));
    }

    #[test]
    fn autorun_command_accepts_full_custom_command_lines() {
        // Custom agents (and the Editor) pass their full command line as the
        // explicit autorun; arguments and shell expansions are allowed.
        assert_eq!(
            autorun_command("custom-x", Some("opencode --model gpt-5")).as_deref(),
            Some("opencode --model gpt-5")
        );
        assert_eq!(
            autorun_command("custom-x", Some("aider --model sonnet --architect")).as_deref(),
            Some("aider --model sonnet --architect")
        );
        assert_eq!(
            autorun_command("editor", Some("${EDITOR:-vi}")).as_deref(),
            Some("${EDITOR:-vi}")
        );
        assert_eq!(autorun_command("custom-x", Some("")), None);
        assert_eq!(autorun_command("custom-x", Some("   ")), None);
    }

    // ---- built-in agent registry contract (shared with the frontend) ----

    #[test]
    fn registered_agent_modes_are_safe_bare_commands() {
        // The backend deliberately does not embed the built-in agent registry:
        // `spawn` auto-runs any non-`raw` mode as its command so new agents
        // work without a Rust change. This test is the contract that keeps
        // the two sides from silently disagreeing — it reads the single
        // source of truth (../src/agents.json, imported by the frontend) and
        // verifies every registered mode id stays runnable and safe.
        let registry_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/agents.json");
        let text = std::fs::read_to_string(&registry_path).unwrap_or_else(|e| {
            panic!(
                "cannot read the shared agent registry at {}: {e} — the frontend registry must live at src/agents.json",
                registry_path.display()
            )
        });
        let entries: serde_json::Value =
            serde_json::from_str(&text).expect("src/agents.json is not valid JSON");
        let agents = entries
            .as_array()
            .expect("src/agents.json must be a JSON array of agent definitions");
        assert!(!agents.is_empty(), "src/agents.json has no built-in agents");

        let mut ids = std::collections::BTreeSet::new();
        for entry in agents {
            let id = entry.get("id").and_then(|v| v.as_str()).unwrap_or_else(|| {
                panic!("every agent in src/agents.json needs an \"id\": {entry}")
            });
            assert_ne!(
                id, "raw",
                "the plain-shell mode \"raw\" must never be registered as an agent"
            );
            assert!(
                ids.insert(id),
                "duplicate agent mode id in src/agents.json: {id}"
            );
            // The mode id is the fallback command when no `command` override
            // exists, so it must be a bare command word: no whitespace or
            // shell metacharacters (see `autorun_command`).
            let safe = !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
            assert!(
                safe,
                "agent mode id {id:?} is not a safe bare command word — fix the id or give the agent a `command` override"
            );
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn editor_command_returns_shell_expandable_on_unix() {
        // Unix: let the session shell expand $EDITOR (profile-set values
        // honored) with the POSIX fallback vi.
        assert_eq!(editor_command(), "${EDITOR:-vi}");
    }

    // ---- Utf8StreamDecoder ----

    #[test]
    fn decoder_passes_ascii_through() {
        let mut d = Utf8StreamDecoder::new();
        assert_eq!(d.push(b"hello world"), "hello world");
    }

    #[test]
    fn decoder_empty_input_returns_empty() {
        let mut d = Utf8StreamDecoder::new();
        assert_eq!(d.push(b""), "");
    }

    #[test]
    fn decoder_buffers_split_two_byte_sequence() {
        let mut d = Utf8StreamDecoder::new();
        // 'é' = 0xC3 0xA9
        assert_eq!(d.push(b"caf"), "caf");
        assert_eq!(d.push(&[0xC3]), "", "incomplete lead byte is buffered");
        assert_eq!(d.push(&[0xA9]), "é");
    }

    #[test]
    fn decoder_buffers_split_three_byte_sequence() {
        let mut d = Utf8StreamDecoder::new();
        // '中' = 0xE4 0xB8 0xAD
        assert_eq!(d.push(&[0xE4]), "");
        assert_eq!(d.push(&[0xB8]), "");
        assert_eq!(d.push(&[0xAD]), "中");
    }

    #[test]
    fn decoder_buffers_split_four_byte_emoji() {
        let mut d = Utf8StreamDecoder::new();
        // '😀' = 0xF0 0x9F 0x98 0x80
        assert_eq!(d.push(&[0xF0]), "");
        assert_eq!(d.push(&[0x9F, 0x98]), "");
        assert_eq!(d.push(&[0x80]), "😀");
    }

    #[test]
    fn decoder_replaces_invalid_bytes() {
        let mut d = Utf8StreamDecoder::new();
        assert_eq!(d.push(b"a\xFFb"), "a\u{FFFD}b");
    }

    #[test]
    fn decoder_handles_invalid_continuation_after_pending_lead() {
        let mut d = Utf8StreamDecoder::new();
        assert_eq!(d.push(&[0xC3]), "");
        // 0xFF is not a valid continuation for a 2-byte lead: both bytes
        // decode to U+FFFD.
        assert_eq!(d.push(&[0xFF]), "\u{FFFD}\u{FFFD}");
    }

    #[test]
    fn decoder_handles_truncated_lead_followed_by_invalid_byte() {
        let mut d = Utf8StreamDecoder::new();
        // 0xF0 starts a 4-byte sequence; 0x41 ('A') is not a continuation.
        assert_eq!(d.push(&[0xF0]), "");
        assert_eq!(d.push(b"A"), "\u{FFFD}A");
    }

    #[test]
    fn decoder_mixed_stream_with_splits() {
        let mut d = Utf8StreamDecoder::new();
        assert_eq!(d.push(b"h"), "h");
        assert_eq!(d.push(&[0xF0]), "");
        assert_eq!(d.push(&[0x9F, 0x98, 0x80]), "😀");
        assert_eq!(d.push(b"!"), "!");
        assert_eq!(d.push("世界".as_bytes()), "世界");
    }

    /// Feed bytes one at a time (the worst-case chunking) and reconstruct.
    fn decode_bytewise(input: &[u8]) -> String {
        let mut d = Utf8StreamDecoder::new();
        let mut out = String::new();
        for b in input {
            out.push_str(&d.push(&[*b]));
        }
        out.push_str(&d.push(b""));
        out
    }

    #[test]
    fn decoder_bytewise_reconstructs_utf8() {
        for case in [
            "hello",
            "café",
            "中文",
            "😀",
            "👨\u{200D}👩\u{200D}👧",
            "aé中😀",
        ] {
            assert_eq!(
                decode_bytewise(case.as_bytes()),
                case,
                "round-trip failed for {case:?}"
            );
        }
    }

    #[test]
    fn decoder_bytewise_zwj_family_emoji() {
        let fam = "👨\u{200D}👩\u{200D}👧";
        assert_eq!(decode_bytewise(fam.as_bytes()), fam);
    }

    // ---- output frame batching ----

    #[test]
    fn take_batch_takes_everything_below_the_cap() {
        let mut pending = "hello".to_string();
        assert_eq!(take_batch(&mut pending), "hello");
        assert!(pending.is_empty());
    }

    #[test]
    fn take_batch_leaves_the_remainder_for_the_next_frame() {
        let mut pending = "x".repeat(OUTPUT_FRAME_MAX_BYTES + 5);
        let batch = take_batch(&mut pending);
        assert_eq!(batch.len(), OUTPUT_FRAME_MAX_BYTES);
        assert_eq!(pending.len(), 5);
    }

    #[test]
    fn take_batch_never_splits_a_multibyte_character() {
        // Fill up to just before the cap with ASCII, then an emoji that would
        // straddle the cut. The batch must back off to the character boundary.
        let mut pending = "a".repeat(OUTPUT_FRAME_MAX_BYTES - 1);
        pending.push('😀'); // 4 bytes
        pending.push('b');

        let batch = take_batch(&mut pending);
        assert_eq!(batch.len(), OUTPUT_FRAME_MAX_BYTES - 1);
        assert!(batch.chars().all(|c| c == 'a'));
        assert_eq!(pending, "😀b");
        assert_eq!(
            batch + &pending,
            format!("{}😀b", "a".repeat(OUTPUT_FRAME_MAX_BYTES - 1))
        );
    }

    #[test]
    fn floor_char_boundary_snaps_back_to_a_boundary() {
        let s = "aé"; // 'a' = 1 byte, 'é' = 2 bytes
        assert_eq!(floor_char_boundary(s, 0), 0);
        assert_eq!(floor_char_boundary(s, 1), 1);
        // Byte 2 is inside 'é', so it snaps back to its start.
        assert_eq!(floor_char_boundary(s, 2), 1);
        assert_eq!(floor_char_boundary(s, 3), 3);
        assert_eq!(floor_char_boundary(s, 99), 3);
    }

    // ---- output hub (frame batching + flow control) ----

    /// Build a hub over a mock app and record every `pty://output` payload.
    fn mock_hub() -> (
        Arc<OutputHub<MockRuntime>>,
        Arc<Mutex<Vec<serde_json::Value>>>,
    ) {
        use tauri::Listener;

        let app = tauri::test::mock_app();
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        app.listen("pty://output", move |event| {
            let payload: serde_json::Value =
                serde_json::from_str(event.payload()).expect("valid output payload");
            sink.lock().unwrap().push(payload);
        });
        (Arc::new(OutputHub::new(app.handle().clone())), events)
    }

    #[test]
    fn hub_buffers_until_ready_then_emits_one_batch() {
        let (hub, events) = mock_hub();
        hub.register(1, None, Arc::new(OutputLog::new()));
        hub.push(1, "hello".into());
        hub.flush_frame();
        assert!(
            events.lock().unwrap().is_empty(),
            "output must stay buffered until the frontend is ready"
        );

        hub.mark_ready(1);
        hub.flush_frame();
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1, "one event per frame");
        let output = &events[0]["outputs"][0];
        assert_eq!(output["sessionId"], 1);
        assert_eq!(output["data"], "hello");
        assert_eq!(output["sent"], 5);
    }

    #[test]
    fn hub_batches_every_streaming_session_into_one_event() {
        let (hub, events) = mock_hub();
        for id in [1, 2, 3] {
            hub.register(id, None, Arc::new(OutputLog::new()));
            hub.mark_ready(id);
            hub.push(id, format!("pane-{id}"));
            hub.push(id, "!".into());
        }
        hub.flush_frame();
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1, "all panes share one frame event");
        let outputs = events[0]["outputs"].as_array().unwrap();
        assert_eq!(outputs.len(), 3);
        // Per-session order is preserved and the cumulative `sent` counts both
        // chunks.
        let mut data: Vec<(u64, String, u64)> = outputs
            .iter()
            .map(|o| {
                (
                    o["sessionId"].as_u64().unwrap(),
                    o["data"].as_str().unwrap().to_string(),
                    o["sent"].as_u64().unwrap(),
                )
            })
            .collect();
        data.sort();
        assert_eq!(
            data,
            vec![
                (1, "pane-1!".to_string(), 7),
                (2, "pane-2!".to_string(), 7),
                (3, "pane-3!".to_string(), 7),
            ]
        );
    }

    #[test]
    fn hub_acks_release_flow_control() {
        let (hub, _events) = mock_hub();
        hub.register(1, None, Arc::new(OutputLog::new()));
        hub.mark_ready(1);
        hub.push(1, "abcdef".into());
        hub.flush_frame();
        assert_eq!(hub.state.lock_unpoisoned().sessions[&1].outstanding(), 6);

        hub.ack(&[OutputAck {
            session_id: 1,
            sent: 6,
        }]);
        assert_eq!(hub.state.lock_unpoisoned().sessions[&1].outstanding(), 0);
    }

    #[test]
    fn hub_close_flushes_the_last_chunk_and_forgets_the_session() {
        let (hub, events) = mock_hub();
        hub.register(1, None, Arc::new(OutputLog::new()));
        hub.mark_ready(1);
        hub.push(1, "last words".into());
        hub.close(1);

        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["outputs"][0]["data"], "last words");
        drop(events);
        assert!(!hub.state.lock_unpoisoned().sessions.contains_key(&1));
    }

    #[test]
    fn hub_remove_drops_buffered_output() {
        let (hub, events) = mock_hub();
        hub.register(1, None, Arc::new(OutputLog::new()));
        hub.mark_ready(1);
        hub.push(1, "gone".into());
        hub.remove(1);
        hub.flush_frame();
        assert!(events.lock().unwrap().is_empty());
        assert!(!hub.state.lock_unpoisoned().sessions.contains_key(&1));
    }

    // ---- flow-control bookkeeping ----

    #[test]
    fn outstanding_bytes_are_sent_minus_acked() {
        let session = SessionOutput {
            window_label: None,
            output: Arc::new(OutputLog::new()),
            ready: true,
            pending: String::new(),
            sent: 100,
            acked: 40,
        };
        assert_eq!(session.outstanding(), 60);
    }

    #[test]
    fn outstanding_bytes_never_underflow() {
        let session = SessionOutput {
            window_label: None,
            output: Arc::new(OutputLog::new()),
            ready: true,
            pending: String::new(),
            sent: 10,
            acked: 99,
        };
        assert_eq!(session.outstanding(), 0);
    }
}
