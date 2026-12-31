//! Loopback-only HTTP/1.1 control API and embedded web dashboard for the
//! native app.
//!
//! The listener runs on `127.0.0.1` with an ephemeral port. Connection
//! threads parse HTTP, enforce loopback Host + bearer-token auth, serve the
//! embedded dashboard (`/` and `/web/*`), and forward `/api/*` requests to the
//! UI thread through the winit event-loop proxy ([`ProxyHandler`]). The app
//! answers in `ApplicationHandler::user_event` via a reply channel.
//!
//! Startup writes `<config>/dev.hivefield.terminal/native-api.json`
//! (`{ url, token, pid }`); a graceful exit removes it.

use std::collections::HashMap;
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use winit::event_loop::EventLoopProxy;

use crate::config;
use crate::layout::PaneId;
use crate::session::UserEvent;

pub const API_INFO_FILE: &str = "native-api.json";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 1024 * 1024;

const INDEX_HTML: &str = include_str!("../web/index.html");
// The legacy Tauri dashboard assets are copied into the crate and served at
// /web/*; the native page at `/` is self-contained and speaks /api/*.
const APP_CSS: &str = include_str!("../web/app.css");
const APP_JS: &str = include_str!("../web/app.js");

// ---------------------------------------------------------------------------
// Metadata and persisted API info
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiInfo {
    pub url: String,
    pub token: String,
    pub pid: u32,
}

/// `<config>/dev.hivefield.terminal/native-api.json`.
pub fn api_info_path() -> Option<PathBuf> {
    config::config_dir().map(|dir| dir.join(API_INFO_FILE))
}

/// Read the API info file if it exists and is valid JSON.
pub fn read_api_info(path: &Path) -> Option<ApiInfo> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Read the API info from the default config location.
pub fn read_default_api_info() -> Option<ApiInfo> {
    read_api_info(&api_info_path()?)
}

fn write_info_file(path: &Path, info: &ApiInfo) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(info).map_err(std::io::Error::other)?;
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).truncate(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        file.write_all(json.as_bytes())?;
        file.write_all(b"\n")?;
    }
    std::fs::rename(&tmp, path)
}

/// A fresh 64-hex-character bearer token from `/dev/urandom` (with a
/// time/pid/address based fallback when the device is unavailable).
pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    let ok = File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_ok();
    if !ok {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id();
        let stack = &bytes as *const _ as usize;
        for (i, chunk) in bytes.chunks_mut(8).enumerate() {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u128(nanos);
            h.write_u32(pid);
            h.write_usize(stack.wrapping_add(i));
            let v = h.finish();
            chunk.copy_from_slice(&v.to_le_bytes()[..chunk.len()]);
        }
    }
    let mut out = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

// ---------------------------------------------------------------------------
// Snapshots (pure builders, unit-testable without a window)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorktreeFileSnapshot {
    pub path: String,
    pub status: String,
    pub insertions: u32,
    pub deletions: u32,
}

impl WorktreeFileSnapshot {
    pub fn to_json(&self) -> Value {
        json!({
            "path": self.path,
            "status": self.status,
            "insertions": self.insertions,
            "deletions": self.deletions,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorktreeSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<PaneId>,
    pub path: String,
    pub repo: String,
    pub name: String,
    pub exists: bool,
    pub dirty: bool,
    pub stale: bool,
    pub kept: bool,
    pub files: u32,
    pub insertions: u32,
    pub deletions: u32,
    pub commits: u32,
    pub changed_files: Vec<WorktreeFileSnapshot>,
}

impl WorktreeSnapshot {
    pub fn to_json(&self) -> Value {
        let files: Vec<Value> = self
            .changed_files
            .iter()
            .map(WorktreeFileSnapshot::to_json)
            .collect();
        let mut v = json!({
            "path": self.path,
            "repo": self.repo,
            "name": self.name,
            "exists": self.exists,
            "dirty": self.dirty,
            "stale": self.stale,
            "kept": self.kept,
            "file_count": self.files,
            "files": files.clone(),
            "insertions": self.insertions,
            "deletions": self.deletions,
            "commits": self.commits,
            "diff": {
                "files": self.files,
                "insertions": self.insertions,
                "deletions": self.deletions,
            },
            "changed_files": files.clone(),
            "file_list": files,
        });
        if let Some(pane) = self.pane {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("pane".into(), json!(pane));
            }
        }
        v
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaneSnapshot {
    pub id: PaneId,
    pub title: String,
    pub tab: usize,
    pub cwd: Option<String>,
    pub cols: usize,
    pub rows: usize,
    pub active: bool,
    pub exited: bool,
    pub activity: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<WorktreeSnapshot>,
}

impl PaneSnapshot {
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "id": self.id,
            "title": self.title,
            "tab": self.tab,
            "cwd": self.cwd,
            "cols": self.cols,
            "rows": self.rows,
            "active": self.active,
            "exited": self.exited,
            "activity": self.activity,
        });
        if let Some(state) = &self.state {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("state".into(), Value::String(state.clone()));
            }
        }
        if let Some(worktree) = &self.worktree {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("worktree".into(), worktree.to_json());
            }
        }
        v
    }
}

pub fn panes_json(panes: &[PaneSnapshot]) -> Value {
    Value::Array(panes.iter().map(PaneSnapshot::to_json).collect())
}

