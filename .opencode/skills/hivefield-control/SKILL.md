---
name: hivefield-control
description: Control the running hiveField Terminal app over its local-only HTTP API. Use when an agent needs to open, split, focus or close terminal panes, send input to a shell/agent, read terminal output, switch workspaces, toggle broadcast, change settings, or run git/file operations inside hiveField.
---

# Controlling hiveField

hiveField has a loopback-only HTTP API (`http://127.0.0.1:4777` by default)
that gives you full control of the running terminal: panes, tabs, PTY
sessions, workspaces, settings, git and files. Use it instead of asking the
user to click around.

Full reference: `docs/API.md` in the hiveField repo.

## 1. Discover the URL and token

```sh
INFO=$(hivefield --api-info)       # prints JSON even when the app is running
URL=$(echo "$INFO" | jq -r .url)
TOKEN=$(echo "$INFO" | jq -r .token)
```

If `hivefield` is not on PATH, read the token file:
`~/.config/dev.hivefield.terminal/api-token` on Linux,
`~/Library/Application Support/dev.hivefield.terminal/api-token` on macOS,
`%APPDATA%\dev.hivefield.terminal\api-token` on Windows.

All requests except `GET /v1/health` need:

```
Authorization: Bearer $TOKEN
```

`?window=<label>` targets a specific app window (default: focused, else
`main`). Successful responses are `{"ok":true,"data":…}`; failures are
`{"ok":false,"error":…}` with a 4xx/5xx status.

## 2. Look before you act

```sh
curl -s -H "Authorization: Bearer $TOKEN" "$URL/v1/state" | jq
```

This returns every pane (`id`, `title`, `mode`, `cwd`, `sessionId`, `active`)
plus live sessions, parked sessions, current workspace slot and broadcast
state. A **pane** is UI layout; a **session** is the PTY you type into. Use
`sessionId` for input/output and `panelId` for layout.

## 3. Create and arrange panes

```sh
# New tab in the active group (mode = opencode|pi|codex|claude|gemini|aider|cursor|raw|…)
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"mode":"opencode"}' "$URL/v1/panes"

# Split to the right of an existing pane, starting in a specific directory
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"mode":"raw","cwd":"/path/to/project","direction":"right"}' \
  "$URL/v1/panes/panel-3/split"

# Focus, zoom, rename, close
curl -s -X POST -H "Authorization: Bearer $TOKEN" "$URL/v1/panes/panel-3/focus"
curl -s -X POST -H "Authorization: Bearer $TOKEN" "$URL/v1/panes/panel-3/zoom"
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"title":"build"}' "$URL/v1/panes/panel-3/rename"
curl -s -X DELETE -H "Authorization: Bearer $TOKEN" "$URL/v1/panes/panel-3"
```

Create/split return `{pane, sessionId}` after the PTY has started. `direction`
is `left|right|above|below|within`; omit it for a tab.

## 4. Drive a session and read what happened

```sh
SID=12
# Type text (add \r yourself to submit) …
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"data":"bun test\r"}' "$URL/v1/sessions/$SID/input"

# … or use a named key
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"key":"ctrl+c"}' "$URL/v1/sessions/$SID/key"

# Incremental transcript (2 MB rolling buffer). Pass the returned `next`
# as `offset` next time; stripAnsi=1 gives readable plain text.
curl -s -H "Authorization: Bearer $TOKEN" \
  "$URL/v1/sessions/$SID/output?offset=0&stripAnsi=1" | jq -r .data

# Long-poll for a result instead of sleeping. Defaults to new output only.
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"pattern":"Tests passed","timeoutMs":120000}' \
  "$URL/v1/sessions/$SID/wait"
```

`wait` returns `{matched, timedOut, next, data}`. Use `idleMs` to wait for a
quiet prompt instead of a specific string.

## 5. Everything else

```sh
# Workspaces (1–10), broadcast-to-all-panes, right sidebar
curl -s -H "Authorization: Bearer $TOKEN" "$URL/v1/workspaces"
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"slot":2}' "$URL/v1/workspaces/switch"
curl -s -X PUT -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"enabled":true}' "$URL/v1/broadcast"

# Settings (live + persisted)
curl -s -H "Authorization: Bearer $TOKEN" "$URL/v1/settings"
curl -s -X PATCH -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"fontSize":16,"theme":"nord"}' "$URL/v1/settings"

# Git (target window's repo)
curl -s -H "Authorization: Bearer $TOKEN" "$URL/v1/git/status"
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"message":"Fix tests","stageAll":true}' "$URL/v1/git/commit"

# Files inside the launch directory (write is scoped, symlink-safe)
curl -s -H "Authorization: Bearer $TOKEN" "$URL/v1/files?path=src"
curl -s -H "Authorization: Bearer $TOKEN" "$URL/v1/files/content?path=todo.txt"
curl -s -X PUT -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"path":"todo.txt","content":"x 2026-01-01 2026-01-01 done\n"}' \
  "$URL/v1/files/content"

# Generic UI action (GET /v1/actions lists them)
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"action":"state.get","params":{}}' "$URL/v1/action"
```

## Rules of thumb

- The API is **loopback-only by design**. Never try to expose it on
  `0.0.0.0` or share the token.
- `POST /input` and `/key` type into a real shell. Prefer opening a dedicated
  pane for experimental/destructive work and closing it afterwards.
- Closing an agent pane tears down its throwaway git worktree (normal hiveField
  behaviour); don't close a pane you still need.
- Keep polling `output` with `next` rather than re-reading `offset=0`, or you
  will re-process the same transcript.
- If a request fails with 401, re-run `hivefield --api-info`; the token may
  have been rotated (delete the token file and restart the app).
