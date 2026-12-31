# Native application architecture

hiveField's terminal is a fully native Rust application: no webview, no
xterm.js, no browser engine and no third-party GPU renderer. Everything from
the VT parser to the glyph atlas to the swapchain lives in this repository,
behind a backend-agnostic graphics interface whose only implementation is
Vulkan (MoltenVK on macOS).

The Tauri + xterm.js tree (`src/`, `src-tauri/`) was removed in the native
cutover; Git history retains it. `docs/ARCHITECTURE.md`, `docs/FEATURES.md`,
`docs/DEVELOPMENT.md`, `docs/API.md` and `docs/RELEASING.md` describe the
current native app. `docs/PLUGINS.md`, `docs/FEATURE_PLAN.md`,
`docs/INFRA_PLAN.md` and `docs/SWITCHBACK_TO_XTERM_PLAN.md` are archived
records of the removed Tauri-era architecture.

## Quick start

```sh
cargo run -p hivefield-app                 # hardware Vulkan
cargo run -p hivefield-app -- --doctor     # Vulkan device report, no window
cargo run -p hivefield-app -- --help       # all flags
```

`hivefield [OPTIONS] [DIRECTORY]` launches the windowed app. A bare
`DIRECTORY` argument is the starting project directory; `--cwd <DIR>` does the
same explicitly.

Software Vulkan (lavapipe, SwiftShader) is **never chosen implicitly**. If no
hardware device is usable, startup fails with an error naming the flag; pass
`--software-vulkan` (alias `--software`) to allow a CPU device:

```sh
cargo run -p hivefield-app -- --software-vulkan
```

| Option | Effect |
|---|---|
| `--software-vulkan`, `--software` | Allow a CPU Vulkan device (never selected implicitly) |
| `--doctor` | Print Vulkan device diagnostics and exit; also respects `--software-vulkan` |
| `--api-info` | Print the running app's `{url,token,pid}` JSON from `native-api.json`, or `{}` when no app is running |
| `--check-updates [--prerelease]` | Query GitHub releases; exit 0 up to date, 10 update available, 2 error |
| `--download-update [--prerelease]` | Check, download, SHA-256 verify and stage a newer binary under `<config>/dev.hivefield.terminal/updates/<version>/`; exit 0 up to date/staged, 2 error |
| `--apply-update <staged> <target>` | Copy a staged binary over `<target>` by atomic rename; exit 2 on error |
| `--cwd <DIR>`, `--cwd=<DIR>` | Starting directory for new shells and workspace lookup |
| `--shell <PROGRAM>`, `--shell=<PROGRAM>` | Shell program to run (default `$SHELL`, `/bin/sh`, or `COMSPEC`/PowerShell on Windows) |
| `--theme <NAME>`, `--theme=<NAME>` | Start with a built-in theme (case-insensitive) |
| `--font <FAMILY>`, `--font=<FAMILY>` | Terminal font family (default: system monospace) |
| `--font-size <PX>`, `--font-size=<PX>` | Terminal font size in pixels (default 15, clamped 6–48) |
| `--no-restore` | Do not restore saved tabs/splits; skip the splash screen and start a fresh session |
| `--demo` | Prepare a sample project (README.md, todo.txt) under `<config>/dev.hivefield.terminal/demo` and launch there |
| `--transparent` | Create a transparent window so the opacity setting can reveal the desktop (needs a compositor) |
| `--validation` | Enable Vulkan validation layers when installed |
| `-V`, `--version` | Print `hivefield <version>` and exit |
| `-h`, `--help` | Print options and a shortcut summary |

There is no `--tui` or `--demo-prepare` flag in the native app. `--doctor`
prints Vulkan diagnostics (backend/device/features); the palette's **Copy
diagnostics** additionally includes app/launch/session context.

## Configuration and state files

Everything lives under the platform config directory, for example
`~/.config/dev.hivefield.terminal` on Linux,
`~/Library/Application Support/dev.hivefield.terminal` on macOS, or
`%APPDATA%\dev.hivefield.terminal` on Windows:

