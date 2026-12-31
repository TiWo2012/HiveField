# Local Control API

The native app (`hivefield`) exposes a loopback-only HTTP/1.1 API on
`127.0.0.1` with an **ephemeral port**, plus an embedded web console at `/`.
It can inspect status, panes/tabs, todo tasks, worktrees and settings, open
tabs, split/close panes, send input, dispatch todo tasks to agent sessions,
review/commit/keep/land/remove agent worktrees, and change theme/zoom/font
size. It does not expose general git branches, files, workspaces, windows or
notifications. The removed Tauri app's
fixed-port `/v1` API no longer exists.

## Discovery

On startup the app writes
`<config>/dev.hivefield.terminal/native-api.json` (mode `0600`):

```json
{ "url": "http://127.0.0.1:<port>", "token": "<64 hex chars>", "pid": 1234 }
```

The token is random per launch (from `/dev/urandom`, with a fallback) and the
file is removed on graceful exit. Read it with:

```sh
hivefield --api-info       # pretty JSON, or {} + a stderr note when not running
URL=$(hivefield --api-info | jq -r .url)
TOKEN=$(hivefield --api-info | jq -r .token)
```

## Authentication and security

- The listener binds `127.0.0.1:0` only; there is no setting to expose it on
  another interface or port.
- Every request with a `Host` header must name a loopback authority
  (`127.0.0.1`, `localhost` or `[::1]`, any port); otherwise `403`.
- Every `/api/*` route requires `Authorization: Bearer <token>` with the
  exact token; a missing/invalid token returns `401` with
  `WWW-Authenticate: Bearer`.
- `GET /` (the embedded console) and its static asset aliases are public; the
  console contains no project data and asks for the token, which it then sends
  as a bearer header.
- Request heads are limited to 64 KiB and request bodies to 1 MiB (larger →
  `413`); connections have a 3-second read timeout; the UI thread bridge times
  out after 5 seconds (`504`) or returns `503` when the event loop is
  unavailable.
- No CORS headers are returned. Treat `POST /api/input` as typing into the
  user's shell; do not share the token.

## Response shape

Successful API responses are the route's JSON value (no wrapper), e.g.
`GET /api/status` returns the status object directly. Errors are JSON:

```json
{ "ok": false, "error": "human readable reason" }
```

Status codes: `400` malformed JSON/missing or invalid fields, `401` bad token,
`403` non-loopback Host, `404` unknown route/pane, `405` wrong method (with
`Allow`), `413` oversized request, `500` operation failed, `503`/`504` UI
thread unavailable/timeout. JSON responses carry
`Cache-Control: no-store` and all responses `X-Content-Type-Options: nosniff`.

## Endpoints

| Method | Path | Body | Response / description |
|---|---|---|---|
| GET | `/api/status` | | `{ version, backend, device, software, theme, zoom, font_size, active_workspace, tabs, panes, broadcast, launch_dir }` — `active_workspace` is 0-based; `tabs`/`panes` are counts |
| GET | `/api/panes` | | `[{ id, title, tab, cwd, cols, rows, active, exited, activity, state, worktree? }]`; `cwd` may be null, `state` is `running` or `exited`; `worktree` is the worktree status object when the pane owns one |
| GET | `/api/tabs` | | `[{ index, title, active, panes: [paneIds] }]` |
| POST | `/api/tabs` | none | Open a new tab using the default agent/shell; `{ ok: true, tabs: [...] }`; `500` if no shell could start |
| POST | `/api/panes/split` | `{ "axis": "horizontal" \| "vertical" }` | Split the active pane; `{ ok: true, panes: [...] }`; invalid/missing axis → `400` |
| POST | `/api/panes/close` | `{ "pane"?: <id>, "force"?: bool }` | Close that pane (or the active pane when omitted); `{ ok: true, panes: [...], worktree: {...} \| null }`. Dirty/stale worktrees are kept by default so agent work is never silently discarded; pass `force: true` to discard and remove. Unknown pane → `404` |
| GET | `/api/worktrees` | | `[{ pane, path, repo, name, exists, dirty, stale, kept, file_count, files: [{ path, status, insertions, deletions }], insertions, deletions, commits, diff: { files, insertions, deletions }, changed_files: [...] }]` |
| POST | `/api/worktrees/commit` | `{ "pane"?: <id>, "message": "..." }` | Stage and commit all changes in that pane's worktree; `{ ok: true, result, worktree }` |
| POST | `/api/worktrees/keep` | `{ "pane"?: <id> }` | Keep the worktree when its pane closes; `{ ok: true, worktree }` |
| POST | `/api/worktrees/land` | `{ "pane"?: <id>, "message"?: "..." }` | Commit dirty worktree changes (using `message` or a default) and cherry-pick all new commits into the main checkout, then remove the clean worktree; `{ ok: true, commits, committed_dirty, removed, summary, worktree }`; `500` on conflict (the cherry-pick is aborted so main stays untouched) |
| POST | `/api/worktrees/remove` | `{ "pane"?: <id> }` | Force-remove that pane's worktree (discarding uncommitted changes) and detach it from the pane; `{ ok: true, worktree }` |
| POST | `/api/input` | `{ "data": "text", "pane"?: <id> }` | Write raw text/bytes to the pane; with no `pane`, writes to the active pane, or to every live pane while broadcast is enabled; skipped exited panes are omitted; `{ ok: true, targets: [ids] }` |
| GET | `/api/settings` | | `{ theme, zoom, font_size, font_family }` (`font_family` may be null) |
| PATCH | `/api/settings` | `{ theme?, zoom?, font_size? }` | Validate/apply live/persist; returns the updated settings object. `theme` case-insensitive built-in name; `zoom` 0.5–3.0; `font_size` 6–48 |
| GET | `/api/tasks` | `?cwd=` | Parse `<cwd>/todo.txt` (default: the open todo panel/active pane cwd); `{ cwd, tasks: [{ line, text, raw, done, completion_date, assignment }] }`; `assignment` is `{ key, task, mode, label, pane, at, state, reason }` or null |
| POST | `/api/tasks/dispatch` | `{ mode?/agent?, cwd?, texts?, includeAssigned? }` | Send each matching open task to its own independent agent tab/session; `{ cwd, mode, dispatched: [assignment…] }`. `mode` defaults to the configured default agent; unknown/non-agent modes → `400`; assigned tasks are skipped unless `includeAssigned` is true |

