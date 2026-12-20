# Native Vulkan renderer

hiveField's terminal rendering is being replaced by a fully native Rust
pipeline: no xterm.js, no webview, no third-party GPU renderer. Everything
from the VT parser to the glyph atlas to the swapchain is in this repository,
behind a backend-agnostic graphics interface whose only implementation today
is Vulkan.

> **Status:** the native app is the only hiveField frontend; the legacy
> Tauri + xterm.js tree (`src/`, `src-tauri/`) was removed in the cutover.
> CI and the release workflow build/test the Cargo workspace and publish the
> native assets listed in `install-assets.json`.

## Quick start

```sh
cargo run -p hivefield-app                 # hardware Vulkan
cargo run -p hivefield-app -- --doctor     # device report, no window
cargo run -p hivefield-app -- --help
```

Software Vulkan (lavapipe, SwiftShader) is **never chosen implicitly**. If the
only available device is a CPU device, startup fails with a message naming the
flag; pass it explicitly to allow the CPU device:

```sh
cargo run -p hivefield-app -- --software-vulkan
```

`--doctor` without the flag prints the same refusal and the list of devices it
saw. Other options: `--cwd <DIR>`, `--shell <PROGRAM>`, `--theme <NAME>`,
`--font <FAMILY>`, `--font-size <PX>`, `--no-restore`, `--transparent`,
`--validation` (Khronos validation layers when installed; also
`HF_VK_VALIDATION=1` in debug builds), `--api-info` (print the running app's
control API `{ url, token, pid }` JSON), `--version`, `--help`.
`--transparent` creates an alpha-capable window and clears it to fully
transparent; real desktop transparency needs that flag plus a compositor.
Without it the window clear is opaque black and the opacity setting still
dims the drawn terminal background over it.
Update management: `--check-updates [--prerelease]` (exit 0 up to date, 10
update available, 2 error), `--download-update` (downloads, verifies and
stages under `<config>/dev.hivefield.terminal/updates/<version>/`) and
`--apply-update <staged> <target>` (explicit atomic replace); see
[NATIVE_UPDATER.md](NATIVE_UPDATER.md). Plugins: declarative command plugins in
`<config>/dev.hivefield.terminal/plugins/<dir>/plugin.json`; see
[NATIVE_PLUGINS.md](NATIVE_PLUGINS.md).

Theme, zoom, font choice and the default agent persist in
`<config dir>/dev.hivefield.terminal/native-settings.json` (`default_agent`
holds an agent id; omit or `null` for a plain shell). The tab/split
layout and each pane's working directory are saved per launch directory
(`native-workspace-<hash>.json`) whenever the layout changes and on exit, and
restored on the next launch from that directory (disable with `--no-restore`).

## Control API

The native app starts a loopback-only HTTP/1.1 server on `127.0.0.1` with an
ephemeral port as part of app init and stops it on graceful exit. On startup it
writes `<config dir>/dev.hivefield.terminal/native-api.json`:

```json
{ "url": "http://127.0.0.1:<port>", "token": "<64 hex chars>", "pid": 1234 }
```

The token is random per launch (from `/dev/urandom`). `hivefield --api-info`
prints this file's JSON (or `{}` with a note on stderr when the app is not
running). The file is removed on graceful exit.

Every `/api/*` request needs `Authorization: Bearer <token>` (wrong or missing
token → `401`, non-loopback `Host` → `403`). `/` and `/web/app.css`,
`/web/app.js` are public and serve the embedded web dashboard; opening
`http://127.0.0.1:<port>/?token=<token>` connects it automatically, or paste
the token printed by `--api-info` into the page. The dashboard shows status,
panes and tabs, lets you send input / quick keys, open tabs, split and close
panes, and edit theme/zoom/font size.

