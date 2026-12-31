# Feature Reference

This is the feature guide for the native hiveField Terminal application
(`crates/hivefield-app`). It describes what the current build does, not the
removed Tauri/xterm.js app. Architecture and testing live in
[NATIVE_VULKAN.md](NATIVE_VULKAN.md), installation in
[INSTALL.md](INSTALL.md), the control API in [API.md](API.md), plugins in
[NATIVE_PLUGINS.md](NATIVE_PLUGINS.md), and updating in
[NATIVE_UPDATER.md](NATIVE_UPDATER.md).

## Sessions & Agents

- **Real PTY sessions** — every pane runs a real shell (`$SHELL`, `/bin/sh`
  on Unix, or the `--shell <PROGRAM>` override) in a PTY. The `PATH` of the
  user's login+interactive shell is resolved once at startup and put ahead of
  the inherited PATH so GUI launches find tools installed in shell profiles.
- **Raw shell sessions** — plain shell panes with no agent program; also the
  fallback when the configured default agent is `Shell`.
- **Coding-agent launcher** — built-in agents (ids): `opencode`, `pi`
  (label "pi agent"), `codex` ("Codex"), `copilot` ("Copilot"), `claude`
  ("Claude Code"), `gemini` ("Gemini CLI"), `aider`, `cursor` ("Cursor
  Agent"), `amp`, `qwen` ("Qwen Code"), `goose`, `crush`, `cody`,
  `openhands`, and `editor` ("Editor", runs `$EDITOR` at spawn with `vi` /
  `notepad` fallback).
- **Custom agents** — `native-agents.json` holds
  `[{ "id", "label"?, "command", "args"?, "worktree"? }]`. A custom entry
  whose id matches a built-in replaces it; new ids are appended. A custom
  agent without `worktree` defaults to `true`.
- **Default agent** — Settings → General or Settings → Agents cycles the
  session launched for new tabs, fresh workspaces, `Skip` on the splash screen
  and Open Directory fallback, persisted as `default_agent` (`null` means
  Shell). The Agents page also toggles which agents are shown in the sidebar
  and splash quick-start list; the default agent always stays visible.
- **Launchers** — the palette lists `agent <name>` as **New tab: `<label>`**
  and **Split right: `<label>`**; the left sidebar lists draggable agent
  sources (default first, then visible agents, then Shell) and clicking a
  source opens it as a new tab.
- **Isolated worktrees** — any agent whose `worktree` is true launched inside
  a git repository starts in a throwaway detached worktree under the
  **Worktree base dir** setting (default `/tmp`), named
  `<repo>-<HHMM>-<DD>-<adjective>-<animal>` directly in that directory
  (`~` expands). Existing paths are never reused: the adjective/animal pair is
  re-rolled until the path is free. Raw shells and Editor skip worktree
  creation. Outside git (or if `git worktree add` fails) the agent starts in
  the current directory and a toast explains why.
- **Worktree review & land flow** — sessions in a worktree show a badge in the
  sidebar with live diff stats (`⎇ +12 -3 · 2 files`, plus `clean`, `stale` or
  `kept`). Clicking the badge (or the pane context menu's **Review worktree
  changes…**) opens the worktree review panel listing every changed file with
  its `A`/`M`/`?`/`U`/`R` status and `+`/`-` line counts, with actions:
  **Commit…** (stage all and commit in the worktree), **Keep** (leave the
  worktree on disk when the pane closes), **Land main** (commit dirty work if
  needed, cherry-pick all worktree commits into the main checkout, then remove
  the clean worktree; conflicts abort the cherry-pick and leave main
  untouched), and **Remove**. Closing a pane with a dirty or stale worktree
  opens a cleanup prompt (Keep & close, Land & close, Discard & close, Cancel;
  stale worktrees offer Remove stale & close / Keep & close). Clean worktrees
  are removed silently. The same status and actions are exposed by the control
  API (`/api/panes`, `/api/worktrees`, `/api/worktrees/*`).
- **Agent awareness** — output is classified heuristically as `starting`,
  `working`, `waiting`, `idle` or `exited`. The state is shown in the sessions
  sidebar; background panes transitioning `working→waiting`, `working→exited`
  or `waiting→exited` fire configured desktop/ntfy notifications. Output merely
  settling to idle does not notify.
- **Editor agent** — `$EDITOR` is resolved at spawn; a value like `code --wait`
  keeps its arguments, followed by any agent `args`; runs in the pane's
  current directory (no throwaway worktree).
- **Exit banner** — when a pane's process exits, the active tab shows
  `(exited)` and the pane shows `Process exited with code N — press Enter to
  restart`; Enter respawns a shell in the pane's directory.

## Execution Environments

`native-environments.json` defines `{ "profiles": [...] }` with Docker or SSH
profiles. The palette offers `Add Docker environment…`, `Add SSH environment…`
and `remove env <name>`; the full profiles (including X11, root, privileged,
host networking, mount-cwd, identity file, port and extra args) can also be
added, edited and deleted in **Settings → Envs**. Profiles appear as
**Env: `<name>` (new tab)** and **Env: `<name>` (split right)** in the
palette.

- **Docker** (`kind: "docker"`) — each pane runs
  `docker run --rm -it --init --name hivefield-<pane>-<slug> --hostname
  hivefield-<pane>` with the session's directory bind-mounted at the same path
  and set as `-w` (`mountCwd` defaults true). Options: `image` (default
  `ubuntu:24.04`), `dockerArgs` (array or quoted string inserted before the
  image), `root` (`--user 0:0`), `privileged` (`--privileged`),
  `hostNetwork` (`--network host`), `x11` (forwards `DISPLAY`, mounts
  `/tmp/.X11-unix` and `XAUTHORITY` when present). Closing the pane runs
  `docker rm -f` on the container. Inside the container it runs
  `/bin/sh -lc 'exec "${SHELL:-sh}" -l'`.
- **SSH** (`kind: "ssh"`) — runs `ssh -tt` with optional `user`, `port`,
  `identityFile` (`-i`), `sshArgs`, `x11` (`-X`), and `remoteDir` (the remote
  command `cd -- '<quoted dir>' && exec "${SHELL:-sh}" -l`). `host` is
  required. SSH skips local worktree creation.
- Values are passed as separate process arguments; extra args are split with
  single/double quotes and backslash escapes, never through a local shell.

## Inline Images (Kitty graphics)

The terminal core parses kitty APC graphics (`ESC _ G … ESC \`): direct
base64 data (`t=d`), transmit (`a=t`), transmit-and-display (`a=T`), put
(`a=p`), query (`a=q`), and chunked transfers (`m=1`/`m=0`). Data formats are
raw RGB/RGBA (with `s`/`v` dimensions) and PNG (`f=100`). New placements anchor
at the cursor cell and can size themselves in cells with `c`/`r`.

Not implemented: file or shared-memory transmission, placement offsets,
z-order composition, source crop, image deletion (`a=d`), Sixel and iTerm2
image protocols. Unsupported actions return an error response; malformed data
returns `EBADIMAGE` / `ENOIMAGE`.

## Tabs, Splits & Navigation

- **Tabs and split panes** — each tab owns a split tree; `Ctrl+Shift+D` splits
  the active pane right and `Ctrl+Shift+E` splits it down. By default splits
  auto-balance so panes share widths/heights equally and splits/closes/merges
  rebalance automatically; disable **Auto-balance panes** in Settings →
  General (or `auto_balance_panes: false` in `native-settings.json`, default
  `true`) to keep manual ratios. `Ctrl+Shift+A` always balances on demand.
- **Pane maximize** — `Ctrl+Shift+M` (palette **Toggle pane maximize** or
  the pane context menu's **Maximize pane** / **Restore pane size**) zooms the
  active pane to fill the whole terminal area; press again to restore the split
  layout. The split tree and hidden panes keep running; maximizing is transient
  and clears on workspace/project switches and structural changes (split,
  balance, dropping a tab/agent).
- **Draggable dividers** — drag split borders to resize (disabled while a pane
  is maximized).
- **Drag a tab onto the terminal area** — while dragging a tab, a half-pane
  preview highlights; releasing merges that tab's layout into the target tab as
  a horizontal or vertical split (rebalancing when auto-balance is on). Dropping
  outside/on itself cancels.
- **Tabs** — `Ctrl+Shift+T` new tab (default agent or shell), `+` button,
  `Ctrl+Tab` next, `Ctrl+Shift+Tab` previous (also `Ctrl+Shift+PageDown` /
  `Ctrl+Shift+PageUp`), middle-click or `×` closes a tab, `Ctrl+Shift+W` closes
  the active pane (closing the last pane closes its tab and opens a fresh one).
- **Rename** — `Ctrl+Shift+R` or double-click a tab opens the rename prompt;
  Enter commits, Esc cancels, an empty name restores automatic titles. Custom
  names override shell/OSC titles and persist in the workspace.
- **Activity dot** — a background tab whose pane prints output shows `●` next
  to its close button until the tab is selected.
- **Window title** follows the active pane's OSC/shell title (`title —
  hiveField`).
- **Focus** — click a pane to focus it; there are no keyboard focus-move
  shortcuts or group-fullscreen actions in the native app (pane maximize is
  `Ctrl+Shift+M`).

## Command Blocks & OSC 133

- The terminal core records OSC 133 prompt marks (`A` prompt start, `B`
  prompt end, `C` command start, `D` command end with optional `exit=N`) with
  absolute line/column and exit code. Non-OSC shells produce no blocks.
- `Ctrl+Shift+Up` / `Ctrl+Shift+Down` (palette **Previous prompt** / **Next
  prompt**) jump the active pane's viewport between prompt lines.
- Hovering a line inside an OSC 133 block highlights the whole block; a thin
  accent separator is drawn under each visible command-end mark.
- Palette actions: **Copy last command output**, **Copy last command**,
  **Rerun last command** (writes the command plus `\r` to the active pane
  only, even while broadcast is on). The pane context menu offers **Copy last
  command output** and **Rerun last command** when a completed block exists.
- There is no command-block popup/overlay, jump-to-failed-command shortcut,
  or plain-shell heuristic failure detection.

## Workspaces, Persistence & Splash

- **Ten workspace slots** (`Ctrl+1`…`Ctrl+9`, `Ctrl+0`, palette **Workspace
  N**). Switching stashes the current slot's tabs in memory and restores the
  target slot's tabs; shells in hidden slots keep running and printing, and
  their panes are not resized/drawn until shown. Slots are saved per launch
  directory.
- **Per-directory restore** — the layout (tabs, split tree, ratios, pane
  working directories, custom tab names, active tab/slot) is saved to
  `native-workspace-<hash>.json` on layout changes and exit, and restored on
  the next launch from that directory. Restored panes spawn fresh sessions in
  their saved directories (agents are restored as plain shells; tmux sessions
  may reattach when one is still alive).
- **Splash screen** — shown on every launch unless `--no-restore`:
  - **Continue latest session** (or **Start a session here** with no saved
    layout) — restores the directory's saved workspace, or starts the default
    session.
  - **Current directory card** with up to four quick-start buttons (visible
    agents plus Shell).
  - **Recent projects** — every other directory with a saved workspace, newest
    first, showing a relative/absolute last-opened time; missing directories
    are dimmed and cannot be opened; `✕` deletes that saved workspace.
  - **Skip** starts a fresh session with the default agent/shell.
  - Enter/Space continues, Esc skips, the wheel scrolls long lists; dropping a
    folder/file dismisses the splash and continues (a folder with no saved
    layout becomes the window's project directory; with a saved layout the path
    is inserted into the shell).
- **Working directory changes** — `Ctrl+Shift+O` / palette **Open directory…**
  opens a modal folder browser with an editable path field (`~`, `~/…` and
  relative paths accepted, `Ctrl+U` clears), Up/Down/PageUp/PageDown
  selection, Enter opens the highlighted folder or typed path, click support.
  Choosing a folder as the project saves and closes the current workspace and
  restores/starts that directory's workspace; choosing the already-open
  directory simply opens a new tab.

## Sessions Sidebar & Panels

- **Left sessions sidebar** — hidden by default; moving the pointer into the
  left 10% edge reveals it, `Ctrl+Shift+L` pins it. It contains:
  - **New session** agent drag sources (default marked ★, then visible
    agents, then Shell). Click a source to launch it as a new tab, or drag it
    over a pane to preview and create a split on that pane's edge.
  - **Sessions** — every pane in the current workspace with active marker,
    title, tab number, activity dot, and awareness state word (`starting`,
    `working`, `waiting`, `idle`, `exited`). Click a row to focus that
    pane/tab.
  - `WS n/10` indicator and shortcut reminders; wheel scrolls both lists.
- **File explorer** (`Ctrl+Shift+X` or palette **File explorer**) — panel on
  the left showing the active pane's directory (falling back to the launch
  directory), directories first then files alphabetically including hidden
  entries. Up/Down/Left/Right move, Enter opens a directory or inserts a
  file's shell-quoted path into the active pane and closes the panel, and
  Backspace goes to the parent; clicking works too. Esc closes.
- **Todo.txt panel** (`Ctrl+Shift+U` or palette **Todo.txt**) — overlay on
  the right showing `todo.txt` from the active pane's directory (or launch
  dir). Missing files show a message; there is no external file watcher, use
  the palette's **Reload configuration files** or reopen the panel to refresh.
  Space/Enter or clicking a row toggles completion, writing `x <today>` or
  restoring the creation date. Up/Down select, PageUp/PageDown scroll, Home/End
  jump, the wheel scrolls, and the scrollbar can be dragged. Esc closes.
  Right-clicking a task (or `D` for the selected task, `A` for all open tasks)
  opens an agent chooser that dispatches each task to its own independent agent
  tab (normal worktree rules apply), types the task once the agent boots, and
  shows a live `→ <agent> <activity glyph>` badge on the row. Dispatching does
  not tick the task off; already-assigned tasks are skipped when dispatching
  all, and the same dispatch is available from `GET /api/tasks` and
  `POST /api/tasks/dispatch`.
- **Git panel** (`Ctrl+Shift+G` or palette **Git changes**) — right-hand
  overlay with the current branch, ahead/behind, change count and a status line
  reporting each operation (errors and conflicts included); the status bar
  also shows the compact branch summary. A toolbar runs **Fetch**, **Pull**
  (fast-forward only), **Push** (publishes the current branch to `origin -u`
  when no upstream is set), **Stage all** and **Commit…** (message form with
  an optional *Stage all changes* toggle). Branches/status refresh in the
  background and network operations run off the UI thread.
  - **Changes** tab groups conflicts, staged, unstaged and untracked files.
    Every file row has a per-file stage/unstage (`+`/`−`) and discard (`↺`)
    button; discarding a tracked file restores it from `HEAD` and discarding
    an untracked file removes it, both behind a typed-`yes` confirmation.
  - **Branches** tab lists local and remote branches; click a local branch to
    switch, click a remote branch to check out a local tracking branch, or use
    **＋ New branch…** to create and check out a new branch.
  - **History** tab lists recent commits with a simple coloured lane graph,
    refs, author and relative time. Selecting a commit exposes **Soft**,
    **Mixed**, **Hard** rollback (`git reset --soft/--mixed/--hard <hash>`) and
    detached **Checkout**, each guarded by a typed-`yes` confirmation.
  - Rows scroll by wheel, PageUp/PageDown/Home/End or dragging the scrollbar.
  Palette actions **Git: stage all changes**, **Git: commit…** (defaults to
  staging all) and **Git: discard tracked changes…** (typed `yes`, leaves
  untracked files alone) remain available.
- **Settings overlay** (`Ctrl+Shift+,`, `Cmd+,` on macOS, or palette **Settings**) — tabs:
  - **General**: all 10 themes by name; font size ±; font family cycle (System
    monospace + detected monospace families); line height ±; bold weight
    cycle 600/700/800; Copy on select; Cursor blink; background opacity ±
    (0.4–1.0); Ligatures; Desktop notifications; Auto-balance panes; Default
    agent cycle; Worktree base dir (opens an edit form). Changes apply live and
    persist.
  - **Agents**: default-agent stepper and a two-column checklist controlling
    which agents appear in the sidebar/splash (default agent always shown).
    Click a name to edit that agent (built-ins become a same-id custom
    override), **Add agent…** creates a custom agent, and custom overrides can
    be removed from the edit form; edits save `native-agents.json`.
  - **Snippets**: list, add, edit (multi-line text) and delete snippets in
    `snippets.json`.
  - **Envs**: list, add Docker/SSH, edit all fields and remove execution
    environments in `native-environments.json`.
  - **Plugins**: list every plugin directory (including disabled/broken
    manifests with their errors), add/edit `plugin.json` in a multi-line JSON
    editor and delete plugin folders. Saved changes are validated and applied
    immediately.
  - **Keys**: scrollable list of every command with its current binding; click
    a row and press a chord to rebind it, Backspace/Delete to unbind, or
    **Reset all** to return to defaults. Bindings persist in
    `native-keybindings.json` (custom bindings take precedence over defaults
    when chords conflict); the palette, help overlay, menus and global key
    handling use the active bindings.
  - **Updates**: shows the current version and the latest stable GitHub
    release with release notes, **Check for updates**, and **Download &
    install** (downloads, verifies SHA-256, stages and applies to the running
    executable; restart to use it). Errors keep a verified staged binary so
    **Install update** can retry.
- **Context menu** — right-click a pane for Copy, Paste, Select all, Copy
  transcript, Save transcript…, Clear scrollback, Copy last command output,
  Rerun last command, Split right, Split down, Maximize pane / Restore pane
  size, Balance panes, Review worktree changes… (when the pane owns one) and
  Close pane. `↑`/`↓` move, Enter activates; disabled entries are skipped.
- **Command palette** (`Ctrl+Shift+P`) — multi-term case-insensitive filter
  over built-in commands (with shortcuts shown), then matching snippets
  (`snippet <name>`), agent launchers (`agent <id|label>`), environment
  profiles (`env <name|kind>`), `remove env <name>`, and plugin commands
  (`plugin <plugin|name|title>`). `↑`/`↓` navigate with scrolling, Enter runs,
  Esc closes. There is no live-match highlighting in the palette.
- **Form / prompt overlays** — git commit/discard, Docker/SSH/snippet/agent/
  plugin editors, worktree base dir, save transcript path, and ntfy
  topic/server prompts. Fields support a movable cursor, Shift-selection,
  Ctrl+Left/Right word movement, Home/End, Ctrl+Backspace/Delete word
  deletion, Ctrl+A select-all, Ctrl+U/K line kill, Ctrl+V paste, IME commits,
  toggle fields and multi-line text areas (Enter inserts a newline, Ctrl+Enter
  saves). Tab/Shift+Tab and Up/Down move between fields, Enter advances/
  submits single-line forms and Esc cancels; validation errors keep the form
  open.
- **Keyboard shortcuts overlay** (`F1` or palette **Keyboard shortcuts**) —
  lists every built-in command and its default shortcut.
- **Diagnostics** — palette **Copy diagnostics** copies sorted `key: value`
  lines with Vulkan backend diagnostics plus app version, renderer, launch
  directory, shell, theme, zoom, font, tab/pane counts, broadcast and `TERM`.
  It does not include the log file path.
- **Reload configuration files** — re-reads snippets, agents, environments,
  notifications, plugins, the tmux persistent flag and the persisted default
  agent / visible agents / worktree base dir from disk, and refreshes open
  file/todo panels.
- **Toggle persistent tmux sessions** — flips `native-sessions.json`
  `persistent` for newly spawned panes.
- **Set ntfy topic… / Set ntfy server…** — edit and save the ntfy config; an
  empty topic disables ntfy.
- **Check for updates** — runs a background GitHub release check and toasts
  the result (stable releases only); the same state is shown with download and
  install controls in **Settings → Updates** (see
  [NATIVE_UPDATER.md](NATIVE_UPDATER.md)).

## Multiple Windows

`Ctrl+Shift+N` (or palette **New window**) spawns another `hivefield` process
with `--cwd` set to the active pane's directory (and `--software-vulkan` when
the current process uses it). Windows are independent processes with their own
tabs, sessions, workspaces, settings updates and control-API port/token; the
shared `native-api.json` discovery file is overwritten by each new window, so
`--api-info` reports the most recently started one.

## Search, Selection, Copy & Paste

- **Terminal search** (`Ctrl+Shift+F`) — regex or literal substring search over
  the active pane's scrollback and visible grid, with live highlights and a
  `current/total` counter. `Enter`/`Shift+Enter` jump to the next/previous
  match, `Alt+R` toggles regex, `Alt+C` toggles case sensitivity, `Alt+W`
  toggles whole-word matching (composes with regex and case), Esc closes.
  Invalid regex shows an error message and red border.
- **Selection** — left drag selects; double-click selects a word, triple-click
  selects a line; dragging above/below the pane auto-scrolls and extends the
  selection; the pane scrollbar (right edge) can be dragged or clicked. When a
  program has mouse reporting enabled, hold **Shift** while dragging/clicking to
  bypass reporting and use local selection (and local middle/right click,
  wheel and scrollbar handling) so text stays selectable/copyable in
  full-screen TUIs.
- **Copy** (`Ctrl+Shift+C` or context menu) copies the active selection to the
  system clipboard; **Paste** (`Ctrl+Shift+V` or `Ctrl+V`, context menu) writes
  into the input target(s) with bracketed paste wrapped when the pane enabled
  bracketed-paste mode. **Copy on select** is enabled by default and toggled in
  Settings; it copies dragged and double/triple-click selections, while a plain
  single click does not copy on release. Middle-click on a pane not in
  mouse-reporting mode (or with Shift held) pastes.
- **Transcript export** — palette **Copy transcript** / **Save transcript…**
  and the pane context menu export the active pane's plain-text scrollback plus
  visible grid, with styling/OSC/CSI sequences already stripped and trailing
  blanks removed. Copy puts the text on the clipboard; Save opens a path form
  prefilled with a unique `~/hivefield-<title>-<UTC timestamp>.txt` (`~` and
  relative paths resolve from the pane directory) and creates the file without
  overwriting an existing one. Export is limited to the retained 10,000-line
  scrollback (or the visible alternate screen when a full-screen TUI is active).
- **Hyperlinks** — OSC 8 links and bare URLs are detected; holding Ctrl shows
  a pointer cursor and status-bar `Ctrl+click to open <url>` hint, and
  Ctrl+click opens the URL in the system browser.
- **Broadcast input** (`Ctrl+Shift+B`) — while on, keyboard input, IME commits,
  pastes, snippet insertions and special-key clicks go to every live pane in
  the current workspace (not hidden workspace slots). A `BROADCAST` indicator
  appears in the status bar. Mouse wheel reporting and rerun-last-command
  target only the pane under/active.

## Notifications & Terminal Bell

- **Desktop / ntfy notifications** for background agent awareness transitions
  (`working→waiting`, `working→exited`, `waiting→exited`) when the pane is not
  the active focused pane. Desktop notifications use `notify-send` (Linux),
  `osascript` (macOS) or PowerShell toasts (Windows); ntfy posts to the
  configured server/topic. There is no access-token field, test button, or
  notification settings page in this build — desktop is toggled in Settings
  and ntfy topic/server via palette prompts.
- **Terminal bell** (`BEL`) — when the window is unfocused, a bell requests
  user attention from the windowing system. There is no synthesized bell
  sound or bell-specific notification.

## Appearance, Fonts & Accessibility

- **Themes** — 10 built-in: Hive Dark, Hive Light, Nord, Gruvbox Dark, Dracula,
  Monokai, One Dark, Tokyo Night, High Contrast Dark, High Contrast Light.
  `Ctrl+Shift+K` cycles to the next theme; the settings overlay picks any.
- **Fonts** — configurable size, family (`System monospace` or a detected
  monospace family), line height, bold weight, and optional programming-font
  ligatures (shaped/cached by cosmic-text + swash).
- **Zoom** — `Ctrl+Shift+=` / `Ctrl+Shift+-` adjust 50%–300%, `Ctrl+Shift+0`
  resets to 100%.
- **Opacity** — terminal background alpha between 0.4 and 1.0 (default 1.0).
  Revealing the desktop requires `--transparent` and a compositor; see
  [TRANSPARENCY.md](TRANSPARENCY.md). There is no blur.
- **Cursor blink** — on by default, toggle in Settings.
- **Special-keys bar** (`Ctrl+Shift+S`) — a strip above the status bar with
  clickable Esc, Tab, Ctrl+C/D/L/Z, arrows, Home, End, PgUp, PgDn, and `| ~ / -`
  buttons. Clicking writes the key sequence to the input target(s) and respects
  application-cursor and Kitty keyboard modes.
- **High contrast** — High Contrast Dark/Light themes plus a high-contrast
  dark/light palette are available; there are no reduce-motion, focus-indicator
  or reduce-transparency toggles.

## Prompt Snippets

`snippets.json` in the config directory holds `[{ "name", "text" }]`. Entries
are offered in the palette as **Snippet: `<name>`** (filter `snippet <name>`)
and inserting one writes its text into the active pane (or all input targets
while broadcasting). There are no built-in snippets; add/edit/delete them in
**Settings → Snippets** (or edit the file and run **Reload configuration
files**).

## Drag & Drop

- **Dropping a file/folder on a terminal pane** (when not on the splash screen)
  writes its shell-quoted path into the active pane's PTY at the cursor.
- **Dropping onto the splash screen** dismisses it and continues as described
  in Workspaces (`splash_drop`).
- Dragging an agent source from the sidebar onto a pane splits it there;
  dragging a tab onto the terminal area merges it as a split.

## Keybindings

Defaults are listed below; **Settings → Keys** edits them and saves overrides
to `native-keybindings.json` (`{ "bindings": { "<command id>": "Ctrl+Alt+T" } }`,
with `null`/empty to unbind). Custom chords must include Ctrl/Alt/Super or be a
function key; conflicts let the custom binding win. Global shortcuts are
handled before terminal input; unmatched keys go to the active pane (or all
live panes during broadcast). `Ctrl+C` without Shift is not a shortcut and
reaches the shell.

| Action | Default |
|---|---|
| New tab (default agent/shell) | `Ctrl+Shift+T` |
| New window | `Ctrl+Shift+N` |
| Open directory picker | `Ctrl+Shift+O` |
| Split right / split down | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| Toggle pane maximize | `Ctrl+Shift+M` |
| Balance panes | `Ctrl+Shift+A` |
| Close pane | `Ctrl+Shift+W` |
| Rename tab | `Ctrl+Shift+R` |
| Next / previous tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` (also `Ctrl+Shift+PageDown` / `Ctrl+Shift+PageUp`) |
| Copy selection / paste | `Ctrl+Shift+C` / `Ctrl+Shift+V` (also `Ctrl+V`) |
| Find in terminal | `Ctrl+Shift+F` (`Alt+R` regex, `Alt+C` case, `Alt+W` whole word) |
| File explorer | `Ctrl+Shift+X` |
| Todo.txt panel | `Ctrl+Shift+U` |
| Git changes | `Ctrl+Shift+G` |
| Toggle broadcast input | `Ctrl+Shift+B` |
| Command palette | `Ctrl+Shift+P` |
| Settings | `Ctrl+Shift+,` (also `Cmd+,` on macOS) |
| Next theme | `Ctrl+Shift+K` |
| Zoom in / out / reset | `Ctrl+Shift+=` (or `+`) / `-` / `0` |
| Scroll to top / bottom | `Ctrl+Shift+Home` / `Ctrl+Shift+End` |
| Previous / next prompt | `Ctrl+Shift+Up` / `Ctrl+Shift+Down` |
| Toggle sidebar | `Ctrl+Shift+L` |
| Toggle special-keys bar | `Ctrl+Shift+S` |
| Switch workspace 1–10 | `Ctrl+1` … `Ctrl+9`, `Ctrl+0` |
| Keyboard shortcuts overlay | `F1` |
| Quit | `Ctrl+Shift+Q` |

## Configuration Reference

All files live in `<config>/dev.hivefield.terminal/` (see
[NATIVE_VULKAN.md](NATIVE_VULKAN.md#configuration-and-state-files) for exact
fields):

- `native-settings.json` — theme, zoom, font family/size, line height, bold
  weight, copy-on-select, cursor blink, opacity, ligatures, default agent,
  visible agents, worktree base dir, auto-balance panes.
- `native-workspace-<hash>.json` — ten saved workspace slots per directory.
- `native-agents.json`, `snippets.json`, `native-environments.json`,
  `native-keybindings.json`, `native-notifications.json`,
  `native-sessions.json`, `plugins/` — loaded at startup and on **Reload
  configuration files** (the settings editors save and apply changes
  immediately).
- `native-api.json` — control API discovery for the running window.
- `logs/hivefield.log` — append-only info-level log.

## CLI, Diagnostics, Demo & Logs

- `hivefield --doctor` prints Vulkan backend/device diagnostics and exits.
- `hivefield --api-info` prints the running window's control API
  `{url, token, pid}` JSON (or writes the note/`{}` when not running).
- `hivefield --check-updates` / `--download-update` / `--apply-update` — see
  [NATIVE_UPDATER.md](NATIVE_UPDATER.md); the palette's **Check for updates**
  and **Settings → Updates** run the same check in a worker thread and the
  settings page can install the verified update.
- `hivefield --demo` creates/reuses a sample project with `README.md` and
  `todo.txt` under `<config>/dev.hivefield.terminal/demo` and launches there
  (the normal splash screen appears). There is no compatibility report and no
  `--demo-prepare` flag.
- Logs append to `<config>/dev.hivefield.terminal/logs/hivefield.log`;
  debug builds and `HIVEFIELD_LOG=1` also write to stderr. The logger is fixed
  at Info level and does not rotate files. There is no panic hook.
