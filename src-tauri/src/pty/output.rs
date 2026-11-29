use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};

use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::{PtyState, Unpoisoned};

use super::log::OutputLog;
use super::{
    OUTPUT_FRAME_INTERVAL, OUTPUT_FRAME_MAX_BYTES, OUTPUT_HIGH_WATER, OUTPUT_PENDING_MAX,
    OUTPUT_WAIT_TIMEOUT,
};

/// Per-session state in the [`OutputHub`].
pub(crate) struct SessionOutput {
    /// The window that owns this session (never broadcast), if known.
    pub(crate) window_label: Option<String>,
    /// Bounded transcript shared with the HTTP API.
    pub(crate) output: Arc<OutputLog>,
    /// Set once the frontend has contacted the backend for this session (first
    /// write/resize). Until then, output is buffered so the initial prompt is
    /// not lost while the webview is still registering its event listeners.
    pub(crate) ready: bool,
    /// Decoded output not emitted yet.
    pub(crate) pending: String,
    /// Cumulative bytes handed to the frontend for this session.
    pub(crate) sent: u64,
    /// Cumulative bytes the frontend has confirmed xterm parsed.
    pub(crate) acked: u64,
}

impl SessionOutput {
    /// Bytes sent to the frontend but not parsed yet.
    pub(crate) fn outstanding(&self) -> u64 {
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
    pub(crate) app: AppHandle<R>,
    pub(crate) state: Mutex<HubState>,
    /// Notified whenever pending output is drained or acked, waking blocked
    /// readers.
    pub(crate) drained: Condvar,
    /// Serializes draining + emission so a session's final flush (on exit) and
    /// the frame dispatcher can never deliver batches out of order. Never held
    /// while a reader waits for backpressure.
    pub(crate) emit_lock: Mutex<()>,
}

pub(crate) struct HubState {
    pub(crate) sessions: HashMap<u64, SessionOutput>,
}

impl<R: Runtime> OutputHub<R> {
    pub(crate) fn new(app: AppHandle<R>) -> Self {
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
    pub(crate) fn register(
        &self,
        session_id: u64,
        window_label: Option<String>,
        output: Arc<OutputLog>,
    ) {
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
    pub(crate) fn push(&self, session_id: u64, data: String) {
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
    pub(crate) fn mark_ready(&self, session_id: u64) {
        if let Some(session) = self.state.lock_unpoisoned().sessions.get_mut(&session_id) {
            session.ready = true;
        }
    }

    /// Record that the frontend parsed output through cumulative byte `sent`.
    pub(crate) fn ack(&self, acks: &[OutputAck]) {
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
    pub(crate) fn flush_frame(&self) {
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
    pub(crate) fn close(&self, session_id: u64) {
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
    pub(crate) fn remove(&self, session_id: u64) {
        self.state.lock_unpoisoned().sessions.remove(&session_id);
        self.drained.notify_all();
    }
}

/// Take at most [`OUTPUT_FRAME_MAX_BYTES`] off the front of `pending`, cutting
/// only on a UTF-8 character boundary so a multi-byte character is never split
/// across events.
pub(crate) fn take_batch(pending: &mut String) -> String {
    if pending.len() <= OUTPUT_FRAME_MAX_BYTES {
        return std::mem::take(pending);
    }
    let cut = floor_char_boundary(pending, OUTPUT_FRAME_MAX_BYTES);
    let tail = pending.split_off(cut);
    std::mem::replace(pending, tail)
}

/// The largest index `<= index` that is a UTF-8 character boundary of `s`.
pub(crate) fn floor_char_boundary(s: &str, index: usize) -> usize {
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
    pub(crate) session_id: u64,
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
    pub(crate) session_id: u64,
    pub(crate) code: i32,
}
/// Get (creating on first use) the app-wide output hub, starting its dispatcher
/// thread. All windows share one hub; events are still routed per window.
pub(crate) fn output_hub<R: Runtime>(app: &AppHandle<R>) -> Arc<OutputHub<R>> {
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
/// Emit one frame of output to the window that owns it (falling back to a
/// broadcast for sessions without an owner, i.e. pre-multi-window sessions).
pub(crate) fn emit_batch<R: Runtime>(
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