| Method | Path | Description |
|---|---|---|
| GET | `/api/status` | `{ version, backend, device, software, theme, zoom, font_size, active_workspace, tabs, panes, broadcast, launch_dir }` (`tabs`/`panes` are counts) |
| GET | `/api/panes` | `[{ id, title, tab, cwd, cols, rows, active, exited, activity, state }]` |
| GET | `/api/tabs` | `[{ index, title, active, panes }]` |
| POST | `/api/tabs` | Open a new tab |
| POST | `/api/panes/split` | `{ "axis": "horizontal" \| "vertical" }` — split the active pane |
| POST | `/api/panes/close` | `{ "pane"?: id }` — close that pane (or the active pane) |
| POST | `/api/input` | `{ "pane"?: id, "data": "..." }` — write text to that pane's PTY, or the active pane / every live pane under broadcast |
| GET | `/api/settings` | `{ theme, zoom, font_size, font_family }` |
| PATCH | `/api/settings` | `{ theme?, zoom?, font_size? }` — applied live and persisted |
| GET | `/api/accessibility` | Current semantic tree: `{ root, focus, nodes: [{ id, role, label, value?, description?, bounds, children, actions?, selected?, checked?, disabled? }] }` |

Errors are JSON `{ "ok": false, "error": "..." }`: unknown route → `404`,
wrong method → `405`, malformed JSON / missing or invalid fields → `400`.
Requests are parsed on connection threads and bridged to the UI thread through
the winit event-loop proxy (`UserEvent::ApiRequest { id, request, reply }`);
the app builds snapshots or mutates state in `user_event` and sends the
response back over the reply channel. `--api-info` and the server live in
`crates/hivefield-app/src/control_api.rs`; the dashboard assets are embedded
from `crates/hivefield-app/web/`.

Background notifications are configured in
`<config dir>/dev.hivefield.terminal/native-notifications.json`:

```json
{ "desktop": true, "ntfy": { "server": "https://ntfy.sh", "topic": "" } }
```

`desktop` shells out to `notify-send` (Linux), `osascript` (macOS) or
PowerShell (Windows) on a worker thread; ntfy is off until `topic` is set, then
posts the message body to `<server>/<topic>` on a worker thread. Missing or
corrupt files fall back to these defaults.

Coding agents launched with worktree isolation (every built-in except Editor,
and custom agents unless `"worktree": false`) get a throwaway detached git
worktree under the **Worktree base dir** setting (default `/tmp`, editable via
Settings → General or `native-settings.json` `worktree_base_dir`) at
`<base dir>/hivefield-worktrees/<repo>-<pane>`
(temp dir when no config dir is available), spawned in that directory. Closing
the pane removes it with `git worktree remove --force`; uncommitted changes in
the worktree are discarded and that is reported in a toast/log line. Outside a
git repository (or when git fails) the agent starts in the original cwd and a
toast explains why.

## Architecture

```
crates/hivefield-gfx        backend-agnostic RHI: handles, resources, pipelines
                            (WGSL shaders), draw commands, device-selection
                            policy (hardware preferred, CPU only with flag),
                            recording mock backend for tests
crates/hivefield-gfx-vk     the only RHI implementation: Vulkan via ash
                            (instance, device selection, swapchain + offscreen
                            surfaces, naga WGSL->SPIR-V, textures, buffers,
                            readback, diagnostics, XCB fallback, MoltenVK flags)
crates/hivefield-render     2D renderer on the RHI: instanced quad pipeline,
                            shelf-packing glyph atlas (cosmic-text + swash),
                            themes in linear light, draw_terminal view
crates/hivefield-term       VT core: vte parser, grid + scrollback, alt screen,
                            scroll regions, SGR, wide chars/combining marks,
                            OSC title/8/52/133/7, Kitty graphics + keyboard
                            protocol, selection, regex search, key/mouse encoders
crates/hivefield-app        winit window + event loop: PTY sessions, tabs, split
                            tree with draggable dividers, tab/status bars, search
                            bar, palette, help overlay, clipboard, IME commit
src-tauri/                  existing backend (PTY hub, git, workspace, API, ...)
                            not yet wired into the native app
src/                        existing Tauri webview frontend (xterm.js, dockview)
```

### The RHI seam

