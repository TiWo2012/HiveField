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

use crate::{PtyState, Unpoisoned};
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
    /// Buffering + emission shared with this session's output emitter thread.
    sink: Arc<OutputSink<R>>,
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

/// Per-session output buffering and delivery.
///
/// The reader thread hands decoded chunks to an emitter thread, which coalesces
/// them into short batches (see [`OUTPUT_COALESCE_WINDOW`]) before emitting
/// `pty://output`. Each emitted event compiles and evaluates a JS snippet in
/// the webview, so emitting one event per 4 KiB read made a busy terminal
/// flooding output saturate the main thread — and the problem multiplied with
/// every open terminal. Batching caps the event rate per session no matter how
/// much text the shell produces.
///
/// This is also the *single* output-buffering point in the app until the
/// frontend is ready. The frontend registers its session entry *before* its
/// first contact (the first `pty_resize` only fires after the session is
/// registered), so every `pty://output` event is delivered to a terminal that
/// already exists — the frontend must never re-buffer output on its side, or
/// it would re-order/drop it across session handoffs.
struct OutputSink<R: Runtime> {
    app: AppHandle<R>,
    /// The window that owns this session (never broadcast), if known.
    window_label: Option<String>,
    session_id: u64,
    /// Bounded copy of the session output, shared with `PtySession`.
    log: Arc<OutputLog>,
    /// Set once the frontend has contacted the backend for this session (first
    /// write/resize). Until then, shell output is buffered so the initial
    /// prompt is not lost while the webview is still registering its event
    /// listeners.
    ready: AtomicBool,
    /// Output buffered before the frontend was ready.
    buffer: Mutex<Vec<String>>,
    /// Serializes emission so a concurrent `mark_ready` flush and the emitter
    /// thread can never deliver batches out of order.
    emit_lock: Mutex<()>,
}

impl<R: Runtime> OutputSink<R> {
    fn new(
        app: AppHandle<R>,
        window_label: Option<String>,
        session_id: u64,
        log: Arc<OutputLog>,
    ) -> Self {
        Self {
            app,
            window_label,
            session_id,
            log,
            ready: AtomicBool::new(false),
            buffer: Mutex::new(Vec::new()),
            emit_lock: Mutex::new(()),
        }
    }

    /// Accept one coalesced output batch: buffer it until the frontend is
    /// ready, then deliver it (and any earlier buffered batches) in order.
    fn push(&self, data: String) {
        // Keep the HTTP API's copy in sync before any buffering/emission, so
        // an agent reading the log sees the same bytes the terminal will.
        self.log.append(&data);
        let drain = {
            let mut pending = self.buffer.lock_unpoisoned();
            pending.push(data);
            if self.ready.load(Ordering::Relaxed) {
                pending.drain(..).collect::<Vec<_>>()
            } else {
                Vec::new()
            }
        };
        // Emit outside the buffer lock: sending IPC to the webview may block
        // if the webview is busy. The emit lock still keeps batches ordered.
        let _emit = self.emit_lock.lock_unpoisoned();
        for s in drain {
            emit_output(&self.app, &self.window_label, self.session_id, &s);
        }
    }

    /// Mark the frontend as ready (first contact) and flush any output that was
    /// buffered before the webview finished registering its event listeners.
    fn mark_ready(&self) {
        if !self.ready.swap(true, Ordering::Relaxed) {
            let drained: Vec<String> = self.buffer.lock_unpoisoned().drain(..).collect();
            let _emit = self.emit_lock.lock_unpoisoned();
            for s in drained {
                emit_output(&self.app, &self.window_label, self.session_id, &s);
            }
        }
    }
}

