# Local Control API

hiveField exposes an HTTP API that lets an AI coding agent (or any local
script) drive the running app: create and close panes, send input, read
terminal output, split tabs, switch workspaces, toggle broadcast mode, edit
settings, and run git/file operations.

The server is deliberately **loopback-only**:

- it binds `127.0.0.1` (never `0.0.0.0`, never a LAN interface),
- it rejects requests whose `Host` header is not `127.0.0.1`/`localhost`
  (DNS-rebinding guard),
- every route except `GET /v1/health` requires a bearer token,
- the token lives in `<app_config_dir>/api-token` with mode `0600`.

Because panes run the user's real shell, this API is effectively local remote
code execution. Treat the token like a password.

## Quick start

```sh
# Print the URL, port, token and token path (works with the app stopped too).
hivefield --api-info

URL=$(hivefield --api-info | jq -r .url)
TOKEN=$(hivefield --api-info | jq -r .token)

curl -s "$URL/v1/health"
curl -s -H "Authorization: Bearer $TOKEN" "$URL/v1/state" | jq
```

Default port: **4777**. Override with:

- the `apiPort` setting (persisted in `settings.json`), or
- `HIVEFIELD_API_PORT=…` in the app's environment.

Disable with `apiEnabled: false` in settings or `HIVEFIELD_API=0`. Port and
enabled changes apply on the next app launch because the listener starts
during boot.

Token overrides:

- `HIVEFIELD_API_TOKEN` — use a fixed token instead of the generated file
  (also respected by `--api-info`).

## Web console

The server also hosts a small single-page console at the root URL:

```sh
xdg-open "http://127.0.0.1:4777/"   # macOS: open, Windows: start
```

