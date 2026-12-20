---
name: hivefield-control
description: Control the running native hiveField Terminal app over its local-only HTTP API. Use when an agent needs to inspect status/panes/tabs, open tabs, split or close panes, send input to a shell/agent, or change theme/zoom/font size inside hiveField.
---

# Controlling hiveField (native app)

hiveField is a native Rust terminal app. Its local API is loopback-only on
`127.0.0.1` with an **ephemeral port** (not a fixed port) and exposes status,
panes, tabs, input and theme/zoom/font-size settings. It has no git, file,
workspace/window or notification endpoints in this build.

Full reference: `docs/API.md` in the hiveField repo.

## 1. Discover the URL and token

The app writes `<config>/dev.hivefield.terminal/native-api.json` at startup
(mode `0600`) and removes it on graceful exit:

```sh
INFO=$(hivefield --api-info)       # pretty JSON; prints {} + stderr note if not running
URL=$(echo "$INFO" | jq -r .url)
TOKEN=$(echo "$INFO" | jq -r .token)
```

The JSON is `{"url","token","pid"}`. The token is a random 64-hex-character
string, new on every launch. Every `/api/*` request needs:

```
Authorization: Bearer $TOKEN
```

A non-loopback `Host` header is rejected with `403`, a bad/missing token with
`401`. Successful responses are the route's JSON value directly (no
`{ok,data}` wrapper); errors are `{"ok":false,"error":"..."}` with a 4xx/5xx
status. If the request fails with 401, the app may have restarted: re-run
`hivefield --api-info` for the new token/URL.

## 2. Look before you act

```sh
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/status" | jq
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/panes" | jq
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/tabs" | jq
```

`/api/status` returns `version`, `backend`, `device`, `software`, `theme`,
`zoom`, `font_size`, `active_workspace` (0-based), `tabs`, `panes`,
`broadcast`, `launch_dir`.

`/api/panes` returns objects with `id`, `title`, `tab`, `cwd`, `cols`, `rows`,
`active`, `exited`, `activity`, `state` (`running` or `exited`). Use `id` to
target input/close. `/api/tabs` returns `{index,title,active,panes:[ids]}`.

## 3. Open, split and close

```sh
# Open a tab using the app's configured default agent/shell
curl -s -X POST -H "Authorization: Bearer $TOKEN" "$URL/api/tabs" | jq

# Split the active pane horizontally or vertically
curl -s -X POST -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' -d '{"axis":"horizontal"}' \
  "$URL/api/panes/split" | jq

# Close a specific pane (omit "pane" to close the active pane)
curl -s -X POST -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' -d '{"pane":2}' \
  "$URL/api/panes/close" | jq
```

`POST /api/tabs` starts the configured default agent/shell (it does not accept
an agent mode parameter). There is no focus, rename, zoom-pane or kill-session
endpoint.

## 4. Send input

```sh
# Write text to a specific pane; include \r to submit a command
curl -s -X POST -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"pane":2,"data":"echo hello\r"}' "$URL/api/input" | jq

# Omit "pane" to target the active pane — or every live pane while broadcast is on
curl -s -X POST -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"data":"\u0003"}' "$URL/api/input" | jq
```

The response is `{"ok":true,"targets":[ids]}` (exited panes are skipped). The
API cannot read terminal output or wait for output; use the visible window or
another way to inspect results.

## 5. Settings

```sh
curl -s -H "Authorization: Bearer $TOKEN" "$URL/api/settings" | jq

curl -s -X PATCH -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"theme":"Nord","zoom":1.25,"font_size":16}' \
  "$URL/api/settings" | jq
```

`GET /api/settings` returns `{theme,zoom,font_size,font_family}`. PATCH accepts
any subset of `theme` (case-insensitive built-in name), `zoom` (0.5–3.0) and
`font_size` (6–48), applies live and persists to `native-settings.json`. The
response is the updated settings object.

## Web console

`GET /` serves the embedded console publicly (no project data). Open
`http://127.0.0.1:<port>/?token=<token>` to connect, or paste the token into
its gate. It uses the same `/api/*` endpoints.

## Rules of thumb

- The API is **loopback-only by design**. Never try to expose it on `0.0.0.0`
  or share the token.
- `POST /api/input` types into a real shell/agent. Prefer opening a dedicated
  tab for experimental/destructive work and closing it afterwards.
- Closing an agent pane tears down its throwaway git worktree (uncommitted
  changes in it are discarded).
- Each app window is a separate process with its own port/token; the shared
  `native-api.json` belongs to the most recently started window.
