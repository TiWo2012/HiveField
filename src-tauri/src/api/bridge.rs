use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::Unpoisoned;

use super::config::BRIDGE_TIMEOUT;

/// A reply from the frontend to a bridged UI action.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BridgeReply {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Managed state: in-flight UI requests waiting for `api_respond`.
pub struct ApiBridge {
    next: AtomicU64,
    pending: Mutex<HashMap<u64, mpsc::Sender<BridgeReply>>>,
}

impl Default for ApiBridge {
    fn default() -> Self {
        Self {
            next: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
        }
    }
}

impl ApiBridge {
    /// Forward `action` to one window's frontend and wait for its reply.
    pub fn call(
        &self,
        app: &AppHandle,
        window: Option<&str>,
        action: &str,
        params: Value,
    ) -> Result<Value, String> {
        let target = pick_window(app, window)?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending.lock_unpoisoned().insert(id, tx);
        let payload = json!({ "id": id, "action": action, "params": params });
        if let Err(e) = app.emit_to(&target, "api://request", payload) {
            self.pending.lock_unpoisoned().remove(&id);
            return Err(format!("failed to reach the window frontend: {e}"));
        }
        let reply = match rx.recv_timeout(BRIDGE_TIMEOUT) {
            Ok(reply) => reply,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.pending.lock_unpoisoned().remove(&id);
                return Err(format!(
                    "frontend did not answer '{}' within {}s",
                    action,
                    BRIDGE_TIMEOUT.as_secs()
                ));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                self.pending.lock_unpoisoned().remove(&id);
                return Err("frontend bridge disconnected".to_string());
            }
        };
        if reply.ok {
            Ok(reply.data.unwrap_or(Value::Null))
        } else {
            Err(reply
                .error
                .unwrap_or_else(|| format!("frontend rejected '{action}'")))
        }
    }

    /// Complete an in-flight request (called by the `api_respond` command).
    pub fn respond(&self, id: u64, ok: bool, data: Option<Value>, error: Option<String>) -> bool {
        let sender = self.pending.lock_unpoisoned().remove(&id);
        match sender {
            Some(tx) => tx
                .send(BridgeReply { ok, data, error })
                .map(|_| true)
                .unwrap_or(false),
            None => false,
        }
    }
}

/// Pick exactly one window to receive a bridged action. Never broadcasts:
/// executing a pane mutation in every window would be destructive.
pub(crate) fn pick_window(app: &AppHandle, requested: Option<&str>) -> Result<String, String> {
    if let Some(label) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        if app.get_webview_window(label).is_some() {
            return Ok(label.to_string());
        }
        return Err(format!("no window with label '{label}'"));
    }
    let mut labels: Vec<String> = app.webview_windows().keys().cloned().collect();
    labels.sort();
    for label in &labels {
        if let Some(win) = app.get_webview_window(label) {
            if win.is_focused().unwrap_or(false) {
                return Ok(label.clone());
            }
        }
    }
    if labels.iter().any(|l| l == "main") {
        return Ok("main".to_string());
    }
    labels
        .into_iter()
        .next()
        .ok_or_else(|| "no app window is open".to_string())
}
