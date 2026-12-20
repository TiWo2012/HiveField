# Changelog

All notable changes to hiveField Terminal are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Release builds also carry a build number (for example `v0.1.2-build.11`), which
is part of the release tag rather than the app version.

## [Unreleased]

### Added

- **Open Directory** in the native app: `Ctrl+Shift+O` (or the command palette)
  opens a modal folder browser with an editable path field and directory list;
  choosing a folder switches the window's project, saving the old workspace and
  restoring or starting the chosen directory's workspace. The file explorer
  moved to `Ctrl+Shift+X`.
- Configurable **default agent** for the native app: Settings → "New tab
  opens" cycles `Shell` and every built-in/custom agent (also persisted as
  `default_agent` in `native-settings.json`). New tabs, fresh workspaces and
  Open Directory fallback launches use it instead of always starting a shell.
- **Auto-balance panes** can be disabled in Settings → General (or with
  `auto_balance_panes: false` in `native-settings.json`), keeping manual split
  ratios when splitting, closing, merging or drag-placing panes. The explicit
  **Balance panes** action (`Ctrl+Shift+A`) still balances on demand.

### Fixed

- Rendering no longer goes mostly blank (with only newly drawn glyphs
  visible) until the next redraw when the glyph atlas fills up mid-frame.
  Shaped ligature runs now share atlas bitmaps by glyph image and the run
  cache is bounded, and a frame whose atlas was reset while being built is
  dropped and redrawn immediately instead of presenting stale glyph UVs.
- Intermittent lag when a terminal streams output: PTY reads now coalesce in
  a per-pane buffer that hands the UI at most one wake-up per rendered frame,
  with backpressure when the reader gets ahead (instead of queueing one event
  per 16 KiB read). Rendering also avoids per-cell glyph-key allocations and
  per-frame swapchain image queries.

## [0.2.0] - 2026-11-30

### Added

- A built-in **web dashboard** served by the local control API at
  `http://127.0.0.1:4777/` (also **File → Web Dashboard** and the command
  palette). It shares live state with the desktop windows: pane/session list,
  terminal transcript with input and common keys, workspace switching,
  broadcast/sidebar toggles, git status/commits, and a file browser — one
  browser view of the whole project, token-protected like the API.
- A **loopback HTTP control API** with the `hivefield` agent skill, so agents
  can open, split, focus, and close panes, send input, read output, and drive
  workspaces.
- A **plug-in host and runtime API**: manifest discovery, palette commands,
  lifecycle events, documentation, and a runnable example plug-in.
- **Agent awareness** — sessions are classified as starting/working/waiting/
  idle/exited in the sidebar, status bar, and API, with a notification when an
  agent is blocked — plus per-agent **profiles** (command, args, worktree,
  startup prompt) and **task dispatch** that assigns `todo.txt` tasks to
  independent agent sessions.
- **Docker and SSH execution environments** per agent, including X11
  forwarding.
- **tmux-backed persistent sessions** that survive window and app restarts.
- **Command blocks**: prompt-boundary detection turns scrollback into
  navigable blocks that can be rerun, have their output copied, or be jumped
  to the first failure.
- A **right sidebar** with a git graph, commit controls, and a file explorer,
  plus **Open Directory** (`Ctrl+Shift+O` and **File → Open Directory…**).
- A **special-keys bar** above the status bar, a broadcast palette command,
  and better terminal find with regular expressions and whole-word search.
- **Pane maximize/zoom** (`Ctrl+Shift+M`), the **balance-panes** action, and
  **reopen last closed session** (`Ctrl+Shift+Z`).
- **Kitty graphics protocol** support for inline terminal images.
- Six new bundled themes plus **high-contrast themes** and accessibility
  options (reduce motion, focus indicators, reduce transparency).
- An experimental terminal UI behind `hivefield --tui`.
- Bootstrapping of blank projects (AGENTS.md/README/license/.gitignore and
  optional `git init`) from the splash screen and command palette.
- An auto-installed **compatibility demo workspace** and launcher entry,
  shipped with every release.
- An icon for the Linux installer and updater bundles, a dev-build indicator
  in the window title bar, and an update check on startup.
- Cross-platform CI: tests on Linux, macOS, and Windows, with release
  executables and launcher entries for every platform (`.desktop` entry on
  Linux, Start Menu on Windows, Launchpad on macOS), coverage reporting and
  CI gates, and dev prereleases with a selectable stable/dev update source.
