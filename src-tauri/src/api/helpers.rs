use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::{git, pty, windows, workspace, PtyState};

use super::bridge::pick_window;
use super::server::ApiError;

pub(crate) fn parse_id(raw: &str) -> Result<u64, ApiError> {
    raw.parse::<u64>()
        .map_err(|_| ApiError::bad_request(format!("invalid numeric id '{raw}'")))
}

pub(crate) fn parse_offset(raw: &str) -> Result<u64, ApiError> {
    raw.parse::<u64>()
        .map_err(|_| ApiError::bad_request(format!("invalid offset '{raw}'")))
}

pub(crate) fn parse_limit(raw: &str) -> Result<usize, ApiError> {
    raw.parse::<usize>()
        .map(|n| n.clamp(1, 1024 * 1024))
        .map_err(|_| ApiError::bad_request(format!("invalid limit '{raw}'")))
}

pub(crate) fn internal<E: std::fmt::Display>(err: E) -> ApiError {
    ApiError::new(500, err.to_string())
}

pub(crate) fn map_io(id: u64, err: std::io::Error) -> ApiError {
    if err.kind() == std::io::ErrorKind::NotFound {
        ApiError::not_found(format!("no session {id}"))
    } else {
        ApiError::new(500, err.to_string())
    }
}

pub(crate) fn string_array(body: &Value, key: &str) -> Result<Vec<String>, ApiError> {
    let values = body
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::bad_request(format!("body.{key} must be an array of paths")))?;
    values
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_string)
                .ok_or_else(|| ApiError::bad_request(format!("body.{key} must contain strings")))
        })
        .collect()
}

pub(crate) fn window_labels(app: &AppHandle) -> Vec<String> {
    let mut labels: Vec<String> = app.webview_windows().keys().cloned().collect();
    labels.sort();
    labels
}

pub(crate) fn window_details(app: &AppHandle) -> Value {
    let mut out = Vec::new();
    for (label, win) in app.webview_windows() {
        out.push(json!({
            "label": label,
            "title": win.title().unwrap_or_default(),
            "focused": win.is_focused().unwrap_or(false),
            "visible": win.is_visible().unwrap_or(true),
            "cwd": app.state::<windows::WindowState>().cwd_for(&label)
                .map(|p| p.to_string_lossy().into_owned()),
        }));
    }
    out.sort_by(|a, b| a["label"].as_str().cmp(&b["label"].as_str()));
    Value::Array(out)
}

/// The launch directory of a target window (or the process cwd for the main
/// window), matching the IPC commands' `window_cwd`.
pub(crate) fn launch_dir(app: &AppHandle, window: Option<&str>) -> Result<PathBuf, ApiError> {
    let label = pick_window(app, window).map_err(ApiError::bad_request)?;
    if let Some(dir) = app.state::<windows::WindowState>().cwd_for(&label) {
        return Ok(dir);
    }
    workspace::resolve_cwd()
        .map(PathBuf::from)
        .map_err(|e| ApiError::new(500, e))
}

pub(crate) fn invalidate_git(app: &AppHandle, dir: &Path) {
    app.state::<git::GitCache>().invalidate(dir);
}

/// Named key sequences accepted by `POST /v1/sessions/:id/key`. Printable
/// text belongs in `/input`; this covers the control keys agents commonly
/// need to drive an interactive prompt.
pub(crate) fn key_sequence(key: &str) -> Option<&'static str> {
    let normalized = key.trim().to_ascii_lowercase();
    Some(match normalized.as_str() {
        "enter" | "return" | "cr" => "\r",
        "tab" => "\t",
        "shift+tab" | "backtab" => "\x1b[Z",
        "esc" | "escape" => "\x1b",
        "backspace" | "bs" => "\x7f",
        "delete" | "del" => "\x1b[3~",
        "up" => "\x1b[A",
        "down" => "\x1b[B",
        "right" => "\x1b[C",
        "left" => "\x1b[D",
        "home" => "\x1b[H",
        "end" => "\x1b[F",
        "pageup" | "pgup" => "\x1b[5~",
        "pagedown" | "pgdn" => "\x1b[6~",
        "space" => " ",
        "ctrl+c" | "c-c" => "\x03",
        "ctrl+d" | "c-d" => "\x04",
        "ctrl+l" | "c-l" => "\x0c",
        "ctrl+z" | "c-z" => "\x1a",
        "ctrl+a" | "c-a" => "\x01",
        "ctrl+e" | "c-e" => "\x05",
        "ctrl+u" | "c-u" => "\x15",
        "ctrl+k" | "c-k" => "\x0b",
        "ctrl+w" | "c-w" => "\x17",
        "ctrl+r" | "c-r" => "\x12",
        _ => return None,
    })
}

/// Remove ANSI/VT control sequences for transcript reads. Best-effort: keeps
/// printable text and newlines, drops CSI/OSC/other escapes.
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                // CSI: consume parameter/intermediate bytes, then one final byte.
                for c in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                // OSC: consume until BEL or ST (ESC \).
                while let Some(c) = chars.next() {
                    if c == '\x07' {
                        break;
                    }
                    if c == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            Some('P') | Some('^') | Some('_') => {
                while let Some(c) = chars.next() {
                    if c == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            Some('(') | Some(')') | Some('*') | Some('+') => {
                chars.next();
            }
            _ => {}
        }
    }
    out
}

/// `POST /v1/sessions/:id/wait`: wait for new output, a substring, or output
/// going idle. Long-polling beats sleep loops in agent scripts.
pub(crate) fn wait_for_output(app: &AppHandle, id: u64, body: &Value) -> Result<Value, ApiError> {
    let log = pty::output_log(&app.state::<PtyState>(), id).map_err(|e| map_io(id, e))?;
    let timeout_ms = body
        .get("timeoutMs")
        .and_then(Value::as_u64)
        .unwrap_or(30_000)
        .clamp(100, 120_000);
    let offset = body
        .get("offset")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| log.end());
    let pattern = body.get("pattern").and_then(Value::as_str).unwrap_or("");
    let idle_ms = body.get("idleMs").and_then(Value::as_u64);
    let strip = body
        .get("stripAnsi")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut current = offset;
    let mut collected = String::new();
    let mut last_change = Instant::now();

    loop {
        let chunk = log.read(Some(current), None);
        if !chunk.data.is_empty() {
            collected.push_str(&chunk.data);
            current = chunk.next;
            last_change = Instant::now();
        }
        let haystack = if strip {
            strip_ansi(&collected)
        } else {
            collected.clone()
        };
        let matched = !pattern.is_empty() && haystack.contains(pattern);
        let idle = idle_ms
            .map(|ms| !collected.is_empty() && last_change.elapsed() >= Duration::from_millis(ms))
            .unwrap_or(false);
        let any_output = !collected.is_empty();
        let timed_out = Instant::now() >= deadline;
        if matched || idle || timed_out || (pattern.is_empty() && idle_ms.is_none() && any_output) {
            return Ok(json!({
                "sessionId": id,
                "matched": matched,
                "timedOut": timed_out && !matched && !idle,
                "next": current,
                "data": haystack,
            }));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
