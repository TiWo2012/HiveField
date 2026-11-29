//! Local-only HTTP control API for AI coding agents.
//!
//! The server binds **127.0.0.1 only** (never `0.0.0.0`) and requires a bearer
//! token so a random local process or a malicious web page cannot drive the
//! user's shells. The token is generated on first launch and stored at
//! `<app_config_dir>/api-token` (mode 0600). `hivefield --api-info` prints the
//! URL and token for agents and scripts.
//!
//! Two kinds of endpoints exist:
//!
//! * **Native** endpoints are handled entirely in Rust — PTY input/output,
//!   settings, git, files, workspaces, notifications, windows.
//! * **UI** endpoints are forwarded to the frontend as an `api://request`
//!   event and answered through the `api_respond` command. They control the
//!   dockview panes, tabs, workspaces and broadcast state that only the
//!   webview knows about.
//!
//! Keeping the listener on loopback is deliberate: panes run the user's real
//! shell, so exposing this API on the network would be remote code execution.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{
    diagnostics, git, notifications, pty, settings, windows, workspace, PtyState, Unpoisoned,
};

/// Bundle identifier from `tauri.conf.json`; also used by the `--api-info` CLI
/// to resolve the token file without a Tauri context.
const BUNDLE_IDENTIFIER: &str = "dev.hivefield.terminal";

/// Default loopback port. Override with `HIVEFIELD_API_PORT` or the
/// `apiPort` setting.
const DEFAULT_PORT: u16 = 4777;

/// Largest request body accepted (settings and file writes are the big ones).
const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// How long a UI request may take before the HTTP call gives up.
const BRIDGE_TIMEOUT: Duration = Duration::from_secs(20);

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

/// IPC command: the frontend answers a bridged UI request.
#[tauri::command]
pub fn api_respond(
    bridge: State<'_, ApiBridge>,
    id: u64,
    ok: bool,
    data: Option<Value>,
    error: Option<String>,
) -> bool {
    bridge.respond(id, ok, data, error)
}

/// Pick exactly one window to receive a bridged action. Never broadcasts:
/// executing a pane mutation in every window would be destructive.
fn pick_window(app: &AppHandle, requested: Option<&str>) -> Result<String, String> {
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

/// Resolved API configuration for this process.
struct ApiConfig {
    enabled: bool,
    port: u16,
    token: String,
    token_path: PathBuf,
}

fn resolve_config(app: &AppHandle) -> Result<ApiConfig, String> {
    let stored = settings::SettingsStore::load(app)?.read();
    let token_path = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("failed to resolve the app config dir: {e}"))?
        .join("api-token");

    let env_disabled = matches!(
        std::env::var("HIVEFIELD_API")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "0" | "false" | "off" | "no"
    );
    let enabled = !env_disabled
        && stored
            .get("apiEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
    let port = std::env::var("HIVEFIELD_API_PORT")
        .ok()
        .and_then(|p| p.trim().parse::<u16>().ok())
        .or_else(|| {
            stored
                .get("apiPort")
                .and_then(Value::as_u64)
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p != 0)
        })
        .unwrap_or(DEFAULT_PORT);
    let token = match std::env::var("HIVEFIELD_API_TOKEN") {
        Ok(token) if !token.trim().is_empty() => token.trim().to_string(),
        _ => load_or_create_token(&token_path)?,
    };
    Ok(ApiConfig {
        enabled,
        port,
        token,
        token_path,
    })
}

/// Read the bearer token, generating and persisting one on first launch.
fn load_or_create_token(path: &Path) -> Result<String, String> {
    if let Ok(existing) = std::fs::read_to_string(path) {
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    let token = random_token();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    write_private_file(path, &token)?;
    Ok(token)
}

/// Write a file readable only by the current user (0600 on unix).
fn write_private_file(path: &Path, contents: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| format!("failed to create {}: {e}", path.display()))?;
        file.write_all(contents.as_bytes())
            .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
        // Best-effort: fix a pre-existing file created with wider permissions.
        let _ = std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o600));
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, contents)
            .map_err(|e| format!("failed to write {}: {e}", path.display()))
    }
}

