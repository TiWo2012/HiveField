# Architecture & IPC Contract

> **Note:** the Tauri + xterm.js application described here was removed in the
> native cutover. The current architecture is documented in
> [NATIVE_VULKAN.md](NATIVE_VULKAN.md); this file is kept as historical design
> notes.

How the frontend and Rust backend fit together, and the exact command/event
surface between them.

- [Overview](#overview)
- [Backend modules](#backend-modules)
- [IPC contract](#ipc-contract)

## Overview

```
┌──────────────────────────────────┐        IPC events / commands         ┌──────────────────────────────┐
│  Frontend  (dockview + xterm.js) │   pty://output / pty://exit          │  Backend  (Rust)             │
│  one xterm per sessionId, tabs/  │ ◄────────────────────────────────►   │  session registry:          │
│  splits managed by dockview      │   pty_spawn / pty_write /            │  HashMap<sessionId, Pty>    │
└──────────────────────────────────┘   pty_resize / pty_kill              └──────────────────────────────┘
```

The frontend (TypeScript, dockview + xterm.js) manages the UI: tabs, split
panes, the sidebar, command palette, and settings. Each terminal pane
corresponds to a PTY session on the Rust backend, addressed by a numeric
`sessionId`. Communication happens over Tauri IPC commands and events.

## Backend modules

The Rust backend (`src-tauri/src/`) owns:

- **PTY lifecycle** — spawn, write, resize, kill, plus the shared frame-batched
  output hub with ack-based flow control (`pty.rs`)
- **Window management** — multi-window support (`windows.rs`)
- **Workspace persistence** — per-directory layout save/restore (`workspace.rs`)
- **Git integration** — throwaway worktrees for agent isolation plus
  changes-since-launch summaries (`git.rs`)
- **Settings** — read/write `settings.json` in the app config dir
  (`settings.rs`)
- **Execution environments** — turn a Docker/SSH profile into the process a
  PTY session runs (`environment.rs`): per-session `docker run --rm` containers
  (root, optional privileged/host-network/X11) and `ssh -tt` sessions with
  optional X11 forwarding and remote directory
- **Notifications** — desktop and ntfy push notifications (`notifications.rs`)
- **Font discovery** — system font enumeration (`fonts.rs`)
- **Diagnostics** — environment blob for bug reports and `--doctor`
  (`diagnostics.rs`)
- **Experimental TUI** — terminal-only UI behind `hivefield --tui`: ratatui
  chrome, a vte-based ANSI screen model with scrollback, and standalone PTY
  sessions (`tui/`)
- **Compatibility demo** — `--demo` seeds a throwaway sample project, opens a
  few panes there, and reports host compatibility (shell, PTY, UTF-8, inline
  images, WebView, git) (`demo.rs` + `src/demo.ts`)
- **Local control API** — loopback-only HTTP server for AI agents; native
  endpoints call PTY/git/file/settings code directly, UI endpoints bridge to
  the frontend over `api://request` / `api_respond` (`api/` +
  `src/api-bridge.ts`). It also serves the embedded browser console from
  `src-tauri/web/`. See [API.md](API.md).
- **Plug-ins** — discovers manifests under `<app_config_dir>/plugins/` and
  serves entry modules with path scoping (`plugins.rs`); activation, the
  runtime API and palette contributions live in `src/plugins.ts` +
  `src/plugin-api.ts`. See [PLUGINS.md](PLUGINS.md).

## IPC contract

PTY commands and events are addressed by a `sessionId` (a number allocated by
the backend for each spawned shell). The other commands operate on a window's
launch directory or on app-wide state.

| Direction | Name | Payload |
|-----------|------|---------|
| Rust → JS   | `pty://output`                      | `{ outputs: [{ sessionId, data, sent }] }` — one frame of output for every streaming pane in the window. `data` is a UTF-8 string; `sent` is the session's cumulative byte count through this chunk, echoed back in `pty_ack`. |
| Rust → JS   | `pty://exit`                        | `{ sessionId, code }` |
| Rust → JS   | `menu://open-directory`, `menu://new-window` | no payload — the native File menu asks the focused window to act |
| Rust → JS   | `updater://progress`                | `{ percent, total }` — update download progress |
| Rust → JS   | `updater://done`                    | `{ version, path }` — update installed |
| Rust → JS   | `api://request`                     | `{ id, action, params }` — a local HTTP API request for the frontend to execute (panes/workspaces/settings) |
| JS → Rust   | `api_respond`                       | `{ id, ok, data?, error? }` — completes a bridged `api://request` |
| JS → Rust   | `pty_spawn`                         | `{ mode, cwd?, autorun?, cols?, rows?, environment?, persistent?, sessionKey? }` — `mode` is the agent id (`"opencode"`, `"pi"`, `"codex"`, `"copilot"`, `"claude"`, ...) or `"raw"`; `cwd` optionally pins the start directory (e.g. a worktree); `autorun` overrides the command when the CLI binary differs from the mode id; `environment` optionally routes the session through a Docker or SSH profile (`{ kind, image, dockerArgs, root, privileged, hostNetwork, x11, host, user, port, identityFile, remoteDir, sshArgs }`); `persistent` runs the session under tmux as `hivefield-<sessionKey>` → returns `sessionId` |
| JS → Rust   | `tmux_status` / `tmux_sessions` / `tmux_kill` | tmux availability (`{ available, version }`), live hiveField-owned sessions for re-attach, and `{ key }` to kill one |
| JS → Rust   | `editor_command`                    | () → the command the built-in Editor agent auto-runs: `$EDITOR` resolved with per-platform fallback (`${EDITOR:-vi}` on unix, `%EDITOR%`/`notepad` on Windows) |
| JS → Rust   | `pty_write`                         | `{ sessionId, data }` |
| JS → Rust   | `pty_resize`                        | `{ sessionId, cols, rows }` |
| JS → Rust   | `pty_kill`                          | `{ sessionId }` |
| JS → Rust   | `pty_ack`                           | `{ acks: [{ sessionId, sent }] }` — confirm that xterm parsed output through `sent`; releases the backend's per-session flow control |
| JS → Rust   | `settings_get`                      | () → the stored `settings.json` as JSON (an empty object when none exists yet) |
| JS → Rust   | `settings_set`                      | `{ settings }` — persist the full settings object |
| JS → Rust   | `workspace_cwd`                     | () → canonicalized launch directory of the *invoking window* — keys the window's workspace persistence |
| JS → Rust   | `window_set_cwd`                    | `{ cwd }` → canonical path; re-scopes the invoking window to another project (Open Directory / splash recent projects) so sessions, worktrees, git and workspace docs follow it |
| JS → Rust   | `window_new`                        | `{ cwd? }` — open a new app window scoped to `cwd` (default: process cwd) → returns the new window's label |
| JS → Rust   | `workspace_get`                     | `{ cwd }` → saved dockview layout (JSON) or `null` |
| JS → Rust   | `workspace_set`                     | `{ cwd, layout }` — persist the dockview layout (`null` clears it) |
| JS → Rust   | `projects_list`                     | () → recent projects: every cwd with a saved workspace as `{ cwd, lastOpened, exists }`, newest first |
| JS → Rust   | `project_touch`                     | `{ cwd }` — bump a project's `lastOpened` stamp without touching its saved layout |
| JS → Rust   | `git_worktree_auto_create`          | `{ name, baseDir }` → `{ path, branch }` — sanitize `name` into a branch, add a timestamp suffix, and check it out under `baseDir`. Called for every new agent session |
| JS → Rust   | `git_worktree_remove`               | `{ path, force? }` — remove a worktree; `force` runs `--force` |
| JS → Rust   | `git_worktrees`                     | legacy listing command (kept for compatibility) |
| JS → Rust   | `git_worktree_create`               | legacy named-branch creation command (kept for compatibility) |
| JS → Rust   | `git_diff_report`                   | () → `{ changed, insertions, deletions }` since launch, or `null` when not in a repo; each change set is reported once |
| JS → Rust   | `git_status`                        | () → branch/upstream/ahead-behind plus staged, unstaged, untracked, and conflicted paths (right sidebar) |
| JS → Rust   | `git_log` / `git_branches`          | `{ limit? }` → recent commits for the graph / local+remote branches |
| JS → Rust   | `git_stage` / `git_unstage` / `git_discard` | `{ paths }` — stage/unstage/restore paths (`git_discard` takes `untracked` for clean) |
| JS → Rust   | `git_commit` / `git_rollback`       | `{ message, amend?, stageAll? }` / `{ commit, mode }` — commit and soft/mixed/hard reset |
| JS → Rust   | `git_checkout` / `git_branch_delete` / `git_remote` | switch or create branches, delete branches, and fetch/pull/push |
| JS → Rust   | `file_list`                         | `{ path? }` → immediate children of a directory inside the launch dir (file explorer) |
| JS → Rust   | `dir_exists`                        | `{ path }` → whether the path exists (validates restored worktree paths) |
| JS → Rust   | `file_read`                         | `{ path }` → UTF-8 file contents (used by the todo.txt panel). `path` must resolve inside the invoking window's launch directory |
| JS → Rust   | `file_write`                        | `{ path, content }` — overwrite or create a UTF-8 file. `path` must resolve inside the invoking window's launch directory |
| JS → Rust   | `open_url`                          | `{ url }` — open `http`/`https`/`mailto` URLs in the system browser |
| JS → Rust   | `list_system_fonts`                 | () → sorted, deduplicated system font family names |
| JS → Rust   | `notify_desktop`                    | `{ title, body }` — show a native desktop notification |
| JS → Rust   | `ntfy_send`                         | `{ title, body }` — publish a push notification to the configured ntfy server/topic (no-op when disabled) |
| JS → Rust   | `updater_check`                     | `{ source? }` → release info from TiWo2012/HiveField for `stable` (latest master release) or `dev` (newest dev-branch prerelease): `{ source, currentVersion, latestVersion, publishedAt, changelog, htmlUrl, assetName, assetUrl, assetSize, installDir, updateAvailable }` |
| JS → Rust   | `updater_install`                   | `{ source? }` → download that release and install it to the shared install dir; emits `updater://progress` / `updater://done` — returns `{ version, path }` |
| JS → Rust   | `diagnostics`                       | () → flat diagnostics blob for bug reports: `{ app, version, os, arch, installDir, launchDir, gitRepo, gitCommit, settingsSchemaVersion, worktreeBaseDir, logFile }` (same data as `hivefield --doctor`) |
| JS → Rust   | `plugins_list`                      | () → plug-in directories under `<app_config_dir>/plugins/`: `[{ dir, name, manifest, error }]` (manifest is raw JSON; the frontend validates it) |
| JS → Rust   | `plugins_dir`                       | () → absolute plug-ins directory, created on demand |
| JS → Rust   | `plugin_read`                       | `{ dir, file }` → entry-module source. `dir` must be a direct child of the plug-ins root and `file` a relative `.js`/`.mjs` path inside it |
| JS → Rust   | `demo_report`                       | () → compatibility report for the `--demo` overlay: `{ active, dir, os, arch, version, checks: [{ id, label, status, detail }], summary }` |

Workspace persistence commands are keyed by the canonicalized launch directory
(`cwd`), not by session.