pub fn worktrees_json(worktrees: &[WorktreeSnapshot]) -> Value {
    Value::Array(worktrees.iter().map(WorktreeSnapshot::to_json).collect())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabSnapshot {
    pub index: usize,
    pub title: String,
    pub active: bool,
    pub panes: Vec<PaneId>,
}

impl TabSnapshot {
    pub fn to_json(&self) -> Value {
        json!({
            "index": self.index,
            "title": self.title,
            "active": self.active,
            "panes": self.panes,
        })
    }
}

pub fn tabs_json(tabs: &[TabSnapshot]) -> Value {
    Value::Array(tabs.iter().map(TabSnapshot::to_json).collect())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatusSnapshot {
    pub version: String,
    pub backend: String,
    pub device: String,
    pub software: bool,
    pub theme: String,
    pub zoom: f32,
    pub font_size: f32,
    pub active_workspace: usize,
    pub tabs: usize,
    pub panes: usize,
    pub broadcast: bool,
    pub launch_dir: String,
}

impl StatusSnapshot {
    pub fn to_json(&self) -> Value {
        json!({
            "version": self.version,
            "backend": self.backend,
            "device": self.device,
            "software": self.software,
            "theme": self.theme,
            "zoom": self.zoom,
            "font_size": self.font_size,
            "active_workspace": self.active_workspace,
            "tabs": self.tabs,
            "panes": self.panes,
            "broadcast": self.broadcast,
            "launch_dir": self.launch_dir,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SettingsSnapshot {
    pub theme: String,
    pub zoom: f32,
    pub font_size: f32,
    pub font_family: Option<String>,
}

impl SettingsSnapshot {
    pub fn to_json(&self) -> Value {
        json!({
            "theme": self.theme,
            "zoom": self.zoom,
            "font_size": self.font_size,
            "font_family": self.font_family,
        })
    }
}

// ---------------------------------------------------------------------------
// Request / response types exchanged with the UI thread
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Status,
    Panes,
    Tabs,
    NewTab,
    SplitPane,
    ClosePane,
    Input,
    GetSettings,
    PatchSettings,
    Accessibility,
    Tasks,
    DispatchTasks,
    Worktrees,
    WorktreeCommit,
    WorktreeKeep,
    WorktreeLand,
    WorktreeRemove,
}

/// Decode one `application/x-www-form-urlencoded` query value (`+` is space,
/// `%XX` is a byte). Invalid escapes are kept literally.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| -> Option<u8> {
                    match b {
                        b'0'..=b'9' => Some(b - b'0'),
                        b'a'..=b'f' => Some(b - b'a' + 10),
                        b'A'..=b'F' => Some(b - b'A' + 10),
                        _ => None,
                    }
                };
                if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    out.push(hi << 4 | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Read one query-string parameter (`?cwd=%2Ftmp%2Fproject`).
pub fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(k) == key {
            return Some(percent_decode(v));
        }
    }
    None
}

pub enum RouteMatch {
    Found(Route),
    MethodNotAllowed(&'static [&'static str]),
    NotFound,
}

fn allow(method: &str, methods: &'static [&'static str], route: Route) -> RouteMatch {
    if methods.contains(&method) {
        RouteMatch::Found(route)
    } else {
        RouteMatch::MethodNotAllowed(methods)
    }
}

/// Route table for `/api/*` (method + path → handler route).
pub fn match_route(method: &str, path: &str) -> RouteMatch {
    match path {
        "/api/status" => allow(method, &["GET"], Route::Status),
        "/api/panes" => allow(method, &["GET"], Route::Panes),
        "/api/tabs" => match method {
            "GET" => RouteMatch::Found(Route::Tabs),
            "POST" => RouteMatch::Found(Route::NewTab),
            _ => RouteMatch::MethodNotAllowed(&["GET", "POST"]),
        },
        "/api/panes/split" => allow(method, &["POST"], Route::SplitPane),
        "/api/panes/close" => allow(method, &["POST"], Route::ClosePane),
        "/api/input" => allow(method, &["POST"], Route::Input),
        "/api/settings" => match method {
            "GET" => RouteMatch::Found(Route::GetSettings),
            "PATCH" => RouteMatch::Found(Route::PatchSettings),
            _ => RouteMatch::MethodNotAllowed(&["GET", "PATCH"]),
        },
        "/api/accessibility" => allow(method, &["GET"], Route::Accessibility),
        "/api/tasks" => allow(method, &["GET"], Route::Tasks),
        "/api/tasks/dispatch" => allow(method, &["POST"], Route::DispatchTasks),
        "/api/worktrees" => allow(method, &["GET"], Route::Worktrees),
        "/api/worktrees/commit" => allow(method, &["POST"], Route::WorktreeCommit),
        "/api/worktrees/keep" => allow(method, &["POST"], Route::WorktreeKeep),
        "/api/worktrees/land" => allow(method, &["POST"], Route::WorktreeLand),
        "/api/worktrees/remove" => allow(method, &["POST"], Route::WorktreeRemove),
        _ => RouteMatch::NotFound,
    }
}

/// Routes whose request body must be a JSON object.
fn route_takes_json(route: Route) -> bool {
    matches!(
        route,
        Route::SplitPane
            | Route::ClosePane
            | Route::Input
            | Route::PatchSettings
            | Route::DispatchTasks
            | Route::WorktreeCommit
            | Route::WorktreeKeep
            | Route::WorktreeLand
            | Route::WorktreeRemove
    )
}

#[derive(Clone, Debug)]
pub struct ApiRequest {
    pub route: Route,
    /// Original request metadata (useful for logging/tests).
    #[allow(dead_code)]
    pub method: String,
    #[allow(dead_code)]
    pub path: String,
    #[allow(dead_code)]
    pub query: String,
    pub body: Option<Value>,
}

#[derive(Clone, Debug)]
pub struct ApiResponse {
    pub status: u16,
    pub body: Value,
}

impl ApiResponse {
    pub fn ok(body: Value) -> Self {
        Self { status: 200, body }
    }
    pub fn error(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            body: json!({ "ok": false, "error": message.into() }),
        }
    }
}