/// A 32-hex-character token. `RandomState` is seeded from OS entropy, so two
/// instances plus the clock/pid give an unpredictable value without a new
/// dependency.
fn random_token() -> String {
    use std::process;
    let mix = |salt: u8| {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u8(salt);
        hasher.write_u32(process::id());
        hasher.write_u128(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        hasher.finish()
    };
    format!("{:016x}{:016x}", mix(1), mix(2))
}

/// Start the loopback HTTP server. Called once during app setup. A bind
/// failure (e.g. another instance owns the port) is logged, never fatal.
pub fn start(app: AppHandle) {
    let config = match resolve_config(&app) {
        Ok(config) => config,
        Err(e) => {
            log::warn!("local control API disabled: {e}");
            return;
        }
    };
    if !config.enabled {
        log::info!("local control API disabled by settings/env");
        return;
    }
    let port = config.port;
    let token = Arc::new(config.token);
    let token_path = config.token_path.clone();
    // A tiny retry lets a restarting instance reuse the port immediately.
    let mut listener = None;
    for attempt in 0..10 {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(l) => {
                listener = Some(l);
                break;
            }
            Err(e) if attempt == 0 => {
                log::warn!("local control API: port {port} busy ({e}); retrying…");
            }
            Err(_) => std::thread::sleep(Duration::from_millis(150)),
        }
    }
    let Some(listener) = listener else {
        log::error!("local control API: could not bind 127.0.0.1:{port}");
        return;
    };
    log::info!(
        "local control API listening on http://127.0.0.1:{port} (token: {})",
        token_path.display()
    );
    let shared = Arc::new(ServerState {
        app,
        token,
        port,
        started: Instant::now(),
        token_path,
    });
    let builder = std::thread::Builder::new().name("hivefield-api".to_string());
    if let Err(e) = builder.spawn(move || {
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    let state = shared.clone();
                    std::thread::spawn(move || {
                        if let Err(e) = handle_connection(&state, stream) {
                            log::debug!("local control API connection ended: {e}");
                        }
                    });
                }
                Err(e) => {
                    log::warn!("local control API accept failed: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }) {
        log::error!("failed to start the local control API thread: {e}");
    }
}

struct ServerState {
    app: AppHandle,
    token: Arc<String>,
    port: u16,
    started: Instant,
    token_path: PathBuf,
}

/// `hivefield --api-info`: resolve the URL/token without booting Tauri.
pub fn info_cli() -> Value {
    let config_dir = dirs::config_dir().map(|d| d.join(BUNDLE_IDENTIFIER));
    let token_path = config_dir.as_ref().map(|d| d.join("api-token"));
    let stored = config_dir
        .as_ref()
        .map(|d| settings::SettingsStore::from_path(d.join("settings.json")).read())
        .unwrap_or_default();
    let env_disabled = matches!(
        std::env::var("HIVEFIELD_API")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "0" | "false" | "off" | "no"
    );
    let enabled = !env_disabled
        && stored
            .get("apiEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
    let port = std::env::var("HIVEFIELD_API_PORT")
        .ok()
        .and_then(|p| p.trim().parse::<u16>().ok())
        .or_else(|| {
            stored
                .get("apiPort")
                .and_then(Value::as_u64)
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p != 0)
        })
        .unwrap_or(DEFAULT_PORT);
    let token = std::env::var("HIVEFIELD_API_TOKEN")
        .ok()
        .filter(|t| !t.trim().is_empty())
        .or_else(|| {
            token_path
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
        });
    json!({
        "enabled": enabled,
        "url": format!("http://127.0.0.1:{port}"),
        "port": port,
        "token": token,
        "tokenPath": token_path.map(|p| p.to_string_lossy().into_owned()),
        "authHeader": token.as_ref().map(|t| format!("Authorization: Bearer {t}")),
    })
}

// ---------------------------------------------------------------------------
// Minimal HTTP/1.1 server (one request per connection)
// ---------------------------------------------------------------------------

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Request {
    fn json(&self) -> Result<Value, ApiError> {
        if self.body.is_empty() {
            return Ok(Value::Object(Default::default()));
        }
        serde_json::from_slice(&self.body)
            .map_err(|e| ApiError::new(400, format!("invalid JSON body: {e}")))
    }

    fn query_str(&self, key: &str) -> Option<&str> {
        self.query.get(key).map(String::as_str)
    }

    fn query_bool(&self, key: &str) -> bool {
        matches!(
            self.query.get(key).map(|s| s.trim().to_ascii_lowercase()),
            Some(v) if v == "1" || v == "true" || v == "yes"
        )
    }

    fn window(&self) -> Option<String> {
        self.query.get("window").cloned()
    }
}

struct ApiError {
    status: u16,
    message: String,
}

impl ApiError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, message)
    }
}

