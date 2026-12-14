<p align="center">
  <img src="assets/logo-badge.svg" width="112" alt="hiveField logo: a robotic beehive spaceship orbited by worker bees">
</p>

# hiveField Terminal

A desktop terminal built with **Tauri v2** (Rust) and **xterm.js**, designed
for coding-agent workflows. Every session runs your real `$SHELL` in a PTY,
with first-class support for launching coding agents (opencode, pi, Codex,
Claude Code, Gemini CLI, Aider, Cursor, Cody, and more) in isolated git
worktrees — all inside a tabbed, split-pane interface.

[![CI](https://github.com/TiWo2012/HiveField/actions/workflows/test.yml/badge.svg)](https://github.com/TiWo2012/HiveField/actions/workflows/test.yml)
[![Platforms](https://img.shields.io/badge/platform-linux%20%7C%20macos%20%7C%20windows-blue)](#installation)

---

## Quick Start

Download the latest release from the [releases page](https://github.com/TiWo2012/HiveField/releases)
and launch it from your project directory:

```sh
cd my-project
hivefield
```

It opens in that directory and remembers your layout per project — the next
time you launch from `my-project`, your tabs and splits are restored.

To open another project in the current window, press `Ctrl+Shift+O` or use
**File → Open Directory…** — pick a folder and the window switches to that
project (its saved layout is restored, new panes spawn there, and agent
sessions get worktrees in that repo). To open a new window for a different
project, press `Ctrl+Shift+N` or use **File → New Window**.

Opening a folder with nothing in it offers to bootstrap the project: an
`AGENTS.md` starter, `README.md`, `.gitignore`, an optional MIT/ISC `LICENSE`,
and a fresh `git init` with an initial commit. Run the same flow any time from
the command palette (**Bootstrap project…**); existing files are never
overwritten.

### Native Vulkan renderer

The next-generation frontend is a fully native Rust application with its own
Vulkan renderer (MoltenVK on macOS), VT core, font shaping and UI — no
xterm.js, no webview. It is built from the Cargo workspace at the repository
root and currently runs as:

```sh
cargo run -p hivefield-app                  # hardware Vulkan
cargo run -p hivefield-app -- --doctor      # device report without a window
cargo run -p hivefield-app -- --software-vulkan   # explicit CPU Vulkan opt-in
```

See [docs/NATIVE_VULKAN.md](docs/NATIVE_VULKAN.md) for the architecture,
feature status and testing (including `scripts/native-smoke.sh`).

### Experimental TUI

```sh
hivefield --tui
```

Starts a lightweight terminal-only UI in the current directory, for machines
where the webview is unavailable or when you would rather stay in the shell.
It runs real `$SHELL` PTYs in tabs and renders their ANSI output in place:
`F1` help, `F2` new tab, `F3` close tab, `F4`/`F5` switch tabs, `F6`/`F7`
scroll (or `Shift+PgUp`/`Shift+PgDn`), `F10` quit. Every other key, including
`Ctrl+C`, arrows and `Alt` chords, goes straight to the active shell.

The TUI is **experimental**: unlike the GUI it has no splits, agent
worktrees, settings, workspace persistence or inline images, and its shells
end when the TUI exits. `--tui` needs an interactive terminal; release builds
on Windows hide the console, so run it from a terminal that allocates one.

---

## Installation

hiveField ships prebuilt binaries for **Linux**, **macOS**, and **Windows**
(every release is built by CI and tested on all three OSes).

### Linux

```sh
curl -fsSL https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.sh | sh
```

Installs `hivefield` to `~/.local/bin` (or `$HF_INSTALL_DIR`) and registers a
`.desktop` menu entry, icon included, so it shows up in your application
launcher. `.deb`, `.rpm`, and AppImage packages are also attached to each
[release](https://github.com/TiWo2012/HiveField/releases).

### macOS

The same installer detects Intel (`x86_64`) and Apple Silicon (`aarch64`)
automatically:

```sh
curl -fsSL https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.sh | sh
```

Prefer a GUI app? Download the `.dmg` or `.app` zip from the
[releases page](https://github.com/TiWo2012/HiveField/releases). macOS binaries
are currently unsigned and not notarized — right-click → **Open** on first
launch.

### Windows

```powershell
irm https://raw.githubusercontent.com/TiWo2012/HiveField/master/install.ps1 | iex
```

Installs `hivefield.exe` to `%LOCALAPPDATA%\hivefield\bin` and adds it to your
user PATH. An **NSIS** (`.exe`) or **MSI** installer is also available from the
[releases page](https://github.com/TiWo2012/HiveField/releases); Windows
binaries are unsigned, so SmartScreen may ask for **More info → Run anyway**.

See [docs/INSTALL.md](docs/INSTALL.md) for installer variables, launcher
integration, update behavior, and checksum verification.

### Try it without touching your own projects

Every installer also seeds a throwaway demo project and a **hiveField Demo**
launcher (Linux application menu, macOS Launchpad, Windows Start Menu). Opening
it runs `hivefield --demo`: a few sample panes open in a disposable directory,
with a compatibility report for your machine (shell, PTY, UTF-8, inline
images, WebView, git). It is safe to edit or delete — the next demo launch
recreates it. Set `HF_NO_DEMO=1` to skip it, or run `hivefield --demo`
yourself at any time.

---

## Updating

On startup hiveField checks GitHub for a newer release and, when one exists,
shows a prominent prompt with the changelog and a **Download & install**
button. Open **Settings → Updates** to see your current version and the latest
release at any time, then **Check for updates** and **Download & install**.
The **Update source** dropdown selects **Stable (master)** or **Dev (dev
branch)**: dev builds are prereleases published from the dev branch, while
stable only sees master releases. Restart hiveField to run the new version.
You can also re-run the install one-liner for your platform; it installs to
the same location the in-app updater uses.

Every release publishes a `checksums.txt`, and both the updater and the
installers refuse to install an asset whose SHA-256 entry is missing or does
not match. Details in [docs/INSTALL.md](docs/INSTALL.md).

---

## How it works

The frontend is TypeScript: dockview manages tabs and split panes, and xterm.js
renders one terminal per backend session. The Rust backend (`src-tauri/src/`)
owns PTY lifecycles, multi-window management, per-directory workspace
persistence, throwaway git worktrees, settings, notifications, font discovery,
and diagnostics. They communicate over Tauri IPC commands and events
(`pty_spawn`, `pty_write`, `pty_resize`, `pty_kill`, `pty_ack`,
`pty://output`, `pty://exit`, and more).

The full command/event reference is in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

---

## Features

A quick tour; see the **[full feature reference](docs/FEATURES.md)** for
details, settings, and keybindings.

- **Sessions & agents** — real PTY sessions running your `$SHELL`, plus
  one-click launch of built-in agents: opencode, pi, Codex, GitHub Copilot,
  Claude Code, Gemini CLI, Aider, Cursor, Amp, Qwen Code, Goose, Crush, Cody,
  OpenHands, an Editor mode (`$EDITOR`), and a todotxt mode. Define custom
  agents with any command line, or use raw shell sessions with no auto-run.
- **Agent awareness** — each session's output is classified as starting,
  working, waiting for input, idle, or exited. The sidebar shows a pulsing ✋
  when an agent has settled on a prompt, background tabs get a `?` indicator,
  and `GET /v1/agents` exposes the same state to scripts. A waiting agent can
  fire a desktop/ntfy notification so parallel work is not left blocked.
- **Agent profiles & app profiles** — override an agent's command, extra
  arguments, worktree policy, or startup prompt per agent (Settings →
  Profiles), and save the whole setup as a named application profile
  ("review", "docs", "prototype") you can apply in one click.
- **Task dispatch from todo.txt** — the todo.txt panel can send each open task
  to its own independent agent session (with its own worktree), track which
  agent owns which task, and expose the same dispatch over the HTTP API.
- **Isolated worktrees** — each agent session gets its own throwaway git
  worktree, so parallel agents never share a checkout. Raw terms and the
  Editor agent run in the launch directory; closing a tab force-deletes the
  worktree.
- **Docker & SSH environments** — route sessions through **Settings →
  Environments**: every Docker session gets its own ephemeral container with
  the worktree mounted at `/workspace`, root inside, optional privileged /
  host-network access and X11 forwarding; SSH profiles run sessions on a
  remote host (with optional `ssh -X`). Assign environments per agent so each
  worker gets its own machine-like sandbox.
- **Tabs & splits** — dockview-powered pane layout. Drag tabs to split or
  regroup, vim-style `Ctrl+H/J/K/L` focus movement, `Ctrl+F` fullscreen,
  `Ctrl+Shift+M` pane maximize, `Ctrl+Shift+L` balance panes, tab activity
  indicators, and renameable tabs.
  `Ctrl+Shift+Z` reopens the last closed session in a fresh worktree.
- **Ten workspaces** (`Ctrl+1`…`Ctrl+9`, `Ctrl+0`) — independent layouts per
  launch directory, with background sessions that keep running and a splash
  screen listing recent projects.
- **Persistent sessions** — opt into tmux-backed sessions that survive closing
  the window or a crash, and re-attach on the next launch (Settings →
  Sessions). Sessions that outlive their saved layout can be recovered from
  the palette.
- **Broadcast input** (`Ctrl+Shift+B`) — mirror keystrokes and paste into every
  visible pane; background workspaces are excluded.
- **Special-keys bar** (`Ctrl+Shift+K`) — clickable Esc/Tab/Ctrl/arrow/Home/End
  keys above the status bar for keyboards that lack them.
- **Search, copy & paste** — scrollback search (`Ctrl+Shift+F`) with
  case-sensitivity, whole-word and regular-expression toggles
  (`Alt+C` / `Alt+W` / `Alt+R`), copy
  (`Ctrl+Shift+C`) that falls through to `SIGINT` when nothing is selected,
  bracketed paste, copy-on-select, middle-click paste, and Ctrl+click
  hyperlinks.
- **Notifications** — desktop notifications and ntfy push when a background
  agent finishes, plus a synthesized terminal bell with optional desktop
  alerts.
- **Appearance** — 19 themes (Catppuccin, Nord, Dracula, Monokai, One Dark,
  Gruvbox, Solarized, GitHub, Tokyo Night, Rosé Pine, Kanagawa, Everforest,
  Abyss, and a WCAG-readable High Contrast dark/light pair), background
  opacity, font controls, ligatures, cursor blink, and full Unicode support.
  Accessibility options include reduce motion, always-show focus indicators,
  and reduce transparency. Terminals also support the **kitty graphics
  protocol**, so inline images from `icat`, `chafa` and similar tools render
  in place.
- **Comforts** — prompt snippets, file/folder drag & drop with shell quoting,
  a fuzzy command palette, a keyboard-navigable context menu, completely
  rebindable shortcuts, and `hivefield --doctor` diagnostics.
- **Multiple windows** — every window is independent, scoped to its own launch
  directory, with its own tabs, sessions, and saved layout.
- **Agent control API + web console** — a loopback-only HTTP API on
  `127.0.0.1` lets AI coding agents create/split/close panes, type into
  sessions, read terminal output, switch workspaces, toggle broadcast, change
  settings, and run git/file operations. The same server hosts a built-in
  **browser console** (`http://127.0.0.1:4777/`, or **File → Web Dashboard**)
  with one live view of every pane, terminal transcript, workspace, commit and
  file — shared state with the desktop windows, no extra install. Bearer-token
  protected; see [docs/API.md](docs/API.md) and the `hivefield-control`
  [agent skill](.opencode/skills/hivefield-control/SKILL.md).
- **Plug-ins** — drop a folder with a `plugin.json` manifest and an ES-module
  entry point into the app's `plugins/` directory to add command-palette
  actions and react to session/workspace/settings events. Reload from the
  palette; see [docs/PLUGINS.md](docs/PLUGINS.md) and the
  [`hello` example](examples/plugins/hello).

---

## Requirements

- **Rust** (stable) with Tauri v2 system dependencies
  ([see Tauri docs](https://v2.tauri.app/start/prerequisites/))
- **Bun** — package manager, bundler, and test runner
- **Linux**: `build-essential`, `pkg-config`, `libwebkit2gtk-4.1-dev`,
  `libxdo-dev`, `libssl-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`
- **macOS**: Xcode Command Line Tools
- **Windows**: Microsoft Visual Studio C++ Build Tools, WebView2

---

## Development

```sh
bun install                  # frontend dependencies
bun run setup                # one-time: install the Git hooks
(cd src-tauri && cargo build) # Rust backend
bun run tauri dev            # dev mode (builds once, no hot reload)
bun run dev                  # same, without going through `tauri`
```

Run `bun run build`, `bunx tsc --noEmit`, `bun test`, `bun run check`, and
the `cargo test` / `cargo fmt --check` / `cargo clippy` suite in `src-tauri/`
before committing.

See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) for the full setup, check list,
and local release builds. Releases are cut by CI — see
[docs/RELEASING.md](docs/RELEASING.md).

---

## Documentation

| Document | Contents |
| --- | --- |
| [docs/FEATURES.md](docs/FEATURES.md) | Full feature reference, keybind table, configuration, diagnostics, logs |
| [docs/INSTALL.md](docs/INSTALL.md) | Per-platform install, updating, launcher entries, checksums |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Frontend/backend layout, Rust modules, IPC command & event reference |
| [docs/API.md](docs/API.md) | Local HTTP control API for AI agents and scripts |
| [docs/PLUGINS.md](docs/PLUGINS.md) | Plug-in manifests, runtime API, events, and security model |
| [docs/TRANSPARENCY.md](docs/TRANSPARENCY.md) | Transparency wiring and per-platform status |
| [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) | Requirements, dev setup, checks, release builds, contributing |
| [docs/RELEASING.md](docs/RELEASING.md) | Version model, tags, changelog generation |
| [AGENTS.md](AGENTS.md) | Agent workflow conventions used in this repo |
| [CHANGELOG.md](CHANGELOG.md) | Release history |

---

## Contributing

1. Create a feature branch from `dev`
2. Make your changes, commit early and often
3. Run `bun run setup` once to install the pre-commit hook
4. Run the checks above before opening a PR
5. Open a pull request against `dev`

See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) and [AGENTS.md](AGENTS.md) for
details.

---

## License

[GPL-2.0](LICENSE) — GNU General Public License, version 2.