/// Something that can answer a routed API request (the UI-thread proxy in the
/// app, a recording fake in tests).
pub trait ControlHandler: Send + Sync + 'static {
    fn handle(&self, request: ApiRequest) -> ApiResponse;
}

/// Forwards requests to the winit UI thread and waits for its reply.
pub struct ProxyHandler {
    proxy: EventLoopProxy<UserEvent>,
    next_id: AtomicU64,
}

impl ProxyHandler {
    pub fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self {
            proxy,
            next_id: AtomicU64::new(1),
        }
    }
}

impl ControlHandler for ProxyHandler {
    fn handle(&self, request: ApiRequest) -> ApiResponse {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx): (Sender<ApiResponse>, _) = mpsc::channel();
        if self
            .proxy
            .send_event(UserEvent::ApiRequest {
                id,
                request,
                reply: tx,
            })
            .is_err()
        {
            return ApiResponse::error(503, "app event loop is not available");
        }
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(response) => response,
            Err(_) => ApiResponse::error(504, "app did not answer in time"),
        }
    }
}

// ---------------------------------------------------------------------------
// HTTP parsing
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct RequestHead {
    pub method: String,
    /// Path without the query string.
    pub path: String,
    pub query: String,
    pub version: String,
    /// Header names lowercased; values trimmed.
    pub headers: HashMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HttpRequest {
    pub head: RequestHead,
    pub body: Vec<u8>,
}

/// Parse a request head (request line + header lines, without the blank line).
pub fn parse_head(block: &str) -> Result<RequestHead, String> {
    let mut lines = block.lines().map(|l| l.trim_end_matches('\r'));
    let start = lines.next().ok_or_else(|| "empty request".to_string())?;
    if start.trim().is_empty() {
        return Err("empty request line".into());
    }
    let mut parts = start.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| "missing method".to_string())?
        .to_string();
    let target = parts
        .next()
        .ok_or_else(|| "missing request target".to_string())?;
    let version = parts.next().unwrap_or("HTTP/1.1").to_string();
    if !version.starts_with("HTTP/") {
        return Err(format!("unsupported protocol: {version}"));
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };
    if !path.starts_with('/') {
        return Err(format!("request target must start with '/': {target}"));
    }
    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| format!("malformed header: {line}"))?;
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            return Err("empty header name".into());
        }
        headers.insert(name, value.trim().to_string());
    }
    Ok(RequestHead {
        method,
        path,
        query,
        version,
        headers,
    })
}

/// Locate the end of the header block: returns `(header_end, body_start)`.
fn find_header_end(raw: &[u8]) -> Option<(usize, usize)> {
    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
        return Some((pos, pos + 4));
    }
    raw.windows(2)
        .position(|w| w == b"\n\n")
        .map(|pos| (pos, pos + 2))
}

/// Parse a complete raw HTTP/1.1 request (head + body, honoring
/// `Content-Length`). Rejects oversized heads/bodies and truncated bodies.
pub fn parse_request(raw: &[u8]) -> Result<HttpRequest, String> {
    let (header_end, body_start) =
        find_header_end(raw).ok_or_else(|| "incomplete request head".to_string())?;
    if header_end > MAX_HEADER_BYTES {
        return Err("request head too large".into());
    }
    let head_text = std::str::from_utf8(&raw[..header_end])
        .map_err(|_| "request head is not UTF-8".to_string())?;
    let head = parse_head(head_text)?;
    let content_length = match head.headers.get("content-length") {
        Some(v) => v
            .parse::<usize>()
            .map_err(|_| "invalid Content-Length".to_string())?,
        None => 0,
    };
    if content_length > MAX_BODY_BYTES {
        return Err("request body too large".into());
    }
    let body = &raw[body_start..];
    if body.len() < content_length {
        return Err("incomplete request body".into());
    }
    Ok(HttpRequest {
        head,
        body: body[..content_length].to_vec(),
    })
}

// ---------------------------------------------------------------------------
// Auth and routing
// ---------------------------------------------------------------------------

/// True when the Host header names a loopback authority (DNS-rebinding
/// guard). A missing Host header is allowed (HTTP/1.0 clients).
pub fn host_allowed(host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    let name = if let Some(rest) = host.strip_prefix('[') {
        // [::1]:port
        match rest.split_once(']') {
            Some((inside, _)) => format!("[{inside}]"),
            None => return false,
        }
    } else {
        host.split(':').next().unwrap_or("").to_string()
    };
    matches!(name.as_str(), "127.0.0.1" | "localhost" | "[::1]")
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Check `Authorization: Bearer <token>`.
pub fn token_authorized(headers: &HashMap<String, String>, token: &str) -> bool {
    let Some(value) = headers.get("authorization") else {
        return false;
    };
    let Some((scheme, presented)) = value.split_once(' ') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return false;
    }
    if token.is_empty() {
        return false;
    }
    constant_time_eq(presented.trim().as_bytes(), token.as_bytes())
}

// ---------------------------------------------------------------------------
// HTTP responses
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    /// Extra headers (e.g. `WWW-Authenticate`, `Allow`).
    pub headers: Vec<(String, String)>,
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "OK",
    }
}

