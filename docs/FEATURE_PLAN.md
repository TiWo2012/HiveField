# Archived: Feature plan (Tauri-era)

This was a planning document for the removed Tauri v2 + xterm.js/dockview
frontend. It is kept only as a historical record; the file paths, IPC commands
and UI architecture it references no longer exist. The current native app is
described in [FEATURES.md](FEATURES.md) and [NATIVE_VULKAN.md](NATIVE_VULKAN.md).

Status of the five planned ideas in the current native app:

- **Broadcast input** — shipped (`Ctrl+Shift+B`), scoped to all live panes in
  the current workspace, with IME/paste/special-key fan-out and a status-bar
  indicator.
- **Pane maximize** — shipped again in the native app (`Ctrl+Shift+M`,
  context menu, palette); transient zoom over the intact split tree.
- **Reopen last closed session** — not implemented in the native app.
- **Save/copy session transcript** — not implemented in the native app
  (there is no 2 MB transcript export/frontend buffer).
- **Search upgrades** — regex search and case toggle shipped
  (`Ctrl+Shift+F`, `Alt+R`, `Alt+C`); whole-word search is not implemented.

The native command palette, native search bar, agent worktree isolation, tmux
sessions, persistent-session toggle, environments, workspace slots and splash
screen are documented in [FEATURES.md](FEATURES.md).