`hivefield-render` and everything above it only see `hivefield_gfx::Rhi`:
opaque `SurfaceId`/`BufferId`/`TextureId`/`PipelineId` handles, neutral
descriptors (`TextureDesc`, `PipelineDesc` with WGSL source, vertex layouts,
push constants), `begin_frame`/`draw`/`end_frame`, and `read_pixels` for
offscreen surfaces. No Vulkan type crosses that line. Adding a second backend
means implementing the trait; no renderer or app code changes.

Shader entry points are discovered from the WGSL module (any names), the
graphics backend compiles WGSL to SPIR-V with naga. The quad shader lives in
`hivefield-render/src/renderer.rs` (`QUAD_WGSL`): per-instance rect, uv rect,
colour and mode (textured, glyph mask, solid).

### Vulkan backend notes

- One code path on every platform. On macOS the instance enables
  `VK_KHR_portability_enumeration` + the `VK_ENUMERATE_PORTABILITY_KHR` flag,
  `VK_MVK_macos_surface` for the AppKit `NSView`, and the device enables
  `VK_KHR_portability_subset` when advertised, so the same backend runs on
  **MoltenVK**. (Implemented, not yet exercised on a Mac in this change.)
- Three render passes (BGRA8 sRGB, RGBA8 sRGB for swapchains, RGBA8 UNORM for
  offscreen); each pipeline is compiled for all three.