impl HttpResponse {
    pub fn json(status: u16, body: &Value) -> Self {
        let bytes = serde_json::to_vec(body)
            .unwrap_or_else(|_| b"{\"ok\":false,\"error\":\"serialization failed\"}".to_vec());
        Self {
            status,
            content_type: "application/json; charset=utf-8".into(),
            body: bytes,
            headers: Vec::new(),
        }
    }
    pub fn html(status: u16, html: &str) -> Self {
        Self {
            status,
            content_type: "text/html; charset=utf-8".into(),
            body: html.as_bytes().to_vec(),
            headers: Vec::new(),
        }
    }
    pub fn asset(status: u16, content_type: &str, body: &str) -> Self {
        Self {
            status,
            content_type: content_type.into(),
            body: body.as_bytes().to_vec(),
            headers: Vec::new(),
        }
    }
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut head = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n",
            self.status,
            reason_phrase(self.status),
            self.content_type,
            self.body.len()
        );
        if self.content_type.starts_with("application/json") {
            head.push_str("Cache-Control: no-store\r\n");
        }
        for (k, v) in &self.headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        let mut out = head.into_bytes();
        out.extend_from_slice(&self.body);
        out
    }
}

fn error_json(status: u16, message: &str) -> HttpResponse {
    HttpResponse::json(status, &json!({ "ok": false, "error": message }))
}

/// Parse the JSON body for a route that needs an object. Returns a 400
/// response on malformed or non-object JSON.
fn parse_json_body(body: &[u8]) -> Result<Value, HttpResponse> {
    if body.is_empty() {
        return Err(error_json(400, "missing JSON body"));
    }
    let value: Value =
        serde_json::from_slice(body).map_err(|e| error_json(400, &format!("invalid JSON: {e}")))?;
    if !value.is_object() {
        return Err(error_json(400, "JSON body must be an object"));
    }
    Ok(value)
}

/// Full request pipeline: Host guard, static assets, auth, routing, JSON body
/// parsing, and delegation of `/api/*` to `handler`.
pub fn process_request(
    request: &HttpRequest,
    token: &str,
    handler: &dyn ControlHandler,
) -> HttpResponse {
    let head = &request.head;
    if let Some(host) = head.headers.get("host") {
        if !host_allowed(host) {
            return error_json(403, "forbidden Host header");
        }
    }

    if head.method == "GET" {
        match head.path.as_str() {
            "/" | "/index.html" => {
                return HttpResponse::html(200, INDEX_HTML).with_header(
                    "Content-Security-Policy",
                    "default-src 'self'; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:",
                );
            }
            "/web/app.css" | "/app.css" => {
                return HttpResponse::asset(200, "text/css; charset=utf-8", APP_CSS)
            }
            "/web/app.js" | "/app.js" => {
                return HttpResponse::asset(200, "application/javascript; charset=utf-8", APP_JS)
            }
            _ => {}
        }
    }

    if head.path == "/api" || head.path.starts_with("/api/") {
        if !token_authorized(&head.headers, token) {
            return error_json(401, "missing or invalid bearer token")
                .with_header("WWW-Authenticate", "Bearer");
        }
        let route = match match_route(&head.method, &head.path) {
            RouteMatch::Found(route) => route,
            RouteMatch::MethodNotAllowed(allowed) => {
                return error_json(405, "method not allowed")
                    .with_header("Allow", &allowed.join(", "));
            }
            RouteMatch::NotFound => return error_json(404, "unknown route"),
        };
        let body = if route_takes_json(route) {
            match parse_json_body(&request.body) {
                Ok(value) => Some(value),
                Err(response) => return response,
            }
        } else {
            None
        };
        let api_request = ApiRequest {
            route,
            method: head.method.clone(),
            path: head.path.clone(),
            query: head.query.clone(),
            body,
        };
        let response = handler.handle(api_request);
        return HttpResponse::json(response.status, &response.body);
    }

    error_json(404, "not found")
}

// ---------------------------------------------------------------------------
// Server
// ---------------------------------------------------------------------------

/// Read one HTTP request from a connection (bounded by header/body limits and
/// a read timeout).
fn read_http_request(stream: &mut TcpStream) -> Result<HttpRequest, HttpResponse> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let (header_end, body_start) = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err(error_json(413, "request head too large"));
        }
        match stream.read(&mut tmp) {
            Ok(0) => {
                return Err(error_json(
                    400,
                    "connection closed before request was complete",
                ))
            }
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(error_json(400, "could not read request")),
        }
    };
    let head_text = match std::str::from_utf8(&buf[..header_end]) {
        Ok(text) => text,
        Err(_) => return Err(error_json(400, "request head is not UTF-8")),
    };
    let head = parse_head(head_text).map_err(|e| error_json(400, &e))?;
    let content_length = match head.headers.get("content-length") {
        Some(v) => v
            .parse::<usize>()
            .map_err(|_| error_json(400, "invalid Content-Length"))?,
        None => 0,
    };
    if content_length > MAX_BODY_BYTES {
        return Err(error_json(413, "request body too large"));
    }
    while buf.len() < body_start + content_length {
        match stream.read(&mut tmp) {
            Ok(0) => return Err(error_json(400, "incomplete request body")),
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(error_json(400, "could not read request body")),
        }
    }
    buf.truncate(body_start + content_length);
    parse_request(&buf).map_err(|e| error_json(400, &e))
}