| File | Contents |
|---|---|
| `native-settings.json` | Theme, zoom (0.5–3.0), font family, font size (6–48), line height (0.9–2.0), bold weight (600/700/800), copy-on-select, cursor blink, background opacity (0.4–1.0), ligatures, default agent id, sidebar-visible agent ids, worktree base dir (default `/tmp`), auto-balance panes (default `true`) |
| `native-workspace-<hash>.json` | Per-launch-directory workspace: ten slots of tabs, split-tree layout, per-pane working directories, active tab/workspace, user tab names, launch directory, last-opened timestamp |
| `native-agents.json` | Custom agents: `[{ "id", "label"?, "command", "args"?, "worktree"? }]`; a custom id replaces the built-in agent of that name |
| `native-environments.json` | `{ "profiles": [ … ] }` Docker/SSH execution-environment profiles |
| `native-notifications.json` | `{ "desktop": true, "ntfy": { "server": "https://ntfy.sh", "topic": "" } }` |
| `native-sessions.json` | `{ "persistent": true }` for tmux-backed sessions |
| `snippets.json` | `[{ "name", "text" }]` prompt snippets offered in the command palette (edited in Settings → Snippets) |
| `native-keybindings.json` | `{ "bindings": { "<command id>": "Ctrl+Alt+T" \| null } }` keybinding overrides for built-in commands (edited in Settings → Keys) |
| `plugins/<dir>/plugin.json` | Declarative shell-command plugins (see [NATIVE_PLUGINS.md](NATIVE_PLUGINS.md)) |
| `native-api.json` | `{ "url": "http://127.0.0.1:<port>", "token": "<64 hex>", "pid": <pid> }` for the running control API, mode `0600`, removed on graceful exit |
| `logs/hivefield.log` | Append-only log file (level Info); debug builds and `HIVEFIELD_LOG=1` also mirror to stderr |

Malformed or missing files fall back to defaults instead of blocking startup.
The files are not watched; the command-palette action **Reload configuration
files** re-reads snippets, agents, environments, notifications, plugins, the
tmux persistent flag and the persisted default agent / visible agents /
worktree base dir, and refreshes open file/todo panels.

## Control API

The app starts a loopback-only HTTP/1.1 server on `127.0.0.1` with an
ephemeral port during startup and stops it on graceful exit. On startup it
writes the discovery file above with a random 64-hex-character bearer token
and `0600` permissions.

`hivefield --api-info` prints that file's JSON (or `{}` plus a stderr note when
the app is not running). Every `/api/*` request needs
`Authorization: Bearer <token>`; a wrong/missing token returns `401`, and a
non-loopback `Host` header returns `403`. `/` serves the embedded,
self-contained web console publicly (open `http://127.0.0.1:<port>/?token=<token>`
or paste the token into its gate); the routes `/app.css`, `/web/app.css`,
`/app.js` and `/web/app.js` also serve bundled legacy assets. The console reads
status/panes/tabs/settings, opens tabs, splits horizontally or vertically,
closes panes, sends input and quick keys, and edits theme/zoom/font size.

| Method | Path | Description |
|---|---|---|
| GET | `/api/status` | `{ version, backend, device, software, theme, zoom, font_size, active_workspace, tabs, panes, broadcast, launch_dir }` (`active_workspace` is 0-based; `tabs`/`panes` are counts) |
| GET | `/api/panes` | `[{ id, title, tab, cwd, cols, rows, active, exited, activity, state }]` (`state` is `running` or `exited`) |
| GET | `/api/tabs` | `[{ index, title, active, panes }]` |
| POST | `/api/tabs` | Open a new tab (default agent or shell); returns `{ ok: true, tabs: [...] }` |
| POST | `/api/panes/split` | `{ "axis": "horizontal" \| "vertical" }` — split the active pane |
| POST | `/api/panes/close` | `{ "pane"?: id }` — close that pane (or the active pane) |
| POST | `/api/input` | `{ "pane"?: id, "data": "..." }` — write text to that pane, or to the active pane / every live pane while broadcast is on; returns `{ ok: true, targets: [ids] }` |
| GET | `/api/settings` | `{ theme, zoom, font_size, font_family }` |
| PATCH | `/api/settings` | `{ theme?, zoom?, font_size? }` — validated, applied live and persisted |
| GET | `/api/accessibility` | Current semantic tree: `{ root, focus, nodes: [{ id, role, label, value?, description?, bounds, children, actions?, selected?, checked?, disabled? }] }` |

