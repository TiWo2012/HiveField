use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use tauri::{AppHandle, Emitter, Runtime};

use crate::Unpoisoned;

use super::{OUTPUT_COALESCE_MAX_BYTES, OUTPUT_COALESCE_WINDOW};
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
pub(crate) struct OutputSink<R: Runtime> {
    pub(crate) app: AppHandle<R>,
    /// The window that owns this session (never broadcast), if known.
    pub(crate) window_label: Option<String>,
    pub(crate) session_id: u64,
    /// Set once the frontend has contacted the backend for this session (first
    /// write/resize). Until then, shell output is buffered so the initial
    /// prompt is not lost while the webview is still registering its event
    /// listeners.
    pub(crate) ready: AtomicBool,
    /// Output buffered before the frontend was ready.
    pub(crate) buffer: Mutex<Vec<String>>,
    /// Serializes emission so a concurrent `mark_ready` flush and the emitter
    /// thread can never deliver batches out of order.
    pub(crate) emit_lock: Mutex<()>,
}

impl<R: Runtime> OutputSink<R> {
    pub(crate) fn new(app: AppHandle<R>, window_label: Option<String>, session_id: u64) -> Self {
        Self {
            app,
            window_label,
            session_id,
            ready: AtomicBool::new(false),
            buffer: Mutex::new(Vec::new()),
            emit_lock: Mutex::new(()),
        }
    }

    /// Accept one coalesced output batch: buffer it until the frontend is
    /// ready, then deliver it (and any earlier buffered batches) in order.
    pub(crate) fn push(&self, data: String) {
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
    pub(crate) fn mark_ready(&self) {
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
    pub(crate) session_id: u64,
    pub(crate) data: String,
}

/// Payload for the `pty://exit` event emitted to the frontend.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExitPayload {
    pub(crate) session_id: u64,
    pub(crate) code: i32,
}
pub(crate) fn run_emitter<R: Runtime>(rx: Receiver<String>, sink: Arc<OutputSink<R>>) {
    while let Ok(first) = rx.recv() {
        sink.push(coalesce(&rx, first));
    }
}

/// Join `first` with any chunks that arrive within [`OUTPUT_COALESCE_WINDOW`]
/// (or until [`OUTPUT_COALESCE_MAX_BYTES`] is reached).
pub(crate) fn coalesce(rx: &Receiver<String>, mut batch: String) -> String {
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