- Window surfaces: Xlib, XCB, Wayland, Win32, AppKit. When the loader does not
  expose `VK_KHR_xlib_surface` (e.g. SwiftShader's ICD), the backend opens an
  XCB connection with `libxcb` and uses `VK_KHR_xcb_surface` with the same XID.
- Offscreen surfaces render to an RGBA8 image and read back via a staging
  buffer; this is what the pixel tests use (no display required).
- Logs go to `<config>/dev.hivefield.terminal/logs/hivefield.log`; debug builds
  and `HIVEFIELD_LOG=1` also log to stderr.
- `--doctor` reports backend, device, API version, vendor/device ids, whether
  the device is software, whether software was allowed, the enabled instance
  extensions, queue family and portability-subset status.
- **Limitations:** presentation uses FIFO (vsync); there is no swapchain
  mailbox/tearing control, no MSAA, no subpixel (LCD) text antialiasing, and
  the meaning of colours on an offscreen UNORM target is linear (tests account
  for this).

## Building and testing

```sh
cargo build --workspace
cargo test --workspace                      # unit + offscreen GPU tests
HF_CPU_ICD=/path/to/cpu_icd.json \
  cargo test --workspace                    # exercises the software gate + CPU tests
```

GPU tests run on whatever Vulkan device is visible. In CI, point
`VK_ICD_FILENAMES` at a CPU ICD (SwiftShader or lavapipe) so the tests need no
GPU; the `software_gate` integration test additionally needs
`HF_VK_TEST_CPU_ICD` pointing at the same file (it overrides ICD selection for
its own process and is skipped otherwise).

`scripts/native-smoke.sh` is an end-to-end windowed check: it launches the
binary under `xvfb-run` (unsetting `WAYLAND_DISPLAY` so X11 is used), types a
command, opens a split, the palette, changes theme and runs a search, then
checks that the screenshots actually changed and the app stayed alive. Set
`HF_CPU_ICD` to run it on a CPU ICD (which also asserts that starting without
`--software-vulkan` is refused); leave it unset to use the machine's GPU.

Test coverage today (≈220 tests):

| Crate | What is covered |
|---|---|
| `hivefield-gfx` | device-selection policy (hardware preference, software gating, API floor), flag parsing, mock backend contract |
| `hivefield-gfx-vk` | offscreen clear/readback, textured quads, alpha blending, glyph masks, scissor clamping, multiple instances, validation errors, diagnostics; software gate in its own process; all of it runs on SwiftShader **and** a real Vulkan GPU |
| `hivefield-term` | reflow on resize (soft-wrap tracking, scrollback/cursor/wide-char preservation, alt-screen behavior), VT behaviour through real escape sequences: wrap/wrap-off, scrollback limits, alt screen, regions, origin mode, editing, erase with background, SGR (16/256/truecolor, colon + semicolon forms), wide chars, combining marks, OSC, DSR/DA, modes, Kitty keyboard stack, chunk-split Kitty graphics, save/restore, reset, resize, selection, search, link detection (OSC 8 + bare URL trimming/columns/wide chars), key/mouse encoding |
| `hivefield-render` | atlas packing/dirty tracking, theme colour maths, glyph atlas/cache, monospace family enumeration, ligature run shaping/caching with a ligature font, translucent background blending, draw-list assertions on the mock backend, pixel assertions on Vulkan offscreen (fills, text, terminal cells, cursor, selection, scroll offset, light/dark themes) |
| `hivefield-app` | control-API HTTP request parsing, loopback Host guard, bearer auth, routing/status codes, snapshot JSON builders, real localhost HTTP round-trip against a recording handler, API-info file write/remove and token generation; updater version/asset selection, checksum parsing/verification, safe tar.gz extraction (traversal/symlink rejection), local-HTTP update-check/download/mismatch fixtures, plugin manifest parsing/discovery/deterministic ordering/placeholder quoting/palette entries and PTY execution; split-tree geometry/removal/drag clamping/hit testing, sidebar geometry and session-row hit testing, palette filtering/selection incl. snippet and agent entries, agent definitions/custom-agent merging/`$EDITOR` resolution, agent awareness state machine/timeouts, notification config and decision logic, git worktree create/remove against a real repository,  prompt-mark navigation targets, command-block extraction from OSC 133 (multi-line commands, missing marks, exit codes), opacity/line-height/bold-weight helpers, settings roundtrip with the new fields, workspace-slot save/restore/validation, context-menu clamping/hit testing/navigation, scrollbar pointer→offset mapping, settings-overlay geometry, files-panel geometry and list row hit testing, directory listing (ordering, symlinks, errors), shell-quoting and home shortening, todo.txt parsing/toggling/date arithmetic (civil-from-days) and file roundtrip, winit key mapping and shortcuts, CLI parsing and help text, settings persistence/sanitising (including partial JSON), workspace snapshot/restore/validation, layout↔saved-tree roundtrips, tab close-button geometry, git porcelain-v2 parsing (branches, ahead/behind, staged/unstaged/untracked/conflicted/renamed, quoted paths) and a real-repository check; PTY spawn/IO/resize/kill via real `/bin/sh`; windowed behaviour, workspace restore, theme persistence and the git panel via `scripts/native-smoke.sh` |

## Feature matrix (native app today)

| Area | State |
|---|---|
| Shell in a PTY, colours, truecolor, cursor, wide chars, combining marks | works |
| Reflow on resize (soft-wrap tracking, cursor logical position, wide-glyph integrity, bounded scrollback; alt screen keeps overlap) | works |
| Font ligatures (opt-in shaped runs cached per text/style; `Renderer::set_ligatures` or `TerminalStyle::ligatures`) | works |
| Translucent theme backgrounds (alpha-blended over content below; glyphs/selection stay opaque) | works |
| Tabs, split panes, draggable dividers, focus, close pane, tab cycling | works |
| Scrollback (10k lines), wheel scrolling, Ctrl+Shift+Home/End, scrollbar | works |
| Selection (simple, double-click word, triple-click line, block), copy/paste (bracketed paste) | works |
| Search bar (regex via Alt+R, case-sensitive via Alt+C, indicator chips), highlights, next/prev, jump to match | works |
| Command palette (fuzzy substring filter, shortcuts shown) | works |
| Themes (Hive Dark/Light, Nord, Gruvbox), zoom, help overlay, exited banner + Enter to restart | works |
| Links: OSC 8 and bare URLs, Ctrl+click opens in the browser, pointer + status hint | works |
| Settings persistence (theme/zoom/font) and per-directory workspace restore (tabs, split tree, pane cwds) | works |
| Tab close buttons, middle-click close, attention request on BEL in background, OSC 52 clipboard | works |
| Right-click context menu (copy, paste, select all, clear scrollback, split right/down, close pane; keyboard navigable) | works |
| Scrollbar dragging/click-to-jump in the scrollback | works |
| Settings overlay (Ctrl+Shift+,): theme list, font size/family, line height, bold weight (600/700/800), copy-on-select and cursor-blink checkboxes, opacity −/+; changes apply live and persist | works |
| File explorer panel (Ctrl+Shift+X): lists the active pane's directory (dirs first), keyboard/click navigation, Enter on a file inserts its shell-quoted path, Backspace goes up | works |
| Open Directory picker (Ctrl+Shift+O, palette "Open directory…"): modal folder browser with editable path field (`~` and relative paths accepted, Ctrl+U clears), Up/Down/PageUp/PageDown selection, Enter opens the highlighted folder or typed path, click support; switching projects saves the old workspace, closes its panes, and restores/starts the chosen directory's workspace | works |
| Broadcast input (Ctrl+Shift+B): keyboard, IME text and paste go to every live pane; status-bar indicator | works |
| Mouse drag auto-scroll: dragging a selection above/below a pane scrolls one line per tick and extends the selection | works |
| Todo.txt panel (Ctrl+Shift+U): lists `todo.txt` from the pane's directory, Space/Enter or click toggles completion (writes `x YYYY-MM-DD` / restores the creation date), Up/Down select, wheel/PgUp/PgDn/Home/End and the scrollbar scroll long lists | works |
| Settings overlay font-family picker: ‹ › cycles "System monospace" and every detected monospace family; persisted | works |
| Settings overlay extras: font ligatures toggle (renderer ligature shaping), desktop-notifications toggle (writes `native-notifications.json`), default-agent picker (cycles Shell and every agent for new tabs/fresh workspaces, persisted as `default_agent`); palette "Set ntfy topic…" edits the ntfy topic inline | works |
| Background opacity (0.4–1.0, persisted): scales terminal background alpha on the window clear (opaque black by default; `--transparent` for compositor alpha) | works |
| 10 built-in themes (Hive Dark/Light, Nord, Gruvbox, Dracula, Monokai, One Dark, Tokyo Night, High Contrast Dark/Light) | works |
| Special-keys bar (Ctrl+Shift+S): clickable Esc, Tab, Ctrl+C/D/L/Z, arrows, Home/End, PgUp/PgDn, `| ~ / -`; respects broadcast and cursor-key mode | works |
| Copy-on-select, middle-click paste, drag-and-drop files insert shell-quoted paths, background-tab activity dot | works |
| Copy diagnostics (palette) → clipboard blob with backend/device/app/theme/font/layout info, toast confirmation | works |
| Log file at `<config>/dev.hivefield.terminal/logs/hivefield.log` (plus stderr in debug builds) | works |
| Ten workspace slots (Ctrl+1…9, Ctrl+0, or palette "Workspace N"): hidden slots keep their shells running, all slots persist per launch directory, status bar shows `WS n/10` | works |
| Tab rename: Ctrl+Shift+R or double-click a tab, type + Enter (empty name restores the automatic shell/OSC title); names persist | works |
| Prompt snippets: `snippets.json` in the config dir (`[{"name","text"}]`), offered in the palette as `Snippet: <name>` (filter `snippet <words>`); inserting writes the text to the active pane or all panes while broadcasting | works |
| OSC 133 prompt marks: collected per pane (`A`/`B`/`C`/`D` with absolute line, column and exit code), Ctrl+Shift+Up / Ctrl+Shift+Down (palette: Previous/Next prompt) jump between prompts in the scrollback | works |
| Command blocks from OSC 133: palette "Copy last command output", "Copy last command", "Rerun last command" (rerun writes the command + CR to the active pane only, even while broadcast is on) | works (palette actions only, no block overlay) |
| Coding-agent launcher: built-in agents (opencode, pi, Codex, Copilot, Claude Code, Gemini CLI, Aider, Cursor, Amp, Qwen, Goose, Crush, Cody, OpenHands, Editor) and custom agents from `native-agents.json`; palette `agent <name>` offers "New tab: …" and "Split right: …", `$EDITOR` resolved at launch; a configurable default agent (Settings → "New tab opens" or `native-settings.json` `default_agent`) is used by new tabs, fresh workspaces and Open Directory fallback | works (no worktree isolation yet) |
| Persistent tmux sessions: `native-sessions.json` `{"persistent": true}` runs shell/agent/env panes through `tmux new-session -A -s hivefield-<dir>-<hash>` (deterministic name from cwd/workspace/pane), re-attaches on restore, kills the session on pane close, palette "Toggle persistent tmux sessions" flips + persists the flag; falls back to plain PTYs with a toast when tmux is missing | works |
| Execution environments: `native-environments.json` Docker/SSH profiles (image, dockerArgs, root, privileged, hostNetwork, x11, mountCwd; host, user, port, identityFile, remoteDir, sshArgs), palette `env <name>` → "Env: <name> (new tab)/(split right)" launches the default shell through the builder, titled with the profile; Docker force-removes its container on pane close | works (config-file profiles only; no profile editor UI) |
| Agent awareness & notifications: per-pane output classification (`starting`/`working`/`waiting`/`idle`/`exited`) shown in the sidebar; background transitions fire desktop notifications (`notify-send`/`osascript`/PowerShell) and optional ntfy push from `native-notifications.json`; agent sessions with `worktree` get a throwaway git worktree removed on close | works |
| `Ctrl+Shift+N` opens a new native window (spawns a second `hivefield` process in the active pane's directory); `--demo` launches in a prepared sample project with README and todo.txt | works |
| Right-click context menu also offers Copy last command output / Rerun last command when an OSC 133 block is available; thin separators are drawn under each visible OSC 133 command-end mark in the grid | works |
| Drag a tab from the tab bar into a pane half to merge it as a split (indicator overlay while dragging, axis from the nearer content half) | works |
| Command-block hover highlight: hovering a line inside an OSC 133 block tints the whole block in the grid | works |
| Splash welcome screen on every launch before auto-resume: continue-latest button, quick-start visible agents + shell in the current directory, recent projects with last-opened time and ✕ forget, skip link, Enter/Space continue, Esc skip, scroll for long lists; dropping a folder/file dismisses it and continues (dropped folder becomes the project when nothing is saved here) | works |
| Palette "Set ntfy server…" edits the ntfy server inline; "Reload configuration files" re-reads snippets, agents, environments, notifications, plugins, tmux settings and refreshes open panels without restarting | works |
| Environment editor forms: palette "Add Docker environment…" / "Add SSH environment…" prompts for the profile fields and appends to `native-environments.json`; "remove env <name>" removes a profile | works (advanced flags still edited in the JSON file) |
| Git write actions: palette "Git: stage all changes", "Git: commit…" (message prompt), "Git: discard tracked changes…" (requires typing yes); run in the active pane's directory, then refresh the git panel and toast the result | works |
| Sessions sidebar (Ctrl+Shift+L): workspace slot + launch directory, every pane of the current workspace with title, tab label, colored state word, active highlight and activity dot; click a row to focus it; shortcut reminders | works |
| Git summary in the status bar (branch, ahead/behind, change count) and the Git changes overlay (Ctrl+Shift+G) listing changed files with status letters | works |
| Local HTTP control API (`/api/status`, `/api/panes`, `/api/tabs`, `/api/panes/split`, `/api/panes/close`, `/api/input`, `/api/settings`, `/api/accessibility`), bearer-token auth, `native-api.json` + `--api-info` | works |
| Screen-reader accessibility tree via AccessKit (AT-SPI on Linux, NSAccessibility on macOS, UI Automation on Windows): terminal panes exposed as `Terminal` nodes with visible text, tabs/sidebar/status/settings/palette/todo/files/dir picker/form/context-menu controls with roles, names, values, states, bounds and click/increment/decrement/set-value actions; dialogs are modal and focus follows the app's key-routing order; toasts are live alerts | wire-level verified on Linux (runtime tree + actions); platform screen-reader smoke tests on macOS/Windows still open |
| Embedded web dashboard at `/`: token gate / `?token=`, status, panes, tabs, input + quick keys, new tab, splits, close pane, live theme/zoom/font settings | works |
| Keyboard encoding incl. app-cursor mode and Kitty protocol flags | works |
| Mouse reporting (1000/1002/1003/1004/1006/1005), wheel reporting | works |
| OSC title/clipboard/prompt marks/cwd events, Kitty graphics display | core + rendering work; cwd/prompt marks not yet used by UI chrome |
| Built-in updater: GitHub release check (palette "Check for updates", silent release-build startup check, opt out with `HIVEFIELD_NO_UPDATE_CHECK=1`), `--check-updates` / `--download-update` / `--apply-update`, checksum-verified staging under `<config>/dev.hivefield.terminal/updates/<version>/`, no automatic binary replacement | works ([docs/NATIVE_UPDATER.md](NATIVE_UPDATER.md)) |
| Native command plugins: `plugin.json` under `<config>/dev.hivefield.terminal/plugins/<dir>/`, palette entries `Plugin: <name>: <title>`, `{cwd}` / `{selection}` shell-quoted placeholders, runs in the active pane | works ([docs/NATIVE_PLUGINS.md](NATIVE_PLUGINS.md)) |
| IME commit | basic (`Ime::Commit` writes text) |
| Linux X11 + Wayland surfaces, Windows surface, macOS MoltenVK surface | code paths present; verified at runtime on Linux X11 only |

## Remaining work

The native app is a working slice, not the full feature set of the Tauri app.
In rough priority order:

1. **macOS and Windows runtime validation** — the CI test matrix now builds/tests
   the workspace on macOS (MoltenVK) and builds/tests-compiles on Windows, but
   the app has not been run interactively on either platform by the authors yet;
   treat those builds as best-effort until someone runs the windowed smoke
   check there.
2. **Wire the existing backend into the native app** — `src-tauri/src` holds
   the git worktrees/status/graph, workspace persistence, agent profiles,
   environments (Docker/SSH), tmux sessions, local HTTP API + web dashboard,
   updater, notifications, plugins. The native app now has its own PTY code
   (`session.rs`), tmux-backed persistent sessions (`tmux.rs`) and
   Docker/SSH environment builders (`envs.rs`), configured via
   `native-sessions.json` / `native-environments.json`; the HTTP API (`control_api.rs`), updater (`updater.rs`), notifications
   (`notify.rs`) and the native plugin command host (`nplugins.rs`) are now
   implemented; remaining backend pieces are git worktree/rollback actions,
   agent/workspace chrome and cutover.
3. **Chrome parity** — worktree isolation for agent sessions, agent
   full settings pages (notification/environment profiles are config-file
   based for now), a UI toggle for font ligatures (renderer support is opt-in
   via `Renderer::set_ligatures` / `TerminalStyle::ligatures`), per-block
   overlay / context-menu actions and a UI control for theme alpha. (Git
   changes, file explorer, todo.txt, broadcast, agent awareness,
   notifications, worktree isolation, tmux sessions, environments, control
   API + dashboard, updater and plugin commands are now native; the git panel
   is read-only and refreshes from `git status` every couple of seconds; the
   settings overlay covers themes, font size, font family, line height, bold
   weight, copy-on-select, cursor blink and opacity; last-block copy/rerun
   actions exist in the palette.)
4. **Terminal details** — clickable/hoverable command-block UI (OSC 133 blocks
   are parsed and usable via palette actions, but not drawn or selectable in
   the grid); on Linux/Windows real transparency needs `--transparent` plus a
   compositor and has only been smoke-tested without alpha. Reflow on resize,
   ligature shaping and translucent background blending are implemented.

5. **Accessibility follow-ups** — the AccessKit tree (`crates/hivefield-app/src/accessibility.rs`,
   `src/app/a11y/`) now exposes the chrome, overlays and terminal text, and
   actions drive the same handlers as mouse/keyboard input. Remaining:
   platform screen-reader smoke tests on macOS/Windows, richer terminal text
   selection/caret geometry for magnifiers, and live-region announcements for
   agent state changes beyond the existing toast alert.
6. **Plugins** — the native plugin host is declarative (shell-command
   templates); the JS plugin host from the Tauri app has no webview to run in,
   so JavaScript plugins/events are not supported natively.
