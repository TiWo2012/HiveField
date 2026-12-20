# Feature Reference

> **Note:** this reference describes the former Tauri/xterm.js frontend, which
> was replaced by the native Vulkan app. See [NATIVE_VULKAN.md](NATIVE_VULKAN.md)
> for the current feature matrix; the behaviours below were the parity target.

Detailed guide to everything hiveField Terminal can do. For install and
updating instructions see [INSTALL.md](INSTALL.md), for the code layout and
IPC commands see [ARCHITECTURE.md](ARCHITECTURE.md), and for building from
source see [DEVELOPMENT.md](DEVELOPMENT.md).

- [Sessions & Agents](#sessions--agents)
- [Execution Environments](#execution-environments)
- [Inline Images](#inline-images)
- [Tabs, Splits & Navigation](#tabs-splits--navigation)
- [Command Blocks](#command-blocks)
- [Workspaces & Persistence](#workspaces--persistence)
- [Sidebar & Session Info](#sidebar--session-info)
- [Multiple Windows](#multiple-windows)
- [Search, Copy & Paste](#search-copy--paste)
- [Notifications & Terminal Bell](#notifications--terminal-bell)
- [Appearance & Themes](#appearance--themes)
- [Prompt Snippets](#prompt-snippets)
- [Drag & Drop](#drag--drop)
- [Keybindings](#keybindings)
- [Keybind reference](#keybind-reference)
- [Configuration](#configuration)
- [Diagnostics](#diagnostics)
- [Logs](#logs)

---

## Sessions & Agents

- **Real PTY sessions** — your default `$SHELL` runs in a PTY, one per tab/pane
- **Coding-agent launcher** — drag an agent from the sidebar into the terminal
  area to open it as a split; `Ctrl+Shift+T` opens a new tab with the default
  agent
- **Built-in agents** — opencode, pi, Codex, GitHub Copilot, Claude Code,
  Gemini CLI, Aider, Cursor, Amp, Qwen Code, Goose, Crush, Cody, OpenHands,
  an Editor mode that runs `$EDITOR`, and a todotxt mode for task management
- **Raw shell sessions** — plain terminal with no agent auto-run, always available
- **Broadcast input** (`Ctrl+Shift+B`) — mirror every keystroke and paste from
  the active pane into every other visible pane in the workspace. Background
  workspaces are never included. A status bar below the terminal area shows
  the toggle and the active session while it is on
- **Custom agents** — define your own in **Settings → Agents** with a name and
  full command line (e.g. `opencode --model gpt-5`); they appear in the
  sidebar, palette, and context menu just like built-ins
- **Agent awareness** — output is classified as starting, working, waiting for
  input, idle, or exited. A waiting agent shows a pulsing ✋ in the sidebar and
  a `?` on its background tab, and can fire a desktop/ntfy notification. The
  same state is exposed by `GET /v1/agents`
- **Profiles** — **Settings → Profiles** overrides an individual agent's
  command, extra arguments, worktree policy, and startup prompt, and saves
  whole-application settings bundles (theme, agents, keybinds, …) that apply
  in one click
- **Isolated worktrees** — every agent session gets its own throwaway git
  worktree under the **Worktree base dir** setting (default `/tmp`), so
  parallel agents never share a checkout. Raw terms and the Editor agent run
  in the launch directory instead. Closing a tab force-deletes the worktree
- **Editor agent** — `$EDITOR` resolved at spawn (honors `.bashrc`/`.zshrc`
  profiles, falls back to `vi`/`notepad`), and runs in the launch directory
  so edited files are never swallowed by a throwaway worktree
- **todotxt panel** — a custom renderer for `todo.txt` with checkbox toggles,
  tag highlighting, external-edit polling, and a **Dispatch open tasks…**
  action that sends each task to its own independent agent session. Badges
  show which agent owns a task and whether it is working, waiting, or idle

## Execution Environments

By default a session runs your local `$SHELL` in the session's worktree. The
**Environments** tab in Settings (and the *Default environment* selector) can
instead route sessions through saved **Docker** or **SSH** profiles.

- **Docker (one container per session)** — each session runs
  `docker run --rm -it --init`, gets its own hostname and container name, and
  bind-mounts the session's worktree at `/workspace`. Closing the pane
  force-removes the container, so parallel agent workers never share a
  filesystem or processes.
  - **Run as root** passes `--user 0:0` (on by default), giving the agent root
    inside its own disposable container. Files it creates in the mounted
    worktree are owned by root on the host, so turn this off for agents that
    should edit your checkout as your user.
  - **Privileged (machine-like)** passes `--privileged`; **Host network**
    passes `--network host`. Together these approximate a throwaway machine
    (load modules, mount filesystems, run nested Docker). They weaken the
    isolation boundary — use them only for containers you would trust with
    the host.
  - **X11 forwarding** mounts `/tmp/.X11-unix` plus `DISPLAY`/`XAUTHORITY`
    (when present) so GUI tools work inside the container. You may need
    `xhost +local:docker` on the host.
  - **Extra docker run args** are inserted before the image; quotes are
    honored (e.g. `--cap-add=SYS_ADMIN -e FOO=bar`).
- **SSH (remote host)** — runs `ssh -tt` to the configured host, with optional
  user, port, identity file, extra options, and a remote directory to `cd`
  into. **X11 forwarding** adds `ssh -X`. SSH sessions skip the local
  throwaway worktree (its path does not exist remotely) and use the remote
  directory instead.
- **Per-agent routing** — assign a profile to individual agents (or leave
  *Use default*), so e.g. opencode runs in a root container while another
  agent runs locally. The default environment applies to everything else.

Environment values (image, host, extra args) are user-owned settings; the
backend passes them as separate process arguments, never through a local
shell. The remote `cd` path is shell-quoted for the remote login shell.

## Inline Images

- **Kitty graphics protocol** — terminals understand kitty's APC image
  sequences (`ESC _ G … ESC \`), so tools like `kitty +kitten icat`,
  `chafa --format kitty`, and programs that render plots inline show real
  images instead of escape-sequence garbage
- Direct transmission of RGB, RGBA and PNG data, including chunked transfers;
  placement options (`a=p`) for positioning, scaling (`c`/`r`), offsets,
  z-order and `C=1` (don't move the cursor) are honored
- Images are anchored to their buffer line, so they scroll with the
  scrollback, and are re-laid out on resize/font changes
- File and shared-memory transmission are rejected (`ENOTSUP`) on purpose:
  a terminal escape sequence must not be able to read arbitrary local files
- Sixel and iTerm2 inline-image protocols are not implemented (kitty only)

## Tabs, Splits & Navigation

- **Tabbed & split-pane interface** via [dockview](https://dockview.dev)
- `Ctrl+Shift+T` — new tab with the default agent (a plain shell when no
  default agent is configured)
- **Drag a tab** out of the tab bar to split it into its own pane group
- **Drag tabs between groups**, drag splitter handles to resize
- `Ctrl+H` / `Ctrl+J` / `Ctrl+K` / `Ctrl+L` — move focus left/down/up/right
  (vim-style); if no pane exists in that direction the key passes through to
  the shell (so `Ctrl+L` still clears the screen)
- `Ctrl+Tab` / `Ctrl+Shift+Tab` — cycle to the next/previous tab (panel) in
  the workspace, wrapping around; panels cycle in layout order (group by
  group, then left to right within a group)
- `Ctrl+F` — **fullscreen** the active split or tab: its group fills the whole
  terminal area (other splits/tabs hide); press again to restore the layout
- `Ctrl+Shift+M` — **maximize** the active pane (tmux `Ctrl-b z` / iTerm
  Zoom); press again to restore the layout. Also available from the pane and
  tab context menus and the command palette
- `Ctrl+Shift+A` — **balance panes**: every split is rescaled so panes get
  equal widths and heights (sibling subtrees share space according to how many
  panes they span). Splitting, closing, or merging panes rebalances
  automatically (disable with **Settings → General → Auto-balance panes** or
  `auto_balance_panes: false` in `native-settings.json`), and the pane topology
  (which pane sits beside/below which) is preserved. Also in the command
  palette and pane/tab context menus
- Every pane auto-resizes its PTY (`cols`/`rows` stay in sync)
- `Ctrl+Shift+W` (or the tab ✕) closes the active panel and kills its shell
- `Ctrl+Shift+Z` (or palette → **Reopen last closed session**) reopens the
  most recently closed session — a fresh PTY with the same agent, directory,
  and title. A throwaway worktree was deleted on close, so the reopened agent
  gets a fresh checkout under the same name. The last ten closed sessions are
  remembered per window
- **Double-click a tab** (or `Ctrl+Shift+R`) to rename it; a custom name is
  never overwritten by program/OSC titles. Clearing the name reverts to
  automatic titles
- **Tab activity indicators** — a background tab whose session prints output
  gets a `●` prefix, flipping to `✓` once output goes quiet. Switching to the
  tab clears the indicator

## Command Blocks

Every command in a pane's scrollback becomes a navigable block with its
output, exit status (when the shell reports it), and duration.

- `Ctrl+Shift+K` — open the floating **Command blocks** panel for the active
  pane. Newest first; click a block to jump to it, or use its buttons to
  **rerun** the command or **copy only its output**
- `Ctrl+Shift+Up` / `Ctrl+Shift+Down` — jump to the previous/next command
  block relative to the viewport, so you can walk the scrollback without
  scrolling by hand
- `Ctrl+Shift+J` — jump to the most recent **failed** command (also the
  panel's **⚠ Jump to failure** button)
- **Prompt-boundary detection** — shells that emit OSC 133 shell-integration
  markers get exact prompt/command/output boundaries and exit codes. Plain
  shells fall back to submitted input lines, which still gives navigable
  command/output ranges and a conservative error-signature heuristic for
  failures
- Blocks are anchored with xterm buffer markers, so jumping/copying keeps
  working after resizes, reflow, and scrollback trimming
- The panel follows the active pane; each terminal remembers its last 500
  commands

## Workspaces & Persistence

- **Per-directory workspace restore** — the tab/split layout is saved per
  launch directory and restored the next time you start hiveField from that
  directory. A wiped layout falls back to a fresh session
- **Ten workspace slots** (`Ctrl+1`…`Ctrl+9`, `Ctrl+0`) — keep up to ten
  independent layouts per launch directory. Switching slots saves the current
  layout and restores the target slot's layout
- **Background sessions** — sessions in hidden slots keep running; their agents
  continue working and terminals retain scrollback. Switching back re-attaches
  them exactly as you left them. A finished background agent fires the usual
  completion notification
- **Persistent sessions (tmux)** — opt in under Settings → Sessions and every
  session runs as a tmux client named `hivefield-<key>`. Closing the window or
  crashing only detaches the client; the shell and agent keep running, and the
  next launch re-attaches to the same session through the key saved in the
  panel layout. Use **Reattach background session…** in the palette to recover
  sessions that outlived their saved layout, or **Kill detached background
  sessions** to clean up. Requires tmux; without it sessions fall back to
  normal PTYs. Closing a pane (`Ctrl+Shift+W`) still kills its tmux session
- **Splash screen** — every launch shows a welcome screen with:
  - **Continue latest** — resumes the saved layout for this directory
  - Quick-start session buttons for the current directory
  - **Recent projects** — every directory with a saved workspace, sorted by
    most recently opened
  - Click a project to open the default agent there; ✕ forgets a project
  - Drop a folder anywhere to dismiss the splash and continue
- **Default agent** (Settings → Agents) — the session that auto-opens on a
  fresh start (splash Skip / Continue with no saved layout), for the **New
  agent tab** shortcut (`Ctrl+Shift+T`), and when opening a recent project.
  Pick any built-in or custom agent, the raw shell, or **Nothing** to start
  with an empty workspace and choose a session yourself
- **Workspaces sidebar** — shows every non-empty workspace slot (active
  highlighted, green dot for saved layouts); click to switch, double-click to
  rename. A workspace that is completely empty — no open panels and no
  user-assigned name — goes away: it vanishes from the sidebar and command
  palette, its saved layout is dropped from disk, and pressing its digit
  again starts a fresh workspace there. Naming a workspace keeps it around
  even when all its panels are closed

## Sidebar & Session Info

- **Agent palette** — drag an agent or raw term into the terminal area to spawn
  it as a split (drop near an edge for split direction, middle for right-split)
- **Running sessions** — every open session listed with mode icon, tab title,
  working directory, and status glyph (active / `●` producing output / `✓`
  finished). Click to focus, hover to close
- **Workspace info** — shows the launch directory, git branch, number of repo
  worktrees, and open session count
- **Change summary toast** — when launched inside a git repository, hiveField
  periodically compares the working tree with the commit it started from and
  shows a dismissible toast with the files changed and added/deleted line counts
  for each new change set
- **Keyboard shortcut reminders** at the bottom of the sidebar
- **Right sidebar** (`Ctrl+Shift+E` toggles it) — a **Git** tab with the current
  branch/upstream and ahead/behind counts, fetch/pull/push, a commit box,
  per-file stage/unstage/discard controls, local/remote branch switching,
  branch creation/deletion, and a visual commit graph. Select any commit in
  the graph to reset the branch to it (soft/mixed/hard rollback) or check it
  out in detached HEAD. A **Files** tab shows a lazy-loading tree of the launch
  directory (hidden files toggle); clicking a file inserts its shell-quoted
  path into the active terminal. The sidebar collapses to a thin strip with
  the » button
- **Right-click context menu** — right-click a terminal pane for a styled,
  keyboard-navigable menu: New session (every agent + raw term), New split
  (all four directions relative to the clicked pane), Copy/Paste, Find,
  Rename tab, and Close panel. Right-click a tab for split/rename/close.
  `↑`/`↓` navigate, `→`/`Enter` open, `←`/`Esc` go back
- **Command palette** (`Ctrl+Shift+P`) — fuzzy-find over every open pane and
  common actions (new agent/raw tab or split, find, focus panes, rename,
  close, send SIGINT to all panes, close all panes, settings). Live match
  highlighting, `↑`/`↓` or `Ctrl+P`/`Ctrl+N` to move, `Enter` to run, `Esc`
  to close

## Multiple Windows

- `Ctrl+Shift+O` (also **File → Open Directory…** and the command palette)
  opens a native folder picker and makes the chosen folder this window's
  project, exactly like launching hiveField from a terminal there: its saved
  workspace is restored (or the default agent starts there), later panes spawn
  in it, and agent sessions get worktrees in that repository. Picking a recent
  project on the welcome screen does the same
- `Ctrl+Shift+N` (also **File → New Window** and the command palette) opens a
  new app window
- Every window is fully independent: its own tabs/splits, sessions, workspace
  slots, and saved layout
- A new window opens in the same launch directory as the one that created it
- Each window's workspace is keyed by its own directory — run several projects
  side by side
- Closing a window ends the sessions it spawned

## Search, Copy & Paste

- **Terminal search** (`Ctrl+Shift+F`) — searches the current pane's
  scrollback. Matches highlight live as you type; `Enter`/`Shift+Enter` jump
  next/previous match, `Alt+C` toggles case sensitivity, `Esc` closes.
  Match counter shows `current/total` and turns red on no matches
- **Copy** (`Ctrl+Shift+C`) — copies the active terminal's selection to the
  system clipboard. Falls through when nothing is selected, so it never
  clobbers `Ctrl+C`'s SIGINT
- **Paste** (`Ctrl+Shift+V`) — pastes the clipboard into the active terminal
  (bracketed-paste aware)
- **Copy on select** and **middle-click paste** — both enabled by default and
  toggleable in **Settings → General → Mouse**
- `Ctrl+V`/`Ctrl+C` keep their native webview behavior
- **Hyperlinks** — URLs in output are underlined; `Ctrl+click` (Cmd+click on
  macOS) opens them in your system browser. Hover shows a hint tooltip

## Notifications & Terminal Bell

- **Agent-done notifications** — when a background agent finishes (or the
  window is unfocused), hiveField fires a desktop notification and/or an ntfy
  push notification (configurable in Settings)
- **ntfy push** — supports a custom server (default `https://ntfy.sh`), topic,
  and optional access-token auth. A "Test" button in Settings verifies each
  channel
- **Terminal bell** — when a session prints the BEL character, hiveField plays
  a synthesized bell tone (Web Audio, no audio files) and optionally raises a
  desktop notification naming the ringing tab. Both halves are togglable in
  **Settings → Terminal bell**. Notification bursts (e.g. `echo -e '\a\a\a'`)
  are throttled to one per few seconds

## Appearance & Themes

- **Color themes** — Catppuccin Mocha/Latte, Nord, Dracula, Monokai, One Dark,
  Gruvbox, Solarized Light/Dark, GitHub Dark/Light, Tokyo Night, Rosé Pine
  (dark and Dawn), Kanagawa Wave, Everforest Dark, Abyss, and High Contrast
  Dark/Light. Drives both the terminal palette and window chrome (sidebar,
  tabs, modals, search bar)
- **Accessibility** — a high contrast dark/light theme pair with WCAG
  AAA-readable text, plus reduce motion, always-show focus indicators, and
  reduce transparency toggles in **Settings → Accessibility** (the OS
  reduced-motion preference is always honored)
- **Special-keys bar** — a compact row above the status bar with Esc, Tab,
  Shift+Tab, Ctrl+C/D/Z/L, arrows, Home/End, PgUp/PgDn and `|` `-` `/`
  buttons. Clicking writes the key to the active session; the buttons never
  steal terminal focus. Toggle with `Ctrl+Shift+K`, the palette, or
  Settings → Rendering
- **Background opacity** — below 1 makes the terminal translucent with a
  backdrop blur (requires a compositor with transparent window support; see
  [TRANSPARENCY.md](TRANSPARENCY.md) for the per-platform status)
- **Font** — configurable family, size, weight, line height, letter spacing
- **Font ligatures** — DOM renderer merges cells into spans with the `calt`
  OpenType feature enabled, so programming fonts (Fira Code, Maple Mono,
  JetBrains Mono, etc.) render `->`, `=>`, `!=` as joined glyphs. Toggle in
  Settings
- **Font-size zoom** — `Ctrl+=`/`Ctrl+-` adjust live (persisted); `Ctrl+0`
  resets to the configured default
- **Cursor blink** (on by default, toggle in Settings)
- Full **Unicode / UTF-8** support — incremental UTF-8 decoding on the Rust
  side, xterm.js Unicode 11 on the UI

## Prompt Snippets

- `Ctrl+Shift+P` → **Insert prompt…** opens a picker of named prompt snippets
- Picking one pastes its text into the active terminal (bracketed-paste aware)
- Ships with defaults (explain code, review changes, write/fix tests, debug,
  summarize changes) — all editable in **Settings → Snippets**
- Add, edit, and remove your own snippets; persisted in `settings.json`

## Drag & Drop

- **File/folder drop** — drop from your file manager onto a terminal pane. The
  pane lights up with a *release to insert path* hint, and paths are
  shell-quoted (single quotes with `'\''` escaping) at the cursor. Drops that
  miss every pane go to the active session
- **Splash screen drop** — dropping a folder anywhere dismisses the splash and
  continues (the folder lands in the resumed shell, or becomes the session
  directory when nothing is saved here)

## Keybindings

- Every keyboard shortcut is rebindable in **Settings → Keybinds** — click a
  binding and press the new keys, `Backspace` unbinds, `Esc` cancels
- **Search keybindings** — the Keybinds tab has a live filter: type any part of
  an action name, group, or key combo (`ctrl t` finds `Ctrl+Shift+T`).
  **Command palette → Keybindings…** jumps straight there with the search field
  focused
- Changes apply instantly and persist
- Sidebar shortcuts, palette details, and context-menu hints follow the
  configured bindings

## Keybind reference

Default bindings, as shipped (all rebindable):

| Action | Default |
| --- | --- |
| New agent tab | `Ctrl+Shift+T` |
| Open directory… | `Ctrl+Shift+O` |
| New window | `Ctrl+Shift+N` |
| Close active panel | `Ctrl+Shift+W` |
| Reopen last closed session | `Ctrl+Shift+Z` |
| Rename active tab | `Ctrl+Shift+R` |
| Paste clipboard | `Ctrl+Shift+V` |
| Copy selection | `Ctrl+Shift+C` |
| Find in terminal | `Ctrl+Shift+F` |
| Command palette | `Ctrl+Shift+P` |
| Toggle command blocks | `Ctrl+Shift+K` |
| Previous / next command block | `Ctrl+Shift+ArrowUp` / `Ctrl+Shift+ArrowDown` |
| Jump to last failed command | `Ctrl+Shift+J` |
| Toggle right sidebar | `Ctrl+Shift+E` |
| Open settings | `Ctrl+,` |
| Focus pane left / down / up / right | `Ctrl+H` / `Ctrl+J` / `Ctrl+K` / `Ctrl+L` |
| Next / previous tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Maximize active pane | `Ctrl+Shift+M` |
| Balance panes | `Ctrl+Shift+A` |
| Fullscreen active pane | `Ctrl+F` |
| Increase / decrease font size | `Ctrl+=` / `Ctrl+-` |
| Switch workspace 1–10 | `Ctrl+1` … `Ctrl+9`, `Ctrl+0` |
| Toggle broadcast input | `Ctrl+Shift+B` |
| Toggle special keys bar | `Ctrl+Shift+K` |

## Configuration

All settings are persisted in the app's config directory (`settings.json`)
with a `localStorage` fallback:

| Category | Options |
|----------|---------|
| **Font** | Family, size (6–48), weights, line height, letter spacing, ligatures |
| **Unicode** | Unicode 11 (full) or Unicode 6 (compat) width tables |
| **Theme** | 19 built-in themes (incl. high contrast), background opacity |
| **Rendering** | Cursor blink, minimum contrast ratio, special-keys bar |
| **Accessibility** | Reduce motion, always-show focus indicators, reduce transparency |
| **Sessions** | tmux-backed persistent sessions (survive window close / crash) |
| **Agents** | Show/hide built-in agents, define custom agents (name + command line), choose a default agent — or none, to open with an empty workspace |
| **Worktrees** | Base directory for auto-created worktrees (default `/tmp`) |
| **Environments** | Docker/SSH profiles, default environment, per-agent routing, root/privileged/host-network, X11 forwarding |
| **Mouse** | Copy on select, middle-click paste |
| **Notifications** | Desktop notifications on/off, ntfy server/topic/token |
| **Terminal Bell** | Sound on/off, notification on/off |
| **Keybinds** | Remap any shortcut |
| **Snippets** | Prompt snippet library |

## Diagnostics

- **Copy diagnostics** (command palette) — copies a flat environment context
  blob to the clipboard for pasting into bug reports: app version, OS/arch,
  install dir, launch dir, git repo/commit (when inside one), settings schema
  version, worktree base dir, and the log file path
- `hivefield --doctor` prints the same blob as pretty JSON to stdout and
  exits without opening the app (on Windows release builds the console is
  hidden, so use the palette action there)

## Experimental TUI

`hivefield --tui` runs a terminal-only alternative to the GUI in the current
directory. It spawns the same real `$SHELL` PTYs, one per tab, and emulates
the ANSI output (colours, cursor movement, scroll regions, alternate screen,
window titles, 5,000 lines of scrollback) in the terminal you launched it
from.

| Key | Action |
|-----|--------|
| `F1` | show/hide help |
| `F2` | new shell tab in the launch directory |
| `F3` | close the active tab (closing the last tab quits) |
| `F4` / `F5` | next / previous tab |
| `F6` / `F7` (`Shift+PgUp`/`Shift+PgDn`) | scroll up / down |
| `F10` | quit and terminate every shell |

Everything else — including `Ctrl+C`, arrows and `Alt` chords — is forwarded
to the active shell, so agents run exactly as they do in the GUI. The TUI is
experimental and intentionally minimal: no splits, agent worktrees, settings,
workspace persistence, mouse reporting or inline images. `--tui` requires an
interactive stdout; Windows release builds hide the console, so launch it from
a terminal that allocates one.

## Compatibility demo

- **hiveField Demo** launcher (Linux application menu, macOS Launchpad,
  Windows Start Menu) or `hivefield --demo` — opens a throwaway sample project
  in the app data directory with two shells and the Todo.txt pane, plus a
  compatibility report for the host: shell, PTY device, UTF-8 locale, inline
  image support, WebView version, and git availability. Safe to edit or
  delete; the next launch recreates missing files.
- `hivefield --demo-prepare` creates the sample files and prints the project
  path without opening the app (useful for provisioning scripts); the full
  project is also created by the first `--demo` launch.
- Installers honor `HF_DEMO_DIR` (project location) and `HF_NO_DEMO=1` (skip
  the project and launcher).

## Logs

Backend logs go to `<app log dir>/hivefield.log` (the exact path is in the
diagnostics blob):

- Linux: `~/.local/share/dev.hivefield.terminal/logs/hivefield.log`
- macOS: `~/Library/Logs/dev.hivefield.terminal/hivefield.log`
- Windows: `%LOCALAPPDATA%\dev.hivefield.terminal\logs\hivefield.log`

The file rotates at 2 MB, keeping up to 3 timestamped archives. Debug builds
also mirror log output to stderr. Set `HF_LOG` (or `RUST_LOG`) to control the
level, e.g. `HF_LOG=debug`, `HF_LOG=hivefield_lib=debug` or
`HF_LOG=info,hivefield_lib::pty=trace`.

Panics are captured by a hook that appends the thread name, location, panic
payload and a backtrace to the same log before the unchanged default hook
prints to stderr.