Errors are JSON `{ "ok": false, "error": "..." }`: unknown route → `404`,
wrong method → `405`, malformed JSON / missing or invalid fields → `400`,
oversized request → `413`. Requests are parsed on connection threads and
bridged to the UI thread through the winit event-loop proxy
(`UserEvent::ApiRequest`); the app builds snapshots or mutates state in
`user_event` and replies. See [API.md](API.md) for full examples.

Multiple app windows are independent processes; each starts its own server on
its own port, and each overwrites the shared `native-api.json`, so the
discovery file points at the most recently started window.

## Notifications

Configured in `native-notifications.json` (see above); defaults are desktop on
and ntfy off. Background pane transitions fire notifications only when a pane
is not the active focused pane and moves from `working` to `waiting`, `working`
to `exited`, or `waiting` to `exited`. Output merely settling to `idle` does
not notify.

Desktop notifications run on worker threads using `notify-send`
(`--app-name=hiveField`), `osascript` (macOS) or PowerShell WinRT toasts
(Windows). ntfy POSTs the body to `<server>/<topic>` with an ASCII `Title`
header and `Tags: bell`, with a 10-second timeout; an empty/invalid topic
disables ntfy. The palette prompts **Set ntfy topic…** and **Set ntfy
server…** edit and save these values; the Settings overlay toggles desktop
notifications.

## Agents and worktrees

Built-in agents are defined in `crates/hivefield-app/src/agents.rs`:
`opencode`, `pi` ("pi agent"), `codex` ("Codex"), `copilot` ("Copilot"),
`claude` ("Claude Code"), `gemini` ("Gemini CLI"), `aider`, `cursor`
("Cursor Agent"), `amp`, `qwen` ("Qwen Code"), `goose`, `crush`, `cody`,
`openhands`, and `editor` ("Editor", runs `$EDITOR`). There is no separate
"raw" agent program: a raw shell is the `Shell` sidebar source / no-default-
agent launch. `$EDITOR` resolves from the `EDITOR` environment variable at
spawn, falling back to `vi` on Unix and `notepad` on Windows; extra arguments
in the resolved command are preserved.

Custom agents come from `native-agents.json`. Each entry has `id` and
`command` (required), optional `label` (defaults to id), `args` (array of
strings), and `worktree` (default `true`). Same-id custom agents replace
built-ins. The chosen default agent (Settings → General/Agents, persisted as
`default_agent`; `null` means Shell) is used by new tabs, fresh workspaces and
splash quick starts.

An agent with `worktree: true` launched from inside a git repository gets a
throwaway detached worktree directly under the configured **Worktree base dir**
(default `/tmp`, expands `~`/`~/…`) named
`<repo>-<HHMM>-<DD>-<adjective>-<animal>` (`git worktree add --detach <path>
HEAD`); existing paths are never overwritten/reused (a fresh adjective/animal
pair is rolled until the path is free). All built-in agents other than Editor
request worktrees. Closing the pane runs `git worktree remove --force` and
logs/toasts when uncommitted changes were discarded. Outside a git repository,
or when worktree creation fails, the agent starts in the original working
directory and a toast explains why. Worktree isolation applies to agents only,
not raw shell or environment launches.

## Execution environments

`native-environments.json` holds `{ "profiles": [...] }`; each profile has
`name`, `kind` (`docker` or `ssh`), and camelCase fields:

- Docker: `image` (default `ubuntu:24.04`), `dockerArgs` (array or shell-like
  string, split with quote/escape handling), `root` (`--user 0:0`),
  `privileged` (`--privileged`), `hostNetwork` (`--network host`), `x11`, and
  `mountCwd` (default `true`). The command is `docker run --rm -it --init
  --name hivefield-<id>-<slug> --hostname hivefield-<id>`, mounts the pane's
  cwd at the same path with `-w` when `mountCwd` is set, adds `DISPLAY`/
  `XAUTHORITY` and `/tmp/.X11-unix` for X11 when present, then extra args,
  image, and `/bin/sh -lc 'exec "${SHELL:-sh}" -l'`. Closing the pane
  force-removes the container (`docker rm -f`).
- SSH: `host` (required), `user`, `port` (0 or 22 omitted), `identityFile`
  (`-i`), `remoteDir`, `sshArgs` (array or string), `x11` (`-X`). Runs
  `ssh -tt` with a remote command that optionally `cd -- <quoted dir>` and
  then runs the user's login shell; skips local worktree creation.

Extra arguments are passed directly to the process, never through a local
shell; the remote directory is single-quoted. The palette offers
`Add Docker environment…`, `Add SSH environment…` (basic form fields) and
`remove env …`; advanced fields are edited in the JSON file. Each profile is
offered in the palette as **Env: `<name>` (new tab)** and **Env: `<name>`
(split right)**. There is no default-environment or per-agent routing UI in
the native app.

## Persistent sessions (tmux)

With `native-sessions.json` `{"persistent": true}` (palette **Toggle
persistent tmux sessions**), new sessions are started through
`tmux -u new-session -A -s hivefield-<basename>-<hash> -c <cwd> <command>`.
The session name is deterministic from launch directory, workspace slot and
pane id. If tmux is missing, panes fall back to plain PTYs with a toast.
Closing a pane kills its tmux session. The current build also runs the same
pane cleanup on graceful app exit, so the tmux session (and its running
shell/agent) survives a crash or forced termination, while a normal quit
kills it; a restored pane reattaches to an existing session when one is
still alive.

## Architecture

```
crates/hivefield-gfx        backend-agnostic RHI: opaque handles, resources,
                            pipelines (WGSL shaders), draw commands,
                            device-selection policy (hardware preferred, CPU
                            only with explicit flag), recording mock backend
crates/hivefield-gfx-vk     the only RHI implementation: Vulkan via ash
                            (instance, device selection, swapchain + offscreen
                            surfaces, naga WGSL->SPIR-V, textures, buffers,
                            readback, diagnostics, XCB fallback, MoltenVK flags)
crates/hivefield-render     2D renderer on the RHI: instanced quad pipeline,
                            shelf-packing glyph atlas (cosmic-text + swash),
                            themes in linear light, terminal view + caching
crates/hivefield-term       VT core: vte parser, grid + 10k-line scrollback,
                            reflow on resize, alt screen, scroll regions, SGR,
                            wide chars/combining marks, OSC 7/8/52/133 titles,
                            Kitty graphics + keyboard protocol, selection,
                            regex search, links, key/mouse encoders
crates/hivefield-app        winit window + event loop: PTY sessions, tabs,
                            split tree with draggable dividers, sidebar,
                            file explorer, todo.txt, git status, settings,
                            search bar, palette, help overlay, clipboard,
                            IME, agents, environments, tmux, updater, plugins,
                            control API + embedded web console
```

### The RHI seam

`hivefield-render` and everything above it only see `hivefield_gfx::Rhi`:
opaque `SurfaceId`/`BufferId`/`TextureId`/`PipelineId` handles, neutral
descriptors (`TextureDesc`, `PipelineDesc` with WGSL source, vertex layouts,
push constants), `begin_frame`/`draw`/`end_frame`, and `read_pixels` for
offscreen surfaces. No Vulkan type crosses that line. Adding a second backend
means implementing the trait; renderer and app code do not change.

Shader entry points are discovered from the WGSL module, and the graphics
backend compiles WGSL to SPIR-V with naga. The quad shader lives in
`hivefield-render/src/renderer.rs` (`QUAD_WGSL`): per-instance rect, uv rect,
colour and mode (textured, glyph mask, solid).

### Vulkan backend notes