fn handle_connection(mut stream: TcpStream, token: &str, handler: &dyn ControlHandler) {
    let response = match read_http_request(&mut stream) {
        Ok(request) => process_request(&request, token, handler),
        Err(response) => response,
    };
    let _ = stream.write_all(&response.to_bytes());
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

/// Handle to the running server. Dropping or calling [`stop`](Self::stop)
/// stops the accept loop and removes the API info file.
pub struct ServerHandle {
    pub info: ApiInfo,
    #[allow(dead_code)]
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    info_path: Option<PathBuf>,
}

impl ServerHandle {
    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        if let Some(path) = &self.info_path {
            let _ = std::fs::remove_file(path);
        }
    }

    pub fn stop(mut self) {
        self.shutdown();
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Start the API server with a fresh token, writing the API info file at the
/// default config location.
pub fn start<H: ControlHandler>(handler: Arc<H>) -> std::io::Result<ServerHandle> {
    start_with(handler, random_token(), api_info_path())
}

/// Start the API server with an explicit token and optional info-file path.
pub fn start_with<H: ControlHandler>(
    handler: Arc<H>,
    token: String,
    info_path: Option<PathBuf>,
) -> std::io::Result<ServerHandle> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let info = ApiInfo {
        url: format!("http://127.0.0.1:{}", addr.port()),
        token: token.clone(),
        pid: std::process::id(),
    };
    if let Some(path) = &info_path {
        write_info_file(path, &info)?;
    }

    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let handler: Arc<dyn ControlHandler> = handler;
    let thread_token = token;
    let join = std::thread::Builder::new()
        .name("control-api".into())
        .spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _peer)) => {
                        let handler = handler.clone();
                        let token = thread_token.clone();
                        let _ = std::thread::Builder::new()
                            .name("control-api-conn".into())
                            .spawn(move || {
                                handle_connection(stream, &token, handler.as_ref());
                            });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        })?;

    Ok(ServerHandle {
        info,
        addr,
        stop,
        join: Some(join),
        info_path,
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn req(raw: &str) -> HttpRequest {
        parse_request(raw.as_bytes()).expect("parse request")
    }

    fn header_value(response: &HttpResponse, name: &str) -> Option<String> {
        response
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }

    fn body_json(response: &HttpResponse) -> Value {
        serde_json::from_slice(&response.body).expect("json body")
    }

    struct RecordingHandler {
        seen: Mutex<Vec<ApiRequest>>,
    }

    impl RecordingHandler {
        fn new() -> Self {
            Self {
                seen: Mutex::new(Vec::new()),
            }
        }
        fn seen(&self) -> Vec<ApiRequest> {
            self.seen.lock().unwrap().clone()
        }
    }

    impl ControlHandler for RecordingHandler {
        fn handle(&self, request: ApiRequest) -> ApiResponse {
            let route = request.route;
            self.seen.lock().unwrap().push(request);
            match route {
                Route::Status => ApiResponse::ok(json!({ "ok": true, "route": "status" })),
                Route::Panes => ApiResponse::ok(json!({ "ok": true, "route": "panes" })),
                Route::Tabs => ApiResponse::ok(json!({ "ok": true, "route": "tabs" })),
                Route::NewTab => ApiResponse::ok(json!({ "ok": true, "route": "new-tab" })),
                Route::SplitPane => ApiResponse::ok(json!({ "ok": true, "route": "split" })),
                Route::ClosePane => ApiResponse::ok(json!({ "ok": true, "route": "close" })),
                Route::Input => ApiResponse::ok(json!({ "ok": true, "route": "input" })),
                Route::GetSettings => {
                    ApiResponse::ok(json!({ "ok": true, "route": "get-settings" }))
                }
                Route::PatchSettings => {
                    ApiResponse::ok(json!({ "ok": true, "route": "patch-settings" }))
                }
                Route::Accessibility => {
                    ApiResponse::ok(json!({ "ok": true, "route": "accessibility" }))
                }
                Route::Tasks => ApiResponse::ok(json!({ "ok": true, "route": "tasks" })),
                Route::DispatchTasks => {
                    ApiResponse::ok(json!({ "ok": true, "route": "dispatch-tasks" }))
                }
                Route::Worktrees => ApiResponse::ok(json!({ "ok": true, "route": "worktrees" })),
                Route::WorktreeCommit => {
                    ApiResponse::ok(json!({ "ok": true, "route": "worktree-commit" }))
                }
                Route::WorktreeKeep => {
                    ApiResponse::ok(json!({ "ok": true, "route": "worktree-keep" }))
                }
                Route::WorktreeLand => {
                    ApiResponse::ok(json!({ "ok": true, "route": "worktree-land" }))
                }
                Route::WorktreeRemove => {
                    ApiResponse::ok(json!({ "ok": true, "route": "worktree-remove" }))
                }
            }
        }
    }

    #[test]
    fn parses_method_path_query_headers_and_body() {
        let raw = "POST /api/input?pretty=1 HTTP/1.1\r\nHost: 127.0.0.1:4777\r\nAuthorization: Bearer abc\r\nContent-Type: application/json\r\nContent-Length: 15\r\n\r\n{\"data\":\"hi\\r\"}";
        let r = req(raw);
        assert_eq!(r.head.method, "POST");
        assert_eq!(r.head.path, "/api/input");
        assert_eq!(r.head.query, "pretty=1");
        assert_eq!(r.head.version, "HTTP/1.1");
        assert_eq!(
            r.head.headers.get("host").map(String::as_str),
            Some("127.0.0.1:4777")
        );
        assert_eq!(
            r.head.headers.get("authorization").map(String::as_str),
            Some("Bearer abc")
        );
        assert_eq!(r.body, b"{\"data\":\"hi\\r\"}");
    }

    #[test]
    fn parses_get_without_body_and_rejects_malformed_requests() {
        let r = req("GET /api/status HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(r.head.method, "GET");
        assert_eq!(r.head.path, "/api/status");
        assert!(r.body.is_empty());
        assert!(
            parse_request(b"GET / HTTP/1.1\r\nHost: x\r\n").is_err(),
            "missing terminator"
        );
        assert!(
            parse_request(b"GET nope HTTP/1.1\r\n\r\n").is_err(),
            "target must be absolute-path"
        );
        assert!(
            parse_request(b"GET / HTTP/1.1\r\nBadHeader\r\n\r\n").is_err(),
            "malformed header"
        );
        assert!(
            parse_request(b"POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\nab").is_err(),
            "truncated body"
        );
        assert!(parse_request(b"POST / HTTP/1.1\r\nContent-Length: nope\r\n\r\n").is_err());
        assert!(
            parse_request(b"GET / HTTP/1.1\r\nContent-Length: 2\r\n\r\nabcdef").is_ok(),
            "extra bytes ignored"
        );
    }

    #[test]
    fn auth_requires_the_exact_bearer_token() {
        let mut headers = HashMap::new();
        assert!(!token_authorized(&headers, "secret"));
        headers.insert("authorization".into(), "Bearer wrong".into());
        assert!(!token_authorized(&headers, "secret"));
        headers.insert("authorization".into(), "Bearer secret".into());
        assert!(token_authorized(&headers, "secret"));
        headers.insert("authorization".into(), "bearer secret".into());
        assert!(token_authorized(&headers, "secret"));
        headers.insert("authorization".into(), "Basic secret".into());
        assert!(!token_authorized(&headers, "secret"));
        headers.insert("authorization".into(), "Bearer secret-extra".into());
        assert!(!token_authorized(&headers, "secret"));
        assert!(!token_authorized(&headers, ""));
    }

    #[test]
    fn host_guard_accepts_only_loopback() {
        assert!(host_allowed("127.0.0.1:4777"));
        assert!(host_allowed("127.0.0.1"));
        assert!(host_allowed("localhost:1234"));
        assert!(host_allowed("[::1]:1234"));
        assert!(!host_allowed("evil.example:4777"));
        assert!(!host_allowed("127.0.0.1.evil.example"));
        assert!(!host_allowed(""));
    }

    #[test]
    fn query_param_decodes_percent_and_plus() {
        assert_eq!(
            query_param("cwd=%2Ftmp%2Fmy+project&x=1", "cwd").as_deref(),
            Some("/tmp/my project")
        );
        assert_eq!(
            query_param("a=1&b=two%20words", "b").as_deref(),
            Some("two words")
        );
        assert_eq!(query_param("flag&b=", "flag").as_deref(), Some(""));
        assert_eq!(query_param("", "cwd"), None);
        assert_eq!(query_param("bad=%zz", "bad").as_deref(), Some("%zz"));
    }

    #[test]
    fn routing_returns_expected_json_status_codes() {
        let handler = RecordingHandler::new();
        let token = "tok";

        // Public dashboard and assets.
        let home = process_request(
            &req("GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"),
            token,
            &handler,
        );
        assert_eq!(home.status, 200);
        assert!(home.content_type.starts_with("text/html"));
        assert!(!home.body.is_empty());
        let css = process_request(&req("GET /web/app.css HTTP/1.1\r\n\r\n"), token, &handler);
        assert_eq!(css.status, 200);
        assert!(css.content_type.starts_with("text/css"));

        // Missing/wrong token -> 401 (including unknown API routes).
        for raw in [
            "GET /api/status HTTP/1.1\r\n\r\n",
            "GET /api/status HTTP/1.1\r\nAuthorization: Bearer nope\r\n\r\n",
            "GET /api/unknown HTTP/1.1\r\n\r\n",
        ] {
            let r = process_request(&req(raw), token, &handler);
            assert_eq!(r.status, 401, "{raw}");
            assert_eq!(body_json(&r)["ok"], false);
            assert!(header_value(&r, "WWW-Authenticate").is_some());
        }

        // Unknown route / wrong method / bad JSON / bad Host.
        let unknown = process_request(
            &req("GET /api/nope HTTP/1.1\r\nAuthorization: Bearer tok\r\n\r\n"),
            token,
            &handler,
        );
        assert_eq!(unknown.status, 404);
        let bad_method = process_request(
            &req("DELETE /api/status HTTP/1.1\r\nAuthorization: Bearer tok\r\n\r\n"),
            token,
            &handler,
        );
        assert_eq!(bad_method.status, 405);
        assert!(header_value(&bad_method, "Allow").is_some());
        let bad_json = process_request(
            &req("POST /api/input HTTP/1.1\r\nAuthorization: Bearer tok\r\nContent-Length: 5\r\n\r\n{oops"),
            token,
            &handler,
        );
        assert_eq!(bad_json.status, 400);
        let array_json = process_request(
            &req("POST /api/input HTTP/1.1\r\nAuthorization: Bearer tok\r\nContent-Length: 2\r\n\r\n[]"),
            token,
            &handler,
        );
        assert_eq!(array_json.status, 400);
        let missing_body = process_request(
            &req("POST /api/panes/split HTTP/1.1\r\nAuthorization: Bearer tok\r\n\r\n"),
            token,
            &handler,
        );
        assert_eq!(missing_body.status, 400);
        let bad_host = process_request(
            &req("GET /api/status HTTP/1.1\r\nHost: evil.example\r\nAuthorization: Bearer tok\r\n\r\n"),
            token,
            &handler,
        );
        assert_eq!(bad_host.status, 403);
        let unknown_public =
            process_request(&req("GET /nothing HTTP/1.1\r\n\r\n"), token, &handler);
        assert_eq!(unknown_public.status, 404);

        // Valid routes reach the handler with parsed bodies.
        let cases = [
            ("GET", "/api/status", "", "status"),
            ("GET", "/api/panes", "", "panes"),
            ("GET", "/api/tabs", "", "tabs"),
            ("POST", "/api/tabs", "", "new-tab"),
            (
                "POST",
                "/api/panes/split",
                "{\"axis\":\"horizontal\"}",
                "split",
            ),
            ("POST", "/api/panes/close", "{\"pane\":1}", "close"),
            ("POST", "/api/input", "{\"data\":\"ls\\r\"}", "input"),
            ("GET", "/api/settings", "", "get-settings"),
            (
                "PATCH",
                "/api/settings",
                "{\"zoom\":1.25}",
                "patch-settings",
            ),
            ("GET", "/api/accessibility", "", "accessibility"),
            ("GET", "/api/tasks?cwd=%2Ftmp%2Fproject", "", "tasks"),
            (
                "POST",
                "/api/tasks/dispatch",
                "{\"mode\":\"codex\"}",
                "dispatch-tasks",
            ),
            ("GET", "/api/worktrees", "", "worktrees"),
            (
                "POST",
                "/api/worktrees/commit",
                "{\"pane\":1,\"message\":\"x\"}",
                "worktree-commit",
            ),
            (
                "POST",
                "/api/worktrees/keep",
                "{\"pane\":1}",
                "worktree-keep",
            ),
            (
                "POST",
                "/api/worktrees/land",
                "{\"pane\":1}",
                "worktree-land",
            ),
            (
                "POST",
                "/api/worktrees/remove",
                "{\"pane\":1}",
                "worktree-remove",
            ),
        ];
        for (method, path, body, route) in cases {
            let raw = format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:1234\r\nAuthorization: Bearer tok\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let response = process_request(&req(&raw), token, &handler);
            assert_eq!(response.status, 200, "{method} {path}");
            assert_eq!(body_json(&response)["route"], route, "{method} {path}");
        }
        let seen = handler.seen();
        assert_eq!(seen.len(), 17);
        let split = seen.iter().find(|r| r.route == Route::SplitPane).unwrap();
        assert_eq!(split.body.as_ref().unwrap()["axis"], "horizontal");
        let tasks = seen.iter().find(|r| r.route == Route::Tasks).unwrap();
        assert_eq!(
            query_param(&tasks.query, "cwd").as_deref(),
            Some("/tmp/project")
        );
        let patch = seen
            .iter()
            .find(|r| r.route == Route::PatchSettings)
            .unwrap();
        assert_eq!(patch.body.as_ref().unwrap()["zoom"], 1.25);
    }

    #[test]
    fn snapshot_builders_emit_the_documented_json_shape() {
        let pane = PaneSnapshot {
            id: 3,
            title: "shell".into(),
            tab: 0,
            cwd: Some("/tmp".into()),
            cols: 80,
            rows: 24,
            active: true,
            exited: false,
            activity: true,
            state: Some("running".into()),
            worktree: None,
        };
        let v = pane.to_json();
        assert_eq!(v["id"], 3);
        assert_eq!(v["title"], "shell");
        assert_eq!(v["tab"], 0);
        assert_eq!(v["cwd"], "/tmp");
        assert_eq!(v["cols"], 80);
        assert_eq!(v["rows"], 24);
        assert_eq!(v["active"], true);
        assert_eq!(v["exited"], false);
        assert_eq!(v["activity"], true);
        assert_eq!(v["state"], "running");
        assert!(pane.to_json().is_object());
        // Optional state/worktree are omitted when absent.
        let pane2 = PaneSnapshot {
            state: None,
            ..pane.clone()
        };
        assert!(pane2.to_json().get("state").is_none());
        assert!(pane2.to_json().get("worktree").is_none());
        let wt = WorktreeSnapshot {
            pane: Some(3),
            path: "/tmp/wt".into(),
            repo: "/tmp/repo".into(),
            name: "wt".into(),
            exists: true,
            dirty: true,
            stale: false,
            kept: false,
            files: 1,
            insertions: 4,
            deletions: 1,
            commits: 2,
            changed_files: vec![WorktreeFileSnapshot {
                path: "a.txt".into(),
                status: "M".into(),
                insertions: 4,
                deletions: 1,
            }],
        };
        let wv = wt.to_json();
        assert_eq!(wv["path"], "/tmp/wt");
        assert_eq!(wv["diff"]["files"], 1);
        assert_eq!(wv["diff"]["insertions"], 4);
        assert_eq!(wv["changed_files"][0]["path"], "a.txt");
        assert_eq!(wv["files"][0]["path"], "a.txt");
        assert_eq!(wv["file_count"], 1);
        let pane3 = PaneSnapshot {
            worktree: Some(wt),
            ..pane.clone()
        };
        assert_eq!(pane3.to_json()["worktree"]["name"], "wt");
        assert_eq!(
            panes_json(&[pane.clone(), pane2]).as_array().unwrap().len(),
            2
        );

        let tab = TabSnapshot {
            index: 1,
            title: "dev".into(),
            active: true,
            panes: vec![3, 4],
        };
        assert_eq!(
            tab.to_json(),
            json!({ "index": 1, "title": "dev", "active": true, "panes": [3, 4] })
        );
        assert_eq!(tabs_json(&[tab]).as_array().unwrap().len(), 1);

        let status = StatusSnapshot {
            version: "0.2.0".into(),
            backend: "vulkan".into(),
            device: "SwiftShader".into(),
            software: true,
            theme: "Hive Dark".into(),
            zoom: 1.0,
            font_size: 15.0,
            active_workspace: 0,
            tabs: 1,
            panes: 2,
            broadcast: false,
            launch_dir: "/tmp".into(),
        };
        let s = status.to_json();
        for key in [
            "version",
            "backend",
            "device",
            "software",
            "theme",
            "zoom",
            "font_size",
            "active_workspace",
            "tabs",
            "panes",
            "broadcast",
            "launch_dir",
        ] {
            assert!(s.get(key).is_some(), "missing status key {key}");
        }
        assert_eq!(s["tabs"], 1);
        assert_eq!(s["panes"], 2);

        let settings = SettingsSnapshot {
            theme: "Nord".into(),
            zoom: 1.25,
            font_size: 16.0,
            font_family: None,
        };
        assert_eq!(settings.to_json()["font_family"], Value::Null);
        let response = ApiResponse::error(400, "bad");
        assert_eq!(response.status, 400);
        assert_eq!(response.body["ok"], false);
        assert_eq!(response.body["error"], "bad");
    }

    fn temp_info_path(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hivefield-api-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(API_INFO_FILE)
    }

    fn http_roundtrip(addr: SocketAddr, raw: &str) -> (u16, String, String) {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(raw.as_bytes()).unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        let text = String::from_utf8_lossy(&response).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").expect("http response split");
        let status = head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u16>()
            .unwrap();
        (status, head.to_string(), body.to_string())
    }

    #[test]
    fn server_roundtrips_real_http_and_writes_and_removes_api_info() {
        let info_path = temp_info_path("roundtrip");
        let handler = Arc::new(RecordingHandler::new());
        let server = start_with(
            handler.clone(),
            "test-token".into(),
            Some(info_path.clone()),
        )
        .expect("start");
        assert!(server.addr.ip().is_loopback());
        assert_ne!(server.addr.port(), 0);

        // Info file is written with url/token/pid.
        let info = read_api_info(&info_path).expect("api info written");
        assert_eq!(info.url, format!("http://127.0.0.1:{}", server.addr.port()));
        assert_eq!(info.token, "test-token");
        assert_eq!(info.pid, std::process::id());
        assert_eq!(info, server.info);

        // Public dashboard.
        let (status, head, body) = http_roundtrip(
            server.addr,
            "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        );
        assert_eq!(status, 200);
        assert!(head.to_ascii_lowercase().contains("text/html"));
        assert!(body.to_lowercase().contains("<!doctype html"));

        // Unauthorized API call.
        let (status, _, body) = http_roundtrip(
            server.addr,
            "GET /api/status HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        );
        assert_eq!(status, 401);
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["ok"], false);

        // Authorized GET.
        let (status, _, body) = http_roundtrip(
            server.addr,
            "GET /api/status HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-token\r\nConnection: close\r\n\r\n",
        );
        assert_eq!(status, 200);
        let json: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["route"], "status");

        // Authorized POST with a JSON body.
        let payload = "{\"data\":\"echo hi\\r\"}";
        let raw = format!(
            "POST /api/input HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-token\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        let (status, _, body) = http_roundtrip(server.addr, &raw);
        assert_eq!(status, 200);
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["route"],
            "input"
        );

        // Malformed JSON body over the wire.
        let payload = "{not json";
        let raw = format!(
            "POST /api/input HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-token\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        let (status, _, body) = http_roundtrip(server.addr, &raw);
        assert_eq!(status, 400);
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["ok"], false);

        // Unknown route with auth -> 404 JSON.
        let (status, _, body) = http_roundtrip(
            server.addr,
            "GET /api/does-not-exist HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer test-token\r\nConnection: close\r\n\r\n",
        );
        assert_eq!(status, 404);
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["ok"], false);

        let seen = handler.seen();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].route, Route::Status);
        assert_eq!(seen[1].route, Route::Input);
        assert_eq!(seen[1].body.as_ref().unwrap()["data"], "echo hi\r");

        // Stopping removes the info file.
        let info_path_for_check = info_path.clone();
        server.stop();
        assert!(!info_path_for_check.exists(), "info file removed on stop");
        let _ = std::fs::remove_dir_all(info_path.parent().unwrap());
    }

    #[test]
    fn server_rejects_oversized_or_non_loopback_host_requests() {
        let info_path = temp_info_path("host");
        let handler = Arc::new(RecordingHandler::new());
        let server = start_with(handler, "tok".into(), Some(info_path.clone())).expect("start");
        let (status, _, _) = http_roundtrip(
            server.addr,
            "GET /api/status HTTP/1.1\r\nHost: evil.example\r\nAuthorization: Bearer tok\r\nConnection: close\r\n\r\n",
        );
        assert_eq!(status, 403);
        let big = format!(
            "POST /api/input HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        let (status, _, _) = http_roundtrip(server.addr, &big);
        assert_eq!(status, 413);
        server.stop();
        let _ = std::fs::remove_dir_all(info_path.parent().unwrap());
    }

    #[test]
    fn random_tokens_are_long_hex_and_unique() {
        let a = random_token();
        let b = random_token();
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }
}
