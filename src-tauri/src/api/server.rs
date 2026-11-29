use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::AppHandle;

use crate::settings;

use super::config::{resolve_config, BUNDLE_IDENTIFIER, DEFAULT_PORT, MAX_BODY_BYTES};
use super::routes::route;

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

pub(crate) struct ServerState {
    pub(crate) app: AppHandle,
    pub(crate) token: Arc<String>,
    pub(crate) port: u16,
    pub(crate) started: Instant,
    pub(crate) token_path: PathBuf,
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

pub(crate) struct Request {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) query: HashMap<String, String>,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) body: Vec<u8>,
}

impl Request {
    pub(crate) fn json(&self) -> Result<Value, ApiError> {
        if self.body.is_empty() {
            return Ok(Value::Object(Default::default()));
        }
        serde_json::from_slice(&self.body)
            .map_err(|e| ApiError::new(400, format!("invalid JSON body: {e}")))
    }

    pub(crate) fn query_str(&self, key: &str) -> Option<&str> {
        self.query.get(key).map(String::as_str)
    }

    pub(crate) fn query_bool(&self, key: &str) -> bool {
        matches!(
            self.query.get(key).map(|s| s.trim().to_ascii_lowercase()),
            Some(v) if v == "1" || v == "true" || v == "yes"
        )
    }

    pub(crate) fn window(&self) -> Option<String> {
        self.query.get("window").cloned()
    }
}

pub(crate) struct ApiError {
    pub(crate) status: u16,
    pub(crate) message: String,
}

impl ApiError {
    pub(crate) fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    pub(crate) fn bad_request(message: impl Into<String>) -> Self {
        Self::new(400, message)
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::new(404, message)
    }
}

pub(crate) fn handle_connection(state: &ServerState, mut stream: TcpStream) -> Result<(), String> {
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

pub(crate) fn read_request(stream: &mut TcpStream) -> Result<Request, String> {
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

pub(crate) fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

pub(crate) fn parse_target(target: &str) -> (String, HashMap<String, String>) {
    match target.split_once('?') {
        Some((path, query)) => (path.to_string(), parse_query(query)),
        None => (target.to_string(), HashMap::new()),
    }
}

pub(crate) fn parse_query(query: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(percent_decode(key), percent_decode(value));
    }
    out
}

pub(crate) fn percent_decode(input: &str) -> String {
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

pub(crate) fn write_json(stream: &mut TcpStream, status: u16, body: &Value) -> Result<(), String> {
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

pub(crate) fn dispatch(state: &ServerState, request: Request) -> (u16, Value) {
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

pub(crate) fn check_auth(state: &ServerState, request: &Request) -> Result<(), ApiError> {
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

pub(crate) fn error_response(err: ApiError) -> (u16, Value) {
    (err.status, json!({ "ok": false, "error": err.message }))
}
