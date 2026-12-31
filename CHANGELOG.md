# Changelog

All notable changes to hiveField Terminal are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

> **Note:** releases `0.2.0` and earlier describe the removed Tauri v2 +
> xterm.js application. Since the native cutover, hiveField is a native Rust
> app (custom Vulkan/MoltenVK renderer, own VT core and renderer, winit UI);
> several earlier Tauri features (for example `--tui`, the JS plugin host, the
> right git sidebar with graph/branch management, and the `/v1` HTTP API) were
> **not** carried over. The current feature set is in
> `docs/FEATURES.md`. Release builds no longer embed a build number; they
> report the plain `CARGO_PKG_VERSION`.

## [Unreleased]

### Added

- **Complete native git panel**: per-file stage/unstage/discard with
  confirmation, commit history with a simple lane graph, branch create/switch
  (including remote tracking checkout), background fetch/pull/push with
  status and error reporting, and confirmed soft/mixed/hard rollback or
  checkout of commits.
- **Native Rust application** (`crates/hivefield-app`) replacing the Tauri +
  xterm.js frontend/back end: no webview, no browser engine, no third-party GPU
  renderer. The Cargo workspace contains the backend-agnostic RHI
  (`hivefield-gfx`), Vulkan/MoltenVK implementation (`hivefield-gfx-vk`), VT
  core (`hivefield-term`), 2D renderer (`hivefield-render`) and winit app.
- **Custom Vulkan renderer**: device-selection policy (hardware preferred;
  software Vulkan only with explicit `--software-vulkan`), WGSL-to-SPIR-V via
  naga, instanced quad pipeline, shelf-packing glyph atlas, cosmic-text/swash
  shaping and ligature caching, offscreen readback, XCB fallback and MoltenVK
  portability flags. `--doctor` reports device diagnostics.
- **Own VT core**: 10,000-line scrollback, reflow on resize, alternate screen,
  scroll regions, truecolor/256/16 colours, wide chars + combining marks, OSC
  0/2/7/8/52/133, Kitty graphics (direct/chunked RGB/RGBA/PNG, transmit/
  display/put at cursor) and Kitty keyboard protocol, mouse reporting
  (1000/1002/1003/1004/1005/1006), bracketed paste, app-cursor mode, selection
  (word/line/simple), regex search, links and plain-text transcript export.
- **Terminal UI/workflow**: tabs, split panes with draggable dividers and
  automatic balancing, drag-tab-to-split, tab rename/activity dots, ten
  workspace slots, per-directory workspace restore, splash screen with recent
  projects and quick starts, Open Directory picker (switches the window's
  project), selection auto-scroll and scrollbar drag, context menu, command
  palette, help overlay, search bar (`Alt+R` regex, `Alt+C` case), copy-on-
  select, middle-click paste, broadcast input (`Ctrl+Shift+B`), special-keys
  bar, focus/hover link handling, pane maximize (`Ctrl+Shift+M`, context menu,
  palette), prompt snippets (`snippets.json`), IME commit, 10 themes (incl.
  high contrast), zoom, opacity, font family/size/line-height/bold weight/
  ligatures, cursor blink and log file.
- **Coding agents**: built-in launcher (opencode, pi, Codex, Copilot, Claude
  Code, Gemini CLI, Aider, Cursor, Amp, Qwen Code, Goose, Crush, Cody,
  OpenHands, Editor/`$EDITOR`), custom agents from `native-agents.json`,
  configurable default agent, throwaway detached git worktrees under the
  configurable worktree base dir (default `/tmp`), output-derived awareness
  states (`starting`/`working`/`waiting`/`idle`/`exited`), and background
  desktop/ntfy notifications.
- **Sessions and environments**: tmux-backed persistent sessions
  (`native-sessions.json`, deterministic session names), Docker profiles
  (bind-mounted cwd, root/privileged/host-network/X11/extra args, container
  cleanup) and SSH profiles (port/user/identity/extra args/remote dir/X11) from
  `native-environments.json`, plus palette add/remove environment forms.
- **Panels**: left auto-revealed/pinnable sessions sidebar with agent drag
  sources and drag-to-split, file explorer (active pane's directory, shell-
  quoted path insertion), todo.txt panel (toggle completion, keyboard/wheel/
  scrollbar scrolling, right-click/D/A task dispatch to independent agent tabs
  with live assignment/activity badges), git status summary and changes overlay with palette
  stage-all/commit/discard-tracked actions, and a two-page settings overlay
  (General and Agents).
- **Automation**: loopback-only HTTP control API on an ephemeral port with
  bearer token in `native-api.json` + `hivefield --api-info`, embedded web
  console, declarative command plugins (`plugin.json`, reloadable), built-in
  updater (`--check-updates`/`--download-update`/`--apply-update` with SHA-256
  verification and safe staging, palette check, silent release-build startup
  check), and a windowed `scripts/native-smoke.sh` test.
- **Shell PATH resolution**: GUI launches query the user's login/interactive
  shell once and put its `PATH` ahead of the inherited one for panes/agents.
- **Packaging/CI**: native Linux/macOS/Windows release workflow
  (`hivefield-linux-x86_64.tar.gz`, `hivefield-macos-arm64.tar.gz`,
  `hivefield-windows-x86_64.exe`, `checksums.txt`), install scripts with
  checksum verification and launcher entries (`.desktop`+icon, macOS `.app`
  bundles, Start Menu shortcuts, demo launchers), and a cross-platform test
  matrix (Linux lavapipe + smoke, macOS MoltenVK, Windows build/test-compile).