`POST /api/tasks/dispatch` follows normal per-agent worktree rules, waits for
the agent to boot (3 s), then types the task text followed by `\r`.
Dispatching never ticks tasks off — the agent (or a human) writes `todo.txt`
when done. `texts` filters by normalized task text (trimmed, collapsed
whitespace); an absent/empty array dispatches every open task.

`POST /api/tabs` ignores any body. The JSON routes accept an object body; an
empty/missing body or non-object JSON is `400` (`PATCH /api/settings` with `{}`
is valid and returns current settings).

## Examples

```sh
URL=$(hivefield --api-info | jq -r .url)
TOKEN=$(hivefield --api-info | jq -r .token)

curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/status" | jq

# Open a tab, then inspect panes and their ids
curl -s -X POST -H "Authorization: Bearer $TOKEN" "$URL/api/tabs" | jq
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/panes" | jq

# Type a command (include \r to submit) into a specific pane
curl -s -X POST -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"pane":2,"data":"echo hello\r"}' "$URL/api/input" | jq

# Inspect todo.txt tasks and dispatch one to a Codex session
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/tasks" | jq
curl -s -X POST -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"mode":"codex","texts":["write tests"]}' "$URL/api/tasks/dispatch" | jq

# Split vertically, change theme and font size, close a pane
curl -s -X POST -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"axis":"vertical"}' "$URL/api/panes/split" | jq
curl -s -X PATCH -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"theme":"Nord","font_size":16}' "$URL/api/settings" | jq
curl -s -X POST -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"pane":2}' "$URL/api/panes/close" | jq
```

## Web console

`GET /` serves the embedded, self-contained dashboard (inline CSS/JS, CSP
`default-src 'self'; style-src 'self' 'unsafe-inline'; script-src 'self'
'unsafe-inline'; connect-src 'self'; img-src 'self' data:`).

Open `http://127.0.0.1:<port>/?token=<token>` to connect automatically (the
token is stripped from the address bar and saved in `localStorage`), or open
the URL without a token and paste the token into the gate. The console shows
status, tabs and panes (including per-pane worktree badges, diff stats and
changed files); lets you select a pane, send input or Ctrl+C/quick keys, open a
tab, split horizontally/vertically, close a pane, review/commit/keep/land or
remove a worktree, and change theme/zoom/font size. It polls every 1.2 seconds.

The legacy static asset paths `/app.css`, `/web/app.css`, `/app.js` and
`/web/app.js` are still served from the crate's `web/` directory; the current
console page does not load them.

## Multiple windows

Each app window is a separate process with its own ephemeral API server and
token. All of them write to the same `native-api.json`, so the discovery file
and `hivefield --api-info` refer to the most recently started window.