- One code path on every platform. Linux uses Xlib/XCB/Wayland surfaces (XCB
  fallback connection when the loader lacks `VK_KHR_xlib_surface`, e.g.
  SwiftShader), Windows uses Win32, macOS enables
  `VK_KHR_portability_enumeration`, `VK_MVK_macos_surface` and
  `VK_KHR_portability_subset` for **MoltenVK**. Backend creation is serialized
  with a lock because MoltenVK's lazy global initialization is not thread-safe.
- Three render passes (BGRA8 sRGB, RGBA8 sRGB for swapchains, RGBA8 UNORM for
  offscreen); each pipeline is compiled for all three.
- Offscreen surfaces render to an RGBA8 image and read back via a staging
  buffer; pixel tests use this (no display required).
- Logs go to `<config>/dev.hivefield.terminal/logs/hivefield.log`; debug builds
  and `HIVEFIELD_LOG=1` also log to stderr. The file is append-only (no
  rotation); the level is fixed at Info.
- `--doctor` reports backend, device, API version, vendor/device ids, whether
  the device is software, whether software was allowed, enabled instance
  extensions, queue family and portability-subset status.
- **Limitations:** presentation uses FIFO (vsync); no swapchain mailbox,
  MSAA, or subpixel (LCD) text antialiasing; colours on an offscreen UNORM
  target are linear (tests account for this).

## Building and testing

```sh
cargo build --workspace
cargo test --workspace                      # ~320 unit + offscreen GPU tests
HF_CPU_ICD=/path/to/cpu_icd.json ./scripts/native-smoke.sh
```

GPU tests run on whatever Vulkan device is visible. In CI, `VK_ICD_FILENAMES`
and `VK_DRIVER_FILES` point at lavapipe (Linux) and MoltenVK (macOS); the
`software_gate` integration test also needs `HF_VK_TEST_CPU_ICD` pointing at a
CPU ICD and is skipped otherwise. `scripts/native-smoke.sh` launches the debug
binary under Xvfb, exercises the splash, typing, splits, palette, search,
theme, git panel, context menu, settings, file explorer, broadcast, todo.txt,
special keys, diagnostics, snippets, plugins, custom agents, workspace slots,
rename, sidebar, Open Directory and workspace restore, and checks screenshots
changed and persisted files/logs. With `HF_CPU_ICD` set it also verifies that
a CPU-only device is refused without `--software-vulkan`.

CI (`.github/workflows/test.yml`): version/asset contract on Ubuntu; Linux
build+tests+smoke on lavapipe; macOS build+tests on MoltenVK; Windows build
and test compile.

Test coverage by crate:

| Crate | What is covered |
|---|---|
| `hivefield-gfx` | device-selection policy (hardware preference, software gating, API floor), flag parsing, mock backend contract |
| `hivefield-gfx-vk` | offscreen clear/readback, textured quads, alpha blending, glyph masks, scissor clamping, multiple instances, validation errors, diagnostics; software gate in its own process |
| `hivefield-term` | reflow on resize (soft-wrap, scrollback/cursor/wide-char preservation, alt screen), VT behaviour through real escape sequences, SGR, wide chars, combining marks, OSC, modes, Kitty graphics/keyboard, selection, regex/whole-word search, links, transcript text, key/mouse encoding |
| `hivefield-render` | atlas packing/dirty tracking, theme colour maths, glyph atlas/cache, monospace family enumeration, ligature shaping/caching, translucent backgrounds, draw-list assertions on the mock backend, pixel assertions on Vulkan offscreen |
| `hivefield-app` | control API parsing/auth/routing/snapshots/round-trip, updater version/asset/checksum/safe extraction/fixtures, plugins manifest/order/substitution/PTY run, layout/sidebar/palette/context/scroll/todo geometry & hit testing, agent definitions/custom merging/`$EDITOR`, awareness transitions, notifications, worktree create/remove in real repos, git porcelain parsing/actions, file listing/quoting, transcript naming/path/write safety, settings/workspace round-trips, CLI parsing, shell PATH resolution, PTY spawn/IO/resize/kill via `/bin/sh` |

## Feature matrix (native app today)

