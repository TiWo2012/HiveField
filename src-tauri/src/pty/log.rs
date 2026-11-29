use std::collections::VecDeque;
use std::sync::Mutex;

use crate::Unpoisoned;

/// Maximum number of output bytes retained per session for the local HTTP API
/// (`GET /v1/sessions/:id/output`). Old bytes are dropped from the front, so a
/// long-running agent cannot grow the buffer without bound.
pub(crate) const OUTPUT_LOG_MAX_BYTES: usize = 2 * 1024 * 1024;

/// A bounded, append-only log of a session's raw output bytes.
///
/// The terminal scrollback is capped by xterm.js and owned by the webview; the
/// HTTP API needs a backend copy so an agent driving the app can read what a
/// pane printed even when nobody is watching. Each byte has an absolute
/// offset; readers can poll incrementally with `since`.
pub struct OutputLog {
    pub(crate) inner: Mutex<OutputLogInner>,
}

pub(crate) struct OutputLogInner {
    pub(crate) data: VecDeque<u8>,
    /// Absolute offset of `data[0]` (bytes dropped from the front are counted).
    pub(crate) start: u64,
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