- **Auto-balance panes** (default on): splitting, closing, merging tabs and
  drag-placing panes rebalances split ratios; disable in **Settings → General
  → Auto-balance panes** or with `auto_balance_panes: false` in
  `native-settings.json` to keep manual ratios. The explicit **Balance panes**
  action (`Ctrl+Shift+A`) still works when disabled.
- **Mouse selection and copy**: drag selection, double-click words, triple-click
  lines and copy-on-select work even in mouse-reporting terminals by holding
  **Shift** to bypass program mouse reporting (Shift also restores local
  right-click/middle-click/wheel/scrollbar handling). A plain single click does
  not copy on release.
- **Transcript export**: **Copy transcript** and **Save transcript…** in the
  command palette and pane context menu export the active pane's plain-text
  scrollback plus visible grid (ANSI styling/OSC/CSI stripped, trailing blanks
  removed) to the clipboard or a new timestamped file with a `~`/relative path
  form.
- **Compatibility demo** (`hivefield --demo`): prepares/uses a sample project
  with `README.md` and `todo.txt` under the config directory and launches there.

### Changed

- Version is single-sourced across `package.json`, root `Cargo.toml`
  `[workspace.package]` and `Cargo.lock` workspace crates via
  `scripts/version.ts`; release assets follow `install-assets.json`.
- Release notes are generated by git-cliff; `install.sh`/`install.ps1` and the
  updater share the asset-name and `checksums.txt` contract.
- The repository's docs were refreshed for the native app; Tauri-era plan/plugin
  docs are marked as archived.

### Fixed

- Dragging inside a terminal pane now selects text even when the program has
  mouse reporting enabled (for example full-screen agent TUIs): left presses
  are held until release, drags become a local selection, and clicks are still
  forwarded to the program. The auto-revealed sidebar waits for a short edge
  dwell and stays out of the way while a button is held, so selections near
  the left edge are not intercepted.
- Pane rendering no longer goes mostly blank until refresh when the glyph atlas
  overflows mid-frame (ligature glyph bitmaps shared, bounded run cache, stale
  frames redrawn).
- Intermittent lag while multiple terminals stream output: PTY reads coalesce
  in a bounded per-pane buffer with one wake per rendered frame and ack-based
  backpressure, bounded per-frame VT parsing, allocation-free hot paths, cached
  awareness scans/draw lists, and no background-tab redraws.
- Agent worktrees are named `<repo>-<HHMM>-<DD>-<adjective>-<animal>` directly
  under the configurable worktree base dir (default `/tmp`), never reuse an
  existing path (the name re-rolls on collisions), preserve stale-directory
  cleanup guards, and live outside the app config directory.
- Normal scrolling added to the todo.txt panel (wheel, PgUp/PgDn/Home/End,
  scrollbar).
- Open Directory now switches the window's project (saves/closes the old
  workspace, restores/starts the target's workspace).
- Resolve the user shell PATH for panes/agents so GUI launchers find
  shell-profile tools.
- Added apt dependencies/types and lavapipe ICD lookup to CI, serialized
  Vulkan backend creation for MoltenVK, made pane/tab/sidebar layout and hit
  testing geometry testable, and expanded workspace/pane restoration tests.

### Removed

- The Tauri v2 frontend/back end (`src/`, `src-tauri/`), xterm.js/dockview
  frontend, Ghostty canvas renderer, fixed-port `/v1` control API, JavaScript
  plugin host, and their tests/docs.

## [0.2.0] - 2026-11-30

Historical release of the former Tauri + xterm.js application (not the current
native feature set): web dashboard at `127.0.0.1:4777`, `/v1` loopback API,
JS plugin host, agent awareness/profiles/task dispatch, Docker/SSH
environments, tmux sessions, command blocks, right git sidebar, special-keys
bar, regex/whole-word search, pane maximize, reopen closed session, Kitty
graphics, high-contrast/accessibility options, `--tui`, project bootstrap and
compatibility demo. Several of these were not ported to the native app; see
`docs/FEATURES.md`.

## [0.1.2] - 2026-08-09

Historical Tauri application release. Added a configurable default agent,
built-in updater UI, `--doctor` diagnostics, keybinding search, tab cycling,
fullscreen/maximize shortcuts, todo.txt renderer, snippets, per-project
layouts, dictation and single-sourced version files; changed the renderer back
to xterm.js.

## [0.1.1] - 2026-08-09

Historical Tauri application release: initial public tabbed/split-pane
terminal with `$SHELL` PTYs, agent worktrees, workspace persistence, themes,
search, notifications, drag & drop, agents and Linux/macOS/Windows installers.

## [0.1.0] - 2026-08-06

First tagged build of hiveField Terminal (Tauri app).

[Unreleased]: https://github.com/TiWo2012/HiveField/compare/v0.2.0-dev.22...dev
[0.2.0]: https://github.com/TiWo2012/HiveField/compare/v0.1.2-build.11...v0.2.0-dev.21
[0.1.2]: https://github.com/TiWo2012/HiveField/compare/v0.1.1-build.10...v0.1.2-build.11
[0.1.1]: https://github.com/TiWo2012/HiveField/compare/v0.1.0-build.7...v0.1.1-build.10
[0.1.0]: https://github.com/TiWo2012/HiveField/releases/tag/v0.1.0-build.3