fn handle_connection(state: &ServerState, mut stream: TcpStream) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let request = match read_request(&mut stream) {
        Ok(request) => request,
        Err(message) => {
            write_json(&mut stream, 400, &json!({ "ok": false, "error": message }))?;
            return Ok(());
        }
    };
    let (status, body) = dispatch(state, request);
    write_json(&mut stream, status, &body)
}

fn read_request(stream: &mut TcpStream) -> Result<Request, String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > 64 * 1024 {
            return Err("request headers too large".to_string());
        }
        let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("connection closed before headers".to_string());
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let head = std::str::from_utf8(&buf[..header_end]).map_err(|_| "invalid header bytes")?;
    let mut lines = head.split("\r\n");
    let request_line = lines.next().ok_or("missing request line")?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next().ok_or("missing method")?.to_string();
    let target = parts.next().ok_or("missing path")?.to_string();
    let (path, query) = parse_target(&target);
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }

    // Read the body, including bytes that arrived with the headers.
    let content_length = headers
        .get("content-length")
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > MAX_BODY_BYTES {
        return Err(format!("request body exceeds {MAX_BODY_BYTES} bytes"));
    }
    let mut body = buf[header_end + 4..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_length);
    Ok(Request {
        method,
        path,
        query,
        headers,
        body,
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn parse_target(target: &str) -> (String, HashMap<String, String>) {
    match target.split_once('?') {
        Some((path, query)) => (path.to_string(), parse_query(query)),
        None => (target.to_string(), HashMap::new()),
    }
}

fn parse_query(query: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(percent_decode(key), percent_decode(value));
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn write_json(stream: &mut TcpStream, status: u16, body: &Value) -> Result<(), String> {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        500 => "Internal Server Error",
        _ => "Error",
    };
    let text = body.to_string();
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Connection: close\r\n\r\n{text}",
        text.len()
    );
    stream
        .write_all(response.as_bytes())
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Routing
// ---------------------------------------------------------------------------

fn dispatch(state: &ServerState, request: Request) -> (u16, Value) {
    // DNS-rebinding guard: only answer requests addressed to loopback.
    if let Some(host) = request.headers.get("host") {
        let hostname = host.split(':').next().unwrap_or("").to_ascii_lowercase();
        if hostname != "127.0.0.1" && hostname != "localhost" && hostname != "[::1]" {
            return error_response(ApiError::new(
                403,
                "the hiveField API only accepts loopback Host headers",
            ));
        }
    }

    let public = matches!(
        (request.method.as_str(), request.path.as_str()),
        ("GET", "/v1/health")
    );
    if !public {
        if let Err(err) = check_auth(state, &request) {
            return error_response(err);
        }
    }

    match route(state, &request) {
        Ok(value) => (200, json!({ "ok": true, "data": value })),
        Err(err) => error_response(err),
    }
}

fn check_auth(state: &ServerState, request: &Request) -> Result<(), ApiError> {
    let header = request
        .headers
        .get("authorization")
        .map(String::as_str)
        .or_else(|| request.headers.get("x-api-token").map(String::as_str))
        .unwrap_or("");
    let supplied = header.strip_prefix("Bearer ").unwrap_or(header).trim();
    if supplied == state.token.as_str() {
        Ok(())
    } else {
        Err(ApiError::new(
            401,
            "missing or invalid API token (see `hivefield --api-info`)",
        ))
    }
}

fn error_response(err: ApiError) -> (u16, Value) {
    (err.status, json!({ "ok": false, "error": err.message }))
}

fn route(state: &ServerState, request: &Request) -> Result<Value, ApiError> {
    let app = &state.app;
    let segments: Vec<&str> = request
        .path
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let method = request.method.as_str();
    let window = request.window();
    let bridge = |action: &str, params: Value| -> Result<Value, ApiError> {
        app.state::<ApiBridge>()
            .call(app, window.as_deref(), action, params)
            .map_err(|e| ApiError::new(400, e))
    };

    match (method, segments.as_slice()) {
        ("GET", ["v1", "health"]) => Ok(json!({
            "name": "hivefield",
            "version": env!("CARGO_PKG_VERSION"),
            "apiVersion": 1,
            "ok": true,
        })),
        ("GET", ["v1", "info"]) => Ok(json!({
            "name": "hivefield",
            "version": env!("CARGO_PKG_VERSION"),
            "pid": std::process::id(),
            "url": format!("http://127.0.0.1:{}", state.port),
            "port": state.port,
            "uptimeSecs": state.started.elapsed().as_secs(),
            "tokenPath": state.token_path.to_string_lossy(),
            "windows": window_labels(app),
            "apiVersion": 1,
        })),
        ("GET", ["v1", "actions"]) => bridge("actions.list", json!({})),
        ("GET", ["v1", "diagnostics"]) => Ok(diagnostics::from_app(app)),
        ("POST", ["v1", "action"]) => {
            let body = request.json()?;
            let action = body
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.action is required"))?;
            let params = body.get("params").cloned().unwrap_or(Value::Null);
            bridge(action, params)
        }

        // ---- panes / tabs (frontend UI state) ----
        ("GET", ["v1", "state"]) => bridge("state.get", json!({})),
        ("GET", ["v1", "panes"]) => bridge("pane.list", json!({})),
        ("POST", ["v1", "panes"]) => {
            let body = request.json()?;
            bridge("pane.create", body)
        }
        ("GET", ["v1", "panes", id]) => bridge("pane.get", json!({ "panelId": id })),
        ("DELETE", ["v1", "panes", id]) => bridge("pane.close", json!({ "panelId": id })),
        ("POST", ["v1", "panes", id, "focus"]) => bridge("pane.focus", json!({ "panelId": id })),
        ("POST", ["v1", "panes", id, "split"]) => {
            let mut body = request.json()?;
            body["panelId"] = json!(id);
            bridge("pane.split", body)
        }
        ("POST", ["v1", "panes", id, "zoom"]) => bridge("pane.zoom", json!({ "panelId": id })),
        ("POST", ["v1", "panes", id, "fullscreen"]) => {
            bridge("pane.fullscreen", json!({ "panelId": id }))
        }
        ("POST", ["v1", "panes", id, "rename"]) => {
            let mut body = request.json()?;
            body["panelId"] = json!(id);
            bridge("pane.rename", body)
        }
        ("POST", ["v1", "panes", "cycle"]) => {
            let body = request.json()?;
            bridge("pane.cycle", body)
        }
        ("POST", ["v1", "panes", "move-focus"]) => {
            let body = request.json()?;
            bridge("pane.moveFocus", body)
        }

        // ---- PTY sessions (native) ----
        ("GET", ["v1", "sessions"]) => {
            let sessions = pty::sessions_info(&app.state::<PtyState>());
            Ok(serde_json::to_value(sessions).map_err(internal)?)
        }
        ("POST", ["v1", "sessions"]) => {
            let body = request.json()?;
            bridge("session.create", body)
        }
        ("GET", ["v1", "sessions", id]) => {
            let id = parse_id(id)?;
            pty::sessions_info(&app.state::<PtyState>())
                .into_iter()
                .find(|s| s.id == id)
                .and_then(|s| serde_json::to_value(s).ok())
                .map(Ok)
                .unwrap_or_else(|| Err(ApiError::not_found(format!("no session {id}"))))
        }
        ("DELETE", ["v1", "sessions", id]) => {
            let id = parse_id(id)?;
            bridge("session.close", json!({ "sessionId": id }))
        }
        ("POST", ["v1", "sessions", id, "input"]) => {
            let id = parse_id(id)?;
            let body = request.json()?;
            let data = body
                .get("data")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.data is required"))?;
            pty::write(&app.state::<PtyState>(), id, data).map_err(|e| map_io(id, e))?;
            Ok(json!({ "sessionId": id, "written": data.len() }))
        }
        ("POST", ["v1", "sessions", id, "key"]) => {
            let id = parse_id(id)?;
            let body = request.json()?;
            let key = body
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.key is required"))?;
            let bytes = key_sequence(key)
                .ok_or_else(|| ApiError::bad_request(format!("unknown key '{key}'")))?;
            pty::write(&app.state::<PtyState>(), id, bytes).map_err(|e| map_io(id, e))?;
            Ok(json!({ "sessionId": id, "key": key }))
        }
        ("POST", ["v1", "sessions", id, "resize"]) => {
            let id = parse_id(id)?;
            let body = request.json()?;
            let cols = body
                .get("cols")
                .and_then(Value::as_u64)
                .and_then(|v| u16::try_from(v).ok())
                .filter(|v| *v > 0)
                .ok_or_else(|| ApiError::bad_request("body.cols must be a positive integer"))?;
            let rows = body
                .get("rows")
                .and_then(Value::as_u64)
                .and_then(|v| u16::try_from(v).ok())
                .filter(|v| *v > 0)
                .ok_or_else(|| ApiError::bad_request("body.rows must be a positive integer"))?;
            pty::resize(&app.state::<PtyState>(), id, cols, rows).map_err(|e| map_io(id, e))?;
            Ok(json!({ "sessionId": id, "cols": cols, "rows": rows }))
        }
        ("GET", ["v1", "sessions", id, "output"]) => {
            let id = parse_id(id)?;
            let log = pty::output_log(&app.state::<PtyState>(), id).map_err(|e| map_io(id, e))?;
            let since = request
                .query_str("offset")
                .or_else(|| request.query_str("since"))
                .map(parse_offset)
                .transpose()?;
            let limit = request.query_str("limit").map(parse_limit).transpose()?;
            let mut chunk = log.read(since, limit);
            if request.query_bool("stripAnsi") || request.query_bool("strip") {
                chunk.data = strip_ansi(&chunk.data);
            }
            Ok(json!({
                "sessionId": id,
                "start": chunk.start,
                "next": chunk.next,
                "truncated": chunk.truncated,
                "data": chunk.data,
            }))
        }
        ("POST", ["v1", "sessions", id, "wait"]) => {
            let id = parse_id(id)?;
            let body = request.json()?;
            wait_for_output(app, id, &body)
        }

        // ---- settings ----
        ("GET", ["v1", "settings"]) => bridge("settings.get", json!({})),
        ("PUT", ["v1", "settings"]) => {
            let body = request.json()?;
            bridge("settings.set", body)
        }
        ("PATCH", ["v1", "settings"]) => {
            let body = request.json()?;
            bridge("settings.patch", body)
        }
        ("POST", ["v1", "settings", "reset"]) => bridge("settings.reset", json!({})),

        // ---- workspaces / layout ----
        ("GET", ["v1", "workspaces"]) => bridge("workspace.list", json!({})),
        ("POST", ["v1", "workspaces", "switch"]) => {
            let body = request.json()?;
            bridge("workspace.switch", body)
        }
        ("POST", ["v1", "workspaces", "rename"]) => {
            let body = request.json()?;
            bridge("workspace.rename", body)
        }
        ("GET", ["v1", "broadcast"]) => bridge("broadcast.get", json!({})),
        ("PUT", ["v1", "broadcast"]) => {
            let body = request.json()?;
            bridge("broadcast.set", body)
        }
        ("GET", ["v1", "sidebar"]) => bridge("sidebar.get", json!({})),
        ("PUT", ["v1", "sidebar"]) => {
            let body = request.json()?;
            bridge("sidebar.set", body)
        }

        // ---- git ----
        ("GET", ["v1", "git", "status"]) => {
            let dir = launch_dir(app, window.as_deref())?;
            Ok(serde_json::to_value(git::status(&dir)).map_err(internal)?)
        }
        ("GET", ["v1", "git", "log"]) => {
            let dir = launch_dir(app, window.as_deref())?;
            let limit = request
                .query_str("limit")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(50)
                .clamp(1, 500);
            Ok(serde_json::to_value(git::log(&dir, limit)).map_err(internal)?)
        }
        ("GET", ["v1", "git", "branches"]) => {
            let dir = launch_dir(app, window.as_deref())?;
            Ok(serde_json::to_value(git::branches(&dir)).map_err(internal)?)
        }
        ("POST", ["v1", "git", "stage"]) => {
            let dir = launch_dir(app, window.as_deref())?;
            let paths = string_array(&request.json()?, "paths")?;
            git::stage(&dir, &paths).map_err(ApiError::bad_request)?;
            invalidate_git(app, &dir);
            Ok(json!({ "staged": paths }))
        }
        ("POST", ["v1", "git", "unstage"]) => {
            let dir = launch_dir(app, window.as_deref())?;
            let paths = string_array(&request.json()?, "paths")?;
            git::unstage(&dir, &paths).map_err(ApiError::bad_request)?;
            invalidate_git(app, &dir);
            Ok(json!({ "unstaged": paths }))
        }
        ("POST", ["v1", "git", "discard"]) => {
            let dir = launch_dir(app, window.as_deref())?;
            let body = request.json()?;
            let paths = string_array(&body, "paths")?;
            let untracked = body
                .get("untracked")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            git::discard(&dir, &paths, untracked).map_err(ApiError::bad_request)?;
            invalidate_git(app, &dir);
            Ok(json!({ "discarded": paths, "untracked": untracked }))
        }
        ("POST", ["v1", "git", "commit"]) => {
            let dir = launch_dir(app, window.as_deref())?;
            let body = request.json()?;
            let message = body
                .get("message")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.message is required"))?;
            let amend = body.get("amend").and_then(Value::as_bool).unwrap_or(false);
            let stage_all = body
                .get("stageAll")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let output =
                git::commit(&dir, message, amend, stage_all).map_err(ApiError::bad_request)?;
            invalidate_git(app, &dir);
            Ok(json!({ "output": output }))
        }
        ("POST", ["v1", "git", "rollback"]) => {
            let dir = launch_dir(app, window.as_deref())?;
            let body = request.json()?;
            let commit = body
                .get("commit")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.commit is required"))?;
            let mode = body.get("mode").and_then(Value::as_str).unwrap_or("mixed");
            let output = git::rollback(&dir, commit, mode).map_err(ApiError::bad_request)?;
            invalidate_git(app, &dir);
            Ok(json!({ "output": output }))
        }
        ("POST", ["v1", "git", "checkout"]) => {
            let dir = launch_dir(app, window.as_deref())?;
            let body = request.json()?;
            let target = body
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.target is required"))?;
            let create = body.get("create").and_then(Value::as_bool).unwrap_or(false);
            let output = git::checkout(&dir, target, create).map_err(ApiError::bad_request)?;
            invalidate_git(app, &dir);
            Ok(json!({ "output": output }))
        }
        ("POST", ["v1", "git", "branch-delete"]) => {
            let dir = launch_dir(app, window.as_deref())?;
            let body = request.json()?;
            let name = body
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.name is required"))?;
            let force = body.get("force").and_then(Value::as_bool).unwrap_or(false);
            git::delete_branch(&dir, name, force).map_err(ApiError::bad_request)?;
            invalidate_git(app, &dir);
            Ok(json!({ "deleted": name }))
        }
        ("POST", ["v1", "git", "remote"]) => {
            let dir = launch_dir(app, window.as_deref())?;
            let body = request.json()?;
            let action = body
                .get("action")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.action is required"))?;
            let output = git::remote(&dir, action).map_err(ApiError::bad_request)?;
            invalidate_git(app, &dir);
            Ok(json!({ "output": output }))
        }

        // ---- files (scoped inside the window's launch directory) ----
        ("GET", ["v1", "files"]) => {
            let root = launch_dir(app, window.as_deref())?;
            let dir = crate::resolve_scoped_dir(&root, request.query_str("path"))
                .map_err(ApiError::bad_request)?;
            let mut entries = Vec::new();
            let read = std::fs::read_dir(&dir).map_err(|e| {
                ApiError::new(400, format!("failed to read {}: {e}", dir.display()))
            })?;
            for entry in read.flatten().take(5000) {
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                    continue;
                };
                entries.push(json!({
                    "name": name,
                    "path": entry.path().to_string_lossy(),
                    "isDir": file_type.is_dir(),
                    "isSymlink": file_type.is_symlink(),
                    "hidden": name.starts_with('.'),
                }));
            }
            entries.sort_by(|a, b| {
                let ad = a["isDir"].as_bool().unwrap_or(false);
                let bd = b["isDir"].as_bool().unwrap_or(false);
                bd.cmp(&ad).then_with(|| {
                    a["name"]
                        .as_str()
                        .unwrap_or("")
                        .to_lowercase()
                        .cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
                })
            });
            Ok(json!({ "path": dir.to_string_lossy(), "entries": entries }))
        }
        ("GET", ["v1", "files", "content"]) => {
            let root = launch_dir(app, window.as_deref())?;
            let path = request
                .query_str("path")
                .ok_or_else(|| ApiError::bad_request("query parameter 'path' is required"))?;
            let resolved =
                crate::resolve_scoped_path(&root, path).map_err(ApiError::bad_request)?;
            let content = std::fs::read_to_string(&resolved).map_err(|e| {
                ApiError::new(400, format!("failed to read {}: {e}", resolved.display()))
            })?;
            Ok(json!({
                "path": resolved.to_string_lossy(),
                "content": content,
            }))
        }
        ("PUT", ["v1", "files", "content"]) => {
            let root = launch_dir(app, window.as_deref())?;
            let body = request.json()?;
            let path = body
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.path is required"))?;
            let content = body
                .get("content")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.content is required"))?;
            let resolved =
                crate::resolve_scoped_path(&root, path).map_err(ApiError::bad_request)?;
            std::fs::write(&resolved, content).map_err(|e| {
                ApiError::new(400, format!("failed to write {}: {e}", resolved.display()))
            })?;
            Ok(json!({ "path": resolved.to_string_lossy(), "bytes": content.len() }))
        }
        ("GET", ["v1", "dir-exists"]) => {
            let path = request
                .query_str("path")
                .ok_or_else(|| ApiError::bad_request("query parameter 'path' is required"))?;
            Ok(json!({ "exists": Path::new(path).is_dir() }))
        }

        // ---- workspace store (raw layouts) ----
        ("GET", ["v1", "projects"]) => {
            let store = workspace::WorkspaceStore::load(app).map_err(internal)?;
            let mut projects: Vec<Value> = store
                .list()
                .into_iter()
                .map(|(cwd, doc)| {
                    json!({
                        "cwd": cwd,
                        "lastOpened": workspace::last_opened(&doc),
                        "exists": Path::new(&cwd).is_dir(),
                    })
                })
                .collect();
            projects.sort_by(|a, b| {
                b["lastOpened"]
                    .as_u64()
                    .unwrap_or(0)
                    .cmp(&a["lastOpened"].as_u64().unwrap_or(0))
            });
            Ok(Value::Array(projects))
        }
        ("GET", ["v1", "workspace"]) => {
            let cwd = request
                .query_str("cwd")
                .ok_or_else(|| ApiError::bad_request("query parameter 'cwd' is required"))?;
            let store = workspace::WorkspaceStore::load(app).map_err(internal)?;
            Ok(store.get(cwd))
        }
        ("PUT", ["v1", "workspace"]) => {
            let body = request.json()?;
            let cwd = body
                .get("cwd")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.cwd is required"))?;
            let layout = body.get("layout").cloned().unwrap_or(Value::Null);
            let store = workspace::WorkspaceStore::load(app).map_err(internal)?;
            store.set(cwd, &layout).map_err(internal)?;
            Ok(json!({ "cwd": cwd }))
        }
        ("DELETE", ["v1", "workspace"]) => {
            let cwd = request
                .query_str("cwd")
                .ok_or_else(|| ApiError::bad_request("query parameter 'cwd' is required"))?;
            let store = workspace::WorkspaceStore::load(app).map_err(internal)?;
            store.set(cwd, &Value::Null).map_err(internal)?;
            Ok(json!({ "cwd": cwd, "cleared": true }))
        }

        // ---- windows / notifications ----
        ("GET", ["v1", "windows"]) => Ok(window_details(app)),
        ("POST", ["v1", "windows"]) => {
            let body = request.json()?;
            let cwd = body.get("cwd").and_then(Value::as_str).map(str::to_string);
            let start_mode = body
                .get("startMode")
                .or_else(|| body.get("mode"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let label = windows::new_window(app, cwd, start_mode).map_err(ApiError::bad_request)?;
            Ok(json!({ "label": label }))
        }
        ("POST", ["v1", "notify"]) => {
            let body = request.json()?;
            let title = body
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("hiveField");
            let message = body
                .get("body")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::bad_request("body.body is required"))?;
            if body.get("desktop").and_then(Value::as_bool).unwrap_or(true) {
                notifications::notify_desktop(app.clone(), title.to_string(), message.to_string())
                    .map_err(ApiError::bad_request)?;
            }
            if body.get("ntfy").and_then(Value::as_bool).unwrap_or(false) {
                notifications::ntfy_send(app.clone(), title.to_string(), message.to_string())
                    .map_err(ApiError::bad_request)?;
            }
            Ok(json!({ "sent": true }))
        }
        _ => Err(ApiError::not_found(format!(
            "no route for {method} {}",
            request.path
        ))),
    }
}

fn parse_id(raw: &str) -> Result<u64, ApiError> {
    raw.parse::<u64>()
        .map_err(|_| ApiError::bad_request(format!("invalid numeric id '{raw}'")))
}

fn parse_offset(raw: &str) -> Result<u64, ApiError> {
    raw.parse::<u64>()
        .map_err(|_| ApiError::bad_request(format!("invalid offset '{raw}'")))
}

fn parse_limit(raw: &str) -> Result<usize, ApiError> {
    raw.parse::<usize>()
        .map(|n| n.clamp(1, 1024 * 1024))
        .map_err(|_| ApiError::bad_request(format!("invalid limit '{raw}'")))
}

fn internal<E: std::fmt::Display>(err: E) -> ApiError {
    ApiError::new(500, err.to_string())
}

fn map_io(id: u64, err: std::io::Error) -> ApiError {
    if err.kind() == std::io::ErrorKind::NotFound {
        ApiError::not_found(format!("no session {id}"))
    } else {
        ApiError::new(500, err.to_string())
    }
}

fn string_array(body: &Value, key: &str) -> Result<Vec<String>, ApiError> {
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

fn window_labels(app: &AppHandle) -> Vec<String> {
    let mut labels: Vec<String> = app.webview_windows().keys().cloned().collect();
    labels.sort();
    labels
}

fn window_details(app: &AppHandle) -> Value {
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
fn launch_dir(app: &AppHandle, window: Option<&str>) -> Result<PathBuf, ApiError> {
    let label = pick_window(app, window).map_err(ApiError::bad_request)?;
    if let Some(dir) = app.state::<windows::WindowState>().cwd_for(&label) {
        return Ok(dir);
    }
    workspace::resolve_cwd()
        .map(PathBuf::from)
        .map_err(|e| ApiError::new(500, e))
}

fn invalidate_git(app: &AppHandle, dir: &Path) {
    app.state::<git::GitCache>().invalidate(dir);
}

/// Named key sequences accepted by `POST /v1/sessions/:id/key`. Printable
/// text belongs in `/input`; this covers the control keys agents commonly
/// need to drive an interactive prompt.
fn key_sequence(key: &str) -> Option<&'static str> {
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
fn wait_for_output(app: &AppHandle, id: u64, body: &Value) -> Result<Value, ApiError> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decoding_handles_escapes() {
        assert_eq!(percent_decode("hello%20world"), "hello world");
        assert_eq!(percent_decode("a+b"), "a b");
        assert_eq!(percent_decode("%2Ftmp"), "/tmp");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn query_parsing_splits_pairs() {
        let q = parse_query("offset=12&strip=1&path=%2Ftmp");
        assert_eq!(q.get("offset").map(String::as_str), Some("12"));
        assert_eq!(q.get("strip").map(String::as_str), Some("1"));
        assert_eq!(q.get("path").map(String::as_str), Some("/tmp"));
    }

    #[test]
    fn ansi_stripping_keeps_plain_text() {
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m text"), "red text");
        assert_eq!(strip_ansi("\x1b]0;title\x07done"), "done");
        assert_eq!(strip_ansi("\x1b[2K\rprogress 10%"), "\rprogress 10%");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn named_keys_map_to_terminal_sequences() {
        assert_eq!(key_sequence("Enter"), Some("\r"));
        assert_eq!(key_sequence("Ctrl+C"), Some("\x03"));
        assert_eq!(key_sequence("up"), Some("\x1b[A"));
        assert_eq!(key_sequence("nonsense"), None);
    }

    #[test]
    fn tokens_are_32_hex_chars_and_unique() {
        let a = random_token();
        let b = random_token();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}
