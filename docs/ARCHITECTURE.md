# Architecture

hiveField Terminal is a native Rust desktop application. There is no webview,
JavaScript frontend, xterm.js or browser engine; the UI, terminal emulation,
text shaping and Vulkan draw calls are all in this repository. The removed
Tauri/xterm.js architecture is preserved in Git history and summarized at the
end of this file.

## Workspace layout

```
Cargo.toml                      workspace: 5 crates, shared version 0.2.0
crates/hivefield-gfx            backend-agnostic RHI trait + device policy + mock
crates/hivefield-gfx-vk         Vulkan/MoltenVK RHI implementation (ash + naga)
crates/hivefield-term           VT terminal core (vte): grid, scrollback, input
crates/hivefield-render         2D renderer: fonts, glyph atlas, terminal view
crates/hivefield-app            the `hivefield` binary: winit app, UI, PTY, APIs
scripts/                        version, asset-contract test, windowed smoke test
install.sh / install.ps1        release installers + launcher registration
install-assets.json             release asset naming contract (single source)
```

### `hivefield-gfx` — graphics interface

Defines the `Rhi` trait and opaque handles (`SurfaceId`, `BufferId`,
`TextureId`, `PipelineId`), descriptors for buffers/textures/pipelines (WGSL
shader source, vertex layouts, push constants), draw commands/scissor/clear,
and `read_pixels`. Contains the pure device-selection policy
(`select_device`): hardware kinds are ranked discrete > integrated > virtual >
other; devices must support the surface and Vulkan 1.1; a CPU device is
returned only when `allow_software` is set and no hardware device is usable.
Also provides `MockBackend` with a call/draw recorder for renderer tests.

### `hivefield-gfx-vk` — Vulkan backend

The only `Rhi` implementation, using `ash` and compiling WGSL to SPIR-V with
`naga`. Creates the instance (surface extensions per platform, portability
enumeration on macOS), selects a device through the shared policy, creates
the device/queue, window or offscreen surfaces, swapchain, render passes,
textures, buffers and pipelines, and dispatches draw commands. Backend
creation is serialized with a mutex for MoltenVK. Diagnostics feed
`--doctor`/the diagnostics blob. Offscreen RGBA8 surfaces support pixel tests
without a display.

### `hivefield-term` — terminal core

Pure terminal state with no GPU/windowing dependency:

- `Term` — `vte` parser callbacks (`perform.rs`), grid, scrollback
  (`SCROLLBACK_LIMIT = 10_000`), reflow on width resize, alternate screen,
  scroll regions, insert/delete/erase operations, SGR (16/256/truecolor,
  colon/semicolon), wide chars + combining marks, cursor save/restore, modes
  (auto-wrap, origin, insert, auto-cursor, cursor visibility, focus events,
  bracketed paste, mouse 1000/1002/1003/1004/1005/1006, Kitty keyboard
  push/pop/set/query), OSC 0/2 titles, OSC 7 working directory, OSC 8 links,
  OSC 52 clipboard store, OSC 133 prompt marks, and kitty graphics APC
  parsing (direct/chunked RGB/RGBA/PNG, transmit/display/put at cursor).
  Responses (DSR, DA, Kitty keyboard/graphics replies) are queued for the PTY.
- `selection.rs` — simple/word/line selection and text extraction with wide
  character/continuation handling.
- `search.rs` — regex/literal whole-word search across scrollback + grid with line/column
  matches, next/prev navigation and byte->column mapping.
- `links.rs` — OSC 8 and bare URL link lookup at a cell.
- `input.rs` — key -> byte encoding honoring application-cursor mode and the
  Kitty keyboard protocol; bracketed-paste encoding.
- `mouse.rs` — X10, SGR 1006 and UTF-8 1005 mouse encoders honoring mouse modes.
- `kitty.rs` — image storage and placements.

### `hivefield-render` — renderer

Builds on the RHI only:

- `fonts.rs` — cosmic-text/swash font loading, monospace family enumeration,
  shaping/caching, ligature runs, glyph lookup/metrics.
- `atlas.rs` — shelf-packing RGBA glyph atlas with dirty-region tracking and
  reset when full.
- `theme.rs` — linear-light RGBA colour maths and the 10 built-in themes.
- `renderer.rs` — instanced quad pipeline (`QUAD_WGSL`) for solid rects,
  textured glyph masks and images; `draw_text`, `fill_rect`, `stroke_rect`,
  `draw_terminal_cached` (per-pane quad cache, glyph atlas, ligatures,
  selection/search/cursor, Kitty image placements, scrollbar) and frame
  presentation.

### `hivefield-app` — application binary

`main.rs` handles logging, CLI parsing, `--doctor`, `--api-info`,
`--check-updates`/`--download-update`/`--apply-update`, `--demo` and launching
`app::run`. Modules:

| Module | Responsibility |
|---|---|
| `app.rs` | `App` state, winit `ApplicationHandler`, rendering of chrome/overlays, keyboard/mouse/IME handling, pane/tab/workspace lifecycle, settings actions, context menu, palette, search, file explorer, todo, git panel, settings UI, splash, forms, control-API request handling |
| `session.rs` | Per-pane PTY spawn/write/resize/kill; coalesced per-pane output buffer (256 KiB cap), single queued wake-up per frame, 32 KiB/frame drain, ack-based flow control; `UserEvent` definitions |
| `layout.rs` | Pure split-tree model (`Layout`: leaf/split, split/merge/remove/balance/rects/dividers/drag), `Tab` |
| `ui.rs` | Pure screen geometry/hit-testing: bars, tabs, sidebar, panels, palette, context menu, settings pages, todo list, special keys, directory picker, splash helpers |
| `config.rs` | `native-settings.json` load/save/sanitize, ranges and defaults |
| `workspace_store.rs` | Per-directory save layout files, ten slots, recent-project listing/removal |
| `agents.rs` | Built-in agent list, `native-agents.json` custom merge, `$EDITOR` resolution |
| `worktree.rs` | Detached throwaway git worktree allocation (timestamped adjective-animal names under the base dir, collision re-roll), review status (changed files + diff stats + commits ahead + stale detection), commit/keep/land (cherry-pick into main) actions, cleanup outcomes and stale scanning, removal with path safety |
| `envs.rs` | Docker/SSH profile parsing/validation and command building; container cleanup |
| `tmux.rs` | tmux availability, deterministic session names, new-session/kill command construction, `native-sessions.json` |
| `awareness.rs` | Output-tail classification state machine (`starting`/`working`/`waiting`/`idle`/`exited`) |
| `notify.rs` | `native-notifications.json`, desktop/ntfy dispatch, transition policy |
| `snippets.rs` | `snippets.json` parsing/loading |
| `files.rs` | Directory listing/ordering, path-input resolution, shell quoting, home shortening |
| `todo.rs` | `todo.txt` line parsing, completion toggling/date formatting, file update |
| `gitinfo.rs` | `git status --porcelain=v2` and `git diff --numstat` parsers, repo discovery, ref/log/branch parsing, per-file stage/unstage/discard, commit, branch checkout/create, fast-forward pull/fetch/push, rollback |
| `gitgraph.rs` | Commit-graph lane/edge layout for the git panel history tab |
| `blocks.rs` | OSC 133 mark recording, command-block extraction, separator rows |
| `commands.rs` | Built-in `Command` enum, labels, default shortcuts, palette filtering |
| `keys.rs` | winit key/modifier -> `Command` shortcut mapping and terminal key conversion |
| `splash.rs` | Splash layout geometry, hit-testing, path/time formatting |
| `shell_env.rs` | Query the login/interactive shell at startup and merge its `PATH` ahead of the inherited one |
| `nplugins.rs` | Declarative plugin manifest discovery/validation, placeholder substitution and palette filtering |
| `updater.rs` | GitHub release check, semver/numeric comparison, asset selection, `checksums.txt` verification, safe tar.gz extraction/staging, atomic apply, startup-check policy |
| `control_api.rs` | HTTP parsing, Host guard, bearer auth, route table, embedded dashboard/asset serving, `native-api.json` lifecycle, UI-thread bridge |

## Runtime data flow

1. **Spawn** — `App::spawn_pane_ex` builds `SpawnOptions` (default shell +
   `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=hivefield`,
   resolved login-shell `PATH`), optionally wraps the command for a Docker/SSH
   environment or tmux persistent session, then calls `session::spawn_session`.
   The PTY reader thread reads chunks into the pane's coalesced `OutputPipe`
   (blocking at 256 KiB of unread output) and emits at most one
   `UserEvent::Output { pane }` until the UI acks.
2. **Event loop** — winit delivers `UserEvent`s: `Output` drains at most 32 KiB
   into the pane's `Term` and processes terminal responses/events (title,
   clipboard, bell, OSC 133 marks, awareness updates, search refresh, redraw);
   `Exit` flushes final output, records the exit code and awareness transition;
   `Git` stores background status results; `ApiRequest` is answered on the UI
   thread; `UpdateCheck` updates the Settings → Updates state and toasts the
   result; `UpdateInstall` records the installed/staged outcome.
3. **Render** — `render_frame` syncs each pane's grid/Pty size to its layout
   rect, draws cached terminal quads and chrome/overlays into the renderer's
   instanced quad list, then submits the frame through the RHI to Vulkan.
   After a frame is presented, `ack_pty_output` releases the output pipes.
4. **Input** — global shortcuts are matched first (`keys::shortcut`); then
   focused overlays (palette/search/settings/rename/form/ntfy/dir picker/todo/
   files) consume keys; otherwise `keys::to_terminal_key` + `encode_key` writes
   to the input target(s) (active pane or all live panes during broadcast).
   Mouse handling covers selection/auto-scroll, scrollbar drag, divider drag,
   tab drag-to-split, sidebar agent drag, context menu, links and terminal
   mouse reporting.
5. **Persistence** — settings persist on change; workspace snapshots save on
   layout changes/exit to a per-directory file; `native-api.json` is written at
   startup and removed on exit; app exit saves workspace/settings, stops the
   API server and tears down panes.

## Testing

Unit tests live beside modules (`#[cfg(test)]`) and integration tests live in
`crates/hivefield-term/tests/vt.rs`, `crates/hivefield-render/tests/render.rs`
and `crates/hivefield-gfx-vk/tests/{offscreen,software_gate}.rs`. The renderer
is tested against `MockBackend` and real offscreen Vulkan surfaces. The windowed
smoke test is `scripts/native-smoke.sh`. See [NATIVE_VULKAN.md](NATIVE_VULKAN.md)
for commands, CI details and the per-crate coverage summary.

## Archived Tauri architecture

Before the native cutover, `src/` held a TypeScript/dockview/xterm.js frontend
and `src-tauri/` held a Tauri v2 Rust backend communicating over Tauri IPC
(`pty://output`, `pty_spawn`, `git_status`, etc.), with a fixed-port `/v1` HTTP
API and a JavaScript plugin host. Those directories and their IPC contract are
gone from the current tree; the docs in Git history (or their archived notes in
`docs/`) describe that removed app, not this one.