Open **File → Web Dashboard** (or the palette's **Open web dashboard**) and
the app launches your browser with the token already attached, so there is no
copy/paste step. If you open the URL yourself, paste the token from
`hivefield --api-info` once; it is kept in the browser's local storage.

The console is one live view of the running project and shares state with the
desktop windows: pane list and session status, a scrollback transcript for the
selected session with an input box and common keys, workspace switching,
broadcast/sidebar toggles, git status and recent commits, and a read-only file
browser. It talks to the same `/v1` endpoints documented below, so anything it
does is visible in the desktop UI and vice versa. A window picker appears when
more than one app window is open; every request is then scoped with
`?window=<label>`.

Only the console's HTML/CSS/JS shell is served without authentication — it
contains no project data. All JSON endpoints still require the bearer token.
The shell is embedded in the binary from `src-tauri/web/` and served with a
strict same-origin CSP.

## Response shape

Successful responses:

```json
{ "ok": true, "data": { } }
```

Errors (HTTP 4xx/5xx):

```json
{ "ok": false, "error": "human readable reason" }
```

All request bodies and responses are JSON (`Content-Type: application/json`).
Use `?window=<label>` on any request to target a specific app window; the
default is the focused window, then `main`.

## Concepts

- **Session** — a real PTY running `$SHELL` plus an agent command. Numeric
  `sessionId`, owned by the Rust backend. Use it for input/output.
- **Pane** — a dockview panel/tab in the UI. String `panelId` (e.g.
  `panel-3`), optionally linked to one session. Use it for layout control.
- `GET /v1/state` returns both, including the `sessionId` for each pane.

## Endpoints

### System

| Method | Path | Description |
|---|---|---|
| GET | `/v1/health` | Liveness; **no auth** |
| GET | `/v1/info` | Version, pid, port, uptime, token path, window labels |
| GET | `/v1/actions` | UI actions accepted by `POST /v1/action` |
| GET | `/v1/diagnostics` | Same blob as `hivefield --doctor` |

### State, panes and tabs

| Method | Path | Body / query | Description |
|---|---|---|---|
| GET | `/v1/state` | | Snapshot: panes, sessions, parked sessions, workspace slot, broadcast, sidebar |
| GET | `/v1/panes` | | List panes |
| POST | `/v1/panes` | `{mode,cwd?,direction?,referencePanel?,title?}` | Create a pane (and session); returns `{pane,sessionId}` |
| GET | `/v1/panes/:panelId` | | One pane |
| DELETE | `/v1/panes/:panelId` | | Close a pane (kills its session) |
| POST | `/v1/panes/:panelId/focus` | | Activate a pane |
| POST | `/v1/panes/:panelId/split` | `{mode?,cwd?,direction?}` | Split from that pane |
| POST | `/v1/panes/:panelId/zoom` | | Toggle pane maximize |
| POST | `/v1/panes/:panelId/fullscreen` | | Toggle group fullscreen |
| POST | `/v1/panes/:panelId/rename` | `{title}` | Set the tab title |
| POST | `/v1/panes/cycle` | `{direction:1\|-1}` | Next/previous tab |
| POST | `/v1/panes/move-focus` | `{direction:left\|right\|up\|down}` | Vim-style focus move |

`direction` for create/split: `left`, `right`, `above`, `below`, or `within`
(needs `referencePanel`). Omit it to add a tab to the active group.

### Sessions (PTY)

| Method | Path | Body / query | Description |
|---|---|---|---|
| GET | `/v1/sessions` | | Live PTY sessions (`id,mode,cwd,window,startedAtMs`) |
| POST | `/v1/sessions` | `{mode,cwd?,direction?,title?}` | Same as `POST /v1/panes` |
| GET | `/v1/sessions/:id` | | One session |
| DELETE | `/v1/sessions/:id` | | Close its pane (or kill a parked session) |
| POST | `/v1/sessions/:id/input` | `{data}` | Write raw bytes/chars to the PTY |
| POST | `/v1/sessions/:id/key` | `{key}` | Named key: `enter`, `tab`, `esc`, `up`, `down`, `left`, `right`, `home`, `end`, `pageup`, `pagedown`, `backspace`, `delete`, `ctrl+c`, `ctrl+d`, `ctrl+l`, `ctrl+z`, `ctrl+a`, `ctrl+e`, `ctrl+u`, `ctrl+k`, `ctrl+w`, `ctrl+r`, `shift+tab` |
| POST | `/v1/sessions/:id/resize` | `{cols,rows}` | Resize the PTY |
| GET | `/v1/sessions/:id/output` | `?offset=&limit=&stripAnsi=1&tail=1` | Incremental output transcript |
| POST | `/v1/sessions/:id/wait` | `{pattern?,offset?,timeoutMs?,idleMs?,stripAnsi?}` | Long-poll for output |

### Agent awareness and task dispatch

| Method | Path | Body / query | Description |
|---|---|---|---|
| GET | `/v1/agents` | | Per-pane activity: `{panes:[{panelId,mode,state,reason}], parked:[…]}` |
| GET | `/v1/agents/:panelId` | | Activity for one pane (defaults to the active pane) |
| GET | `/v1/tasks` | `?cwd=` | Parse `todo.txt` (default: the window's project) with dispatch assignments |
| POST | `/v1/tasks/dispatch` | `{mode,cwd?,texts?,includeAssigned?}` | Send each open task to its own independent agent session |

`state` is a best-effort read of the session's output: `starting`, `working`,
`waiting` (a prompt/question settled and the agent needs input), `idle`, or
`exited`. It is heuristic — treat `waiting` as a hint, not a guarantee. A
`wait` call (`pattern`/`idleMs`) remains the precise synchronization tool.

`POST /v1/tasks/dispatch` creates one pane per task (normal worktree rules and
per-agent profiles apply), waits for the agent to boot, types the task text,
and returns the assignments. Tasks already dispatched are skipped unless
`includeAssigned` is true. Dispatching does not tick tasks off; the agent
writes `todo.txt` when it is done.

**Reading output.** The backend keeps a 2 MB rolling transcript per session.
`offset` is an absolute byte offset; pass the previous `next` to read only new
bytes. When the reader falls behind, `truncated: true` and `start` point at the
oldest retained byte. Add `tail=1` (with `limit`) to start near the end of the
transcript instead of replaying it from the oldest retained byte — the web
console uses this when attaching to a session.

```sh
curl -s -H "Authorization: Bearer $TOKEN" \
  "$URL/v1/sessions/1/output?offset=0&stripAnsi=1"
```

**Waiting.** `wait` defaults to the current end of the transcript, so it does
not return old output. Set `offset: 0` to scan from the beginning. Without
`pattern`, it returns on the first new output (or after `idleMs` of quiet).

```sh
# Wait up to 60s for the agent to print DONE.
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"pattern":"DONE","timeoutMs":60000}' \
  "$URL/v1/sessions/1/wait"
```

### Workspaces, layout and UI modes

| Method | Path | Body | Description |
|---|---|---|---|
| GET | `/v1/workspaces` | | Current slot and all slots |
| POST | `/v1/workspaces/switch` | `{slot:1…10}` | Switch workspace (parks current sessions) |
| POST | `/v1/workspaces/rename` | `{slot,name}` | Name/clear a workspace |
| GET | `/v1/broadcast` | | `{enabled}` |
| PUT | `/v1/broadcast` | `{enabled}` | Toggle send-to-all-panes |
| GET | `/v1/sidebar` | | `{visible}` |
| PUT | `/v1/sidebar` | `{visible}` | Show/hide the right sidebar |

### Settings

| Method | Path | Body | Description |
|---|---|---|---|
| GET | `/v1/settings` | | Effective settings (defaults merged) |
| PUT | `/v1/settings` | `{...settings}` | Apply a settings document (merged over current) |
| PATCH | `/v1/settings` | `{fontSize:16,…}` | Patch one or more fields |
| POST | `/v1/settings/reset` | | Reset to defaults |

Settings changes are applied live in the frontend and persisted to
`settings.json`. `apiEnabled` / `apiPort` apply on the next launch.

### Git

Git commands operate on the target window's launch directory.

| Method | Path | Body |
|---|---|---|
| GET | `/v1/git/status` | |
| GET | `/v1/git/log?limit=50` | |
| GET | `/v1/git/branches` | |
| POST | `/v1/git/stage` | `{paths:[…]}` |
| POST | `/v1/git/unstage` | `{paths:[…]}` |
| POST | `/v1/git/discard` | `{paths:[…],untracked?}` |
| POST | `/v1/git/commit` | `{message,amend?,stageAll?}` |
| POST | `/v1/git/rollback` | `{commit,mode:soft\|mixed\|hard}` |
| POST | `/v1/git/checkout` | `{target,create?}` |
| POST | `/v1/git/branch-delete` | `{name,force?}` |
| POST | `/v1/git/remote` | `{action:fetch\|pull\|push}` |

### Files

Paths are scoped to the target window's launch directory; `..` and symlinks
escaping it are refused.

| Method | Path | Body / query |
|---|---|---|
| GET | `/v1/files?path=` | List a directory (omit `path` for the root) |
| GET | `/v1/files/content?path=` | Read a UTF-8 file |
| PUT | `/v1/files/content` | `{path,content}` |
| GET | `/v1/dir-exists?path=` | `{exists}` |

### Projects, windows and notifications

| Method | Path | Body | Description |
|---|---|---|---|
| GET | `/v1/projects` | | Recent projects from the workspace store |
| GET | `/v1/workspace?cwd=` | | Raw saved dockview layout |
| PUT | `/v1/workspace` | `{cwd,layout}` | Save/replace a layout (`layout:null` clears) |
| DELETE | `/v1/workspace?cwd=` | | Clear a saved layout |
| GET | `/v1/windows` | | Windows, titles, focus, cwd |
| POST | `/v1/windows` | `{cwd?,startMode?}` | Open a new window |
| POST | `/v1/notify` | `{title,body,desktop?,ntfy?}` | Send desktop/ntfy notifications |

### Generic UI action

`POST /v1/action` forwards any action from `GET /v1/actions` with arbitrary
params, e.g.:

```sh
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"action":"pane.create","params":{"mode":"opencode"}}' \
  "$URL/v1/action"
```

## Security notes

- Binding is hard-coded to `127.0.0.1`; there is no setting to expose the API
  on the network.
- The token file is written `0600`; rotating it means deleting the file and
  restarting the app (or setting `HIVEFIELD_API_TOKEN`).
- No CORS headers are returned, so a cross-origin browser page cannot read
  responses. (The same-origin dashboard is the intended browser client.)
  The token requirement blocks cross-site requests even before that.
- Treat `POST /v1/sessions/:id/input` as typing into the user's shell. Prefer
  creating a fresh pane for destructive work and close it when done.

## Native app control API (`hivefield`)

The native Vulkan app (`crates/hivefield-app`) has its own smaller loopback
API on an **ephemeral port**, separate from the Tauri app's fixed-port `/v1`
API above. See [NATIVE_VULKAN.md](NATIVE_VULKAN.md#control-api) for details.

```sh
hivefield --api-info            # {"url":"http://127.0.0.1:<port>","token":"<hex>","pid":<pid>} or {}
URL=$(hivefield --api-info | jq -r .url)
TOKEN=$(hivefield --api-info | jq -r .token)
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/status" | jq
```

- Discovery: `<config>/dev.hivefield.terminal/native-api.json` (mode `0600`,
  random per-launch token, removed on graceful exit).
- Auth: `Authorization: Bearer <token>` on every `/api/*` route; `Host` must be
  loopback. `GET /` serves the embedded native dashboard (public), which can
  also be opened as `http://127.0.0.1:<port>/?token=<token>`.
- Routes: `GET /api/status`, `GET /api/panes`, `GET /api/tabs`,
  `POST /api/tabs`, `POST /api/panes/split`, `POST /api/panes/close`,
  `POST /api/input`, `GET /api/settings`, `PATCH /api/settings`.
  Unknown route → 404 JSON, bad JSON / missing fields → 400, bad token → 401.
