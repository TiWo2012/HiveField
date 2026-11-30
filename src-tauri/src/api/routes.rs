use std::path::Path;

use serde_json::{json, Value};
use tauri::Manager;

use crate::{diagnostics, git, notifications, pty, windows, workspace, PtyState};

use super::bridge::ApiBridge;
use super::helpers::*;
use super::server::{ApiError, Request, ServerState};

pub(crate) fn route(state: &ServerState, request: &Request) -> Result<Value, ApiError> {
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
            "dashboard": "/",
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
        ("GET", ["v1", "agents"]) => bridge("agent.list", json!({})),
        ("GET", ["v1", "agents", id]) => bridge("agent.get", json!({ "panelId": id })),
        ("GET", ["v1", "tasks"]) => {
            bridge("tasks.list", json!({ "cwd": request.query_str("cwd") }))
        }
        ("POST", ["v1", "tasks", "dispatch"]) => {
            let body = request.json()?;
            bridge("tasks.dispatch", body)
        }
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
            // `tail=1` starts near the end of the retained transcript instead
            // of replaying up to 2 MB; the dashboard uses it on first attach.
            let since = if request.query_bool("tail") {
                let window = limit.unwrap_or(64 * 1024) as u64;
                Some(log.end().saturating_sub(window))
            } else {
                since
            };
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