- `CHANGELOG.md` and `.editorconfig` to keep release notes and editor settings
  consistent.
- A `bun run setup` command that installs the checked-in `.githooks/pre-commit`
  hook. It runs the frontend build/typecheck and Rust tests when their files
  change, and can be bypassed with `git commit --no-verify`.

### Changed

- The frontend is split into feature modules instead of a handful of large
  files, with a shared Tauri IPC preload stub for tests.
- One release-asset naming contract is shared by the updater, `install.sh`,
  and `install.ps1`.
- Dependencies were upgraded to the latest compatible versions, and the README
  was trimmed with detail moved into `docs/`.

### Fixed

- **Open Directory** (and recent projects on the splash screen) now switches
  the window to the chosen folder instead of only opening one pane there:
  new panes spawn in that directory, agent sessions get throwaway git
  worktrees from *that* repository, and the window's saved workspace, git
  sidebar, and file explorer follow it — matching launching hiveField from a
  terminal in the folder.
- Windows test binaries now embed and link the app manifest, fixing
  `STATUS_ENTRYPOINT_NOT_FOUND` at startup.
- Output from busy terminals no longer floods the UI when many sessions stream
  at once. PTY reads are coalesced into short batches before crossing into the
  webview, the sidebar re-renders at most once per frame, unchanged tab titles
  no longer trigger a full re-render, and per-tab quiet timers are no longer
  re-armed for every output chunk.
- Maximizing a pane no longer sends a PTY resize storm, and context menus now
  target the right-clicked pane.
- The file explorer no longer hangs when expanding a folder.
- Git controls are no longer pinned to the window's left edge.
- A CSP is enforced and file IPC paths are scoped.
- `todo.txt` task text is escaped before tag highlighting.
- Dev-release CI passes on the full platform matrix, and coverage artifacts no
  longer leak into published releases.

## [0.1.2] - 2026-08-09

### Added

- Configurable default agent (**Settings → Agents**), including an option to
  open no agent.
- Built-in updater that checks GitHub releases, shows the release changelog,
  and installs the latest build with a progress bar.
- `hivefield --doctor` diagnostics command and a **Copy diagnostics** command
  palette entry.
- Keybinding search in Settings and the command palette.
- Tab cycling with `Ctrl+Tab` / `Ctrl+Shift+Tab`.
- Fullscreen a split or tab with `Ctrl+F`.
- Pane maximize/zoom with `Ctrl+Shift+M`.
- Custom `todo.txt` renderer with live refresh when the file changes.
- Search-copy-paste improvements, configurable prompt snippets, and pane
  layouts that persist per project.
- Built-in dictation, with cloud dictation as the default engine and local
  Whisper support as an optional feature.

### Changed

- Terminal rendering moved back to xterm.js after the ghostty canvas
  experiment.
- Version is now single-sourced across `package.json`, `Cargo.toml`, and
  `tauri.conf.json`.

### Fixed

- The updater no longer reports a spurious update when only the build number
  differs.
- Sending a task or selection now targets the newly created agent session
  instead of a stale one.
- Numerous terminal rendering, PTY sizing, focus, and paste issues.
- Settings schema is versioned so existing settings are no longer silently
  corrupted.

## [0.1.1] - 2026-08-09

### Added

- Initial public release: tabbed, split-pane terminal with sessions running
  `$SHELL` in a PTY, isolated git worktrees for coding agents, workspace
  persistence, themes, search, notifications, and drag & drop.
- Support for launching coding agents (opencode, pi, Codex, Claude Code,
  Gemini CLI, Aider, Cursor, Cody, and others).
- Linux, macOS, and Windows installation via `install.sh` / `install.ps1`.

### Changed

- Frontend decomposed from a single `main.ts` monolith into feature modules,
  with tests and documentation drift guards.

## [0.1.0] - 2026-08-06

### Added

- First tagged build of hiveField Terminal.

[Unreleased]: https://github.com/TiWo2012/HiveField/compare/v0.1.2-build.11...dev
[0.1.2]: https://github.com/TiWo2012/HiveField/compare/v0.1.1-build.10...v0.1.2-build.11
[0.1.1]: https://github.com/TiWo2012/HiveField/compare/v0.1.0-build.7...v0.1.1-build.10
[0.1.0]: https://github.com/TiWo2012/HiveField/releases/tag/v0.1.0-build.3