| Area | State |
|---|---|
| Shell in a PTY, colours, truecolor, cursor, wide chars, combining marks, IME commit | works |
| Reflow on resize (soft-wrap tracking, cursor logical position, wide-glyph integrity, bounded scrollback; alt screen keeps overlap) | works |
| Font ligatures (opt-in via settings/renderer; shaped runs cached per text/style) | works |
| Translucent terminal backgrounds (alpha blended over opaque black or `--transparent` window; see [TRANSPARENCY.md](TRANSPARENCY.md)) | works |
| 10 built-in themes: Hive Dark/Light, Nord, Gruvbox Dark, Dracula, Monokai, One Dark, Tokyo Night, High Contrast Dark/Light | works |
| Tabs, split panes, draggable dividers, tab drag-to-split, focus, pane maximize (`Ctrl+Shift+M`, transient), close pane, tab cycling, rename, activity dot; auto-balance on split/close/merge/drop (disable in Settings, explicit Balance still works) | works |
| Scrollback (10k lines), wheel scrolling, scrollbar drag/track, Ctrl+Shift+Home/End; plain-text transcript export (palette/context Copy transcript, Save transcript… path form) | works |
| Selection (simple, double-click word, triple-click line, drag auto-scroll), copy/paste bracketed-paste aware, copy-on-select on drag/word/line (not a plain click), middle-click paste; in mouse-reporting panes a plain left drag still selects text locally while a click passes through to the program, and Shift bypasses program mouse reporting for local selection/copy/click/wheel/scrollbar | works |
| Search bar (substring or regex, case-sensitive and whole-word toggles, chip indicators, live highlights, counter, next/prev, invalid-regex error) | works |
| Command palette (multi-term substring filter over built-in commands, snippets, agents, environments, plugins) | works |
| Zoom (50–300%), font family/size/line height/bold, cursor blink, opacity, desktop notifications, auto-balance panes, default agent, worktree base dir | works |
| Links: OSC 8 and bare URLs, Ctrl+click opens in browser, hover pointer + status hint | works |
| Settings persistence and per-directory workspace restore (tabs, split trees, pane cwds, tab names, ten slots) | works |
| Splash screen on every launch: continue/start, quick-start sessions, recent projects with time/missing state, forget, skip, scroll, drag/drop folder/file | works |
| Left sessions sidebar (pin Ctrl+Shift+L, hover reveal, agent launch/drag-to-split, session list with state/activity/click-focus) | works |
| File explorer panel (active pane's directory, dirs first, hidden included, Enter/file inserts shell-quoted path, Backspace up) | works |
| Todo.txt panel (active pane's directory, toggle writes `x YYYY-MM-DD` / preserves creation date, scrolling keys/wheel/scrollbar, per-task dispatch to independent agent tabs with live assignment/activity badges) | works |
| Git status bar summary and Git changes overlay (branch/ahead/behind/change counts, per-file states); palette stage all, commit all, discard tracked changes | works |
| Broadcast input (Ctrl+Shift+B): keyboard, IME and paste go to every live pane in the current workspace; status-bar indicator | works |
| Special-keys bar (Ctrl+Shift+S): clickable Esc, Tab, Ctrl+C/D/L/Z, arrows, Home/End, PgUp/PgDn, `| ~ / -`; respects broadcast and cursor-key mode | works |
| OSC 133 prompt marks (A/B/C/D + exit code), Ctrl+Shift+Up/Down prompt jumps, block hover highlight, separators under command-end marks, palette copy last output/last command/rerun last command | works |
| Context menu: Copy, Paste, Select all, Copy transcript, Save transcript…, Clear scrollback, Copy last command output, Rerun last command, Split right/down, Maximize/Restore pane, Balance panes, Close pane | works |
| Drag a file/folder onto a pane inserts its shell-quoted path into the active pane | works |
| Drag a tab into the terminal area to merge it as a split (indicator overlay, axis from nearer half) | works |
| Coding-agent launcher: 14 built-in CLI agents + Editor, custom agents from `native-agents.json`, default agent setting/picker | works |
| Agent awareness states (starting/working/waiting/idle/exited) in sidebar, background notifications (desktop/ntfy) | works |
| Throwaway detached git worktrees per agent pane, removed on pane close (dirty changes discarded and reported) | works |
| Execution environments: Docker/SSH profiles from `native-environments.json`, palette launch/remove + full add/edit/delete UI in Settings → Envs | works |
| tmux-backed sessions via deterministic tmux session names; reattach on restore if session survives | works (graceful exit currently kills sessions) |
| Open Directory picker (Ctrl+Shift+O): folder browser, editable path with `~`/relative, Ctrl+U clear, switching project restores its workspace | works |
| New Window (Ctrl+Shift+N): spawns a second `hivefield` process in the active pane's directory | works |
| Diagnostics blob to clipboard via palette; `--doctor` Vulkan report; log file under config dir | works |
| Embedded network-free updater: `--check-updates`/`--download-update`/`--apply-update`, palette check, Settings → Updates check/download/install, silent startup check in release builds | works ([NATIVE_UPDATER.md](NATIVE_UPDATER.md)) |
| Declarative native plugins: `plugin.json` command templates with `{cwd}`/`{selection}`, palette entries, Settings → Plugins JSON editor, reload via **Reload configuration files** | works ([NATIVE_PLUGINS.md](NATIVE_PLUGINS.md)) |
| Settings editors for snippets, custom agents, environments, plugins and keybindings (native-keybindings.json) | works |
| Loopback control API on ephemeral port + embedded web console | works ([API.md](API.md)) |
| Screen-reader accessibility tree via AccessKit (AT-SPI on Linux, NSAccessibility on macOS, UI Automation on Windows): terminal panes exposed as `Terminal` nodes with visible text; tabs/sidebar/status/settings/palette/todo/files/dir picker/form/context-menu controls with roles, names, values, states, bounds and click/increment/decrement/set-value actions; modal dialogs, focus in key-routing order, live toast alerts, `GET /api/accessibility` snapshot | wire-level verified on Linux (runtime tree + actions); platform screen-reader smoke tests on macOS/Windows still open |
| Kitty graphics protocol: direct RGB/RGBA/PNG data, chunks, transmit/display/put at cursor cell, optional c/r cell size | core + placement path; file/SHM transmissions, offsets, z-order and Sixel/iTerm2 not implemented |
| Kitty keyboard protocol + application-cursor mode + mouse reporting (1000/1002/1003/1004/1005/1006) | works |
| OSC 7 cwd and OSC 8/52 clipboard/title handling | parsed; OSC 7 events are emitted but not consumed by the app yet, OSC 52 copies to system clipboard |
| Platform surfaces: Linux X11/Wayland, Windows Win32, macOS MoltenVK | code paths present; runtime tested on Linux only |

## Known gaps / remaining work

The native app is the product; the following Tauri-era features were **not**
ported and should not be assumed to exist:

- No TUI (`--tui`), no workspace bootstrap of empty folders, no compatibility
  report overlay or `--demo-prepare`.
- No group fullscreen or reopen last closed session.
- No command-block panel, jump-to-failed-command shortcut (`Ctrl+Shift+J`) or
  failure heuristic; only OSC 133-derived blocks and the palette actions above.
- No per-agent profiles beyond the agent definition (startup prompt/extra
  args/UI routing); worktree policy is per-agent `worktree`.
- No git commit graph/history, branch checkout/creation/deletion, fetch/pull/
  push, or rollback UI; git panel is status + stage/commit/discard tracked.
- No stable/dev update-source selector; **Settings → Updates** checks stable
  releases and can download, verify and install them to the running binary.
  CLI updating (`--download-update` / `--apply-update`) remains available.
- No JavaScript webview plugin host, accessibility toggles beyond the high
  contrast themes, or dictation. The AccessKit screen-reader tree is automatic;
  platform screen-reader smoke tests on macOS/Windows, richer terminal text
  selection/caret geometry for magnifiers, and live-region announcements for
  agent state changes beyond the toast alert remain open.
- Multiple windows do not share a single API discovery file (last started
  window wins).
- Runtime validation on macOS/Windows is still left to manual QA/CI builds;
  only Linux has a windowed smoke test.