/// Payload for the `pty://output` event emitted to the frontend.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputPayload {
    session_id: u64,
    data: String,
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
    let output = Arc::new(OutputLog::new());
    let sink = Arc::new(OutputSink::new(
        app.clone(),
        window_label.clone(),
        session_id,
        output.clone(),
    ));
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
        sink: sink.clone(),
    };
    app.state::<crate::PtyState<R>>()
        .sessions
        .lock_unpoisoned()
        .insert(session_id, session);

    let reader_app = app.clone();
    std::thread::spawn(move || {
        // Decode on the reader thread, coalesce + emit on a separate thread so
        // a slow webview never stalls the PTY drain.
        let (tx, rx) = mpsc::channel::<String>();
        let emitter_sink = sink.clone();
        let emitter = std::thread::spawn(move || run_emitter(rx, emitter_sink));

        let mut decoder = Utf8StreamDecoder::new();
        let mut buf = [0u8; READ_BUF_SIZE];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let data = decoder.push(&buf[..n]);
                    if !data.is_empty() && tx.send(data).is_err() {
                        // The emitter thread is gone; no point continuing.
                        break;
                    }
                }
                Err(_) => break,
            }
        }

        // Closing the channel lets the emitter flush its last batch, and
        // joining guarantees the output is delivered before `pty://exit`.
        drop(tx);
        let _ = emitter.join();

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
                match &session.window_label {
                    Some(label) => {
                        let _ = session.sink.app.emit_to(
                            label,
                            "pty://exit",
                            ExitPayload { session_id, code },
                        );
                    }
                    None => {
                        let _ = session
                            .sink
                            .app
                            .emit("pty://exit", ExitPayload { session_id, code });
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
/// read syscalls and fewer channel sends for a flooding shell; it does not add
/// latency, because `read` returns as soon as any data is available.
const READ_BUF_SIZE: usize = 64 * 1024;

/// How long the emitter collects output before sending a batch. Roughly one
/// frame at 144 Hz: low enough to feel instant, high enough to collapse a
/// burst of PTY reads into a single `pty://output` event.
const OUTPUT_COALESCE_WINDOW: Duration = Duration::from_millis(6);

/// Upper bound on a single coalesced batch. Caps the JS payload size and the
/// time output is held back when a shell produces data faster than the
/// coalescing window can absorb it.
const OUTPUT_COALESCE_MAX_BYTES: usize = 64 * 1024;

/// How long after spawn the agent auto-run command is typed into the shell.
const AUTORUN_DELAY_MS: u64 = 500;

/// Receive decoded output chunks and emit them in coalesced batches until the
/// reader closes the channel.
fn run_emitter<R: Runtime>(rx: Receiver<String>, sink: Arc<OutputSink<R>>) {
    while let Ok(first) = rx.recv() {
        sink.push(coalesce(&rx, first));
    }
}

/// Join `first` with any chunks that arrive within [`OUTPUT_COALESCE_WINDOW`]
/// (or until [`OUTPUT_COALESCE_MAX_BYTES`] is reached).
fn coalesce(rx: &Receiver<String>, mut batch: String) -> String {
    let deadline = Instant::now() + OUTPUT_COALESCE_WINDOW;
    while batch.len() < OUTPUT_COALESCE_MAX_BYTES {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        match rx.recv_timeout(deadline - now) {
            Ok(next) => batch.push_str(&next),
            // Window elapsed with nothing more queued.
            Err(RecvTimeoutError::Timeout) => break,
            // The reader is done; flush what we have and let the caller's
            // next `recv` observe the disconnect.
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    batch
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
    session.sink.mark_ready();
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
    session.sink.mark_ready();
    Ok(())
}

/// Emit a session's output chunk to the window that owns it (falling back to
/// a broadcast for sessions without an owner, i.e. pre-multi-window sessions).
fn emit_output<R: Runtime>(
    app: &AppHandle<R>,
    window_label: &Option<String>,
    session_id: u64,
    data: &str,
) {
    let payload = OutputPayload {
        session_id,
        data: data.to_string(),
    };
    match window_label {
        Some(label) => {
            let _ = app.emit_to(label, "pty://output", payload);
        }
        None => {
            let _ = app.emit("pty://output", payload);
        }
    }
}

/// Kill the session's shell process and remove the session. Idempotent: a
/// session that is already gone (or was never created) is not an error.
pub fn kill<R: Runtime>(state: &PtyState<R>, session_id: u64) -> io::Result<()> {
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

    // ---- output coalescing ----

    #[test]
    fn coalesce_joins_queued_chunks_in_order() {
        let (tx, rx) = mpsc::channel::<String>();
        for chunk in ["one", "-", "two"] {
            tx.send(chunk.into()).unwrap();
        }
        let first = rx.recv().unwrap();
        assert_eq!(coalesce(&rx, first), "one-two");
    }

    #[test]
    fn coalesce_stops_at_the_max_batch_size() {
        let (tx, rx) = mpsc::channel::<String>();
        let full = "x".repeat(OUTPUT_COALESCE_MAX_BYTES);
        tx.send(full.clone()).unwrap();
        tx.send("leftover".into()).unwrap();
        let first = rx.recv().unwrap();
        // `first` is already at the cap, so nothing further is consumed.
        assert_eq!(coalesce(&rx, first).len(), OUTPUT_COALESCE_MAX_BYTES);
        assert_eq!(rx.try_recv().unwrap(), "leftover");
    }

    #[test]
    fn coalesce_flushes_when_the_reader_closes() {
        let (tx, rx) = mpsc::channel::<String>();
        tx.send("last words".into()).unwrap();
        let first = rx.recv().unwrap();
        drop(tx);
        assert_eq!(coalesce(&rx, first), "last words");
    }
}
