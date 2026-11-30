/**
 * Session lifecycle: creating the terminal panel component, spawning/killing
 * PTY sessions (with auto-created throwaway worktrees), opening a session at
 * a drop point, and the helpers the palette/context menus/keyboard use to
 * act on the active session.
 *
 * The implementation lives in `./sessions/*`; this module is the public surface.
 */

export {
  activeSessionEntry,
  addPanelWithMode,
  balanceWorkspace,
  cycleTab,
  isFullscreen,
  isPaneMaximized,
  killParkedSession,
  movePaneFocus,
  openSessionAtPoint,
  removeSessionWorktree,
  reopenLastClosedSession,
  shortLabel,
  toggleFullscreen,
  togglePaneMaximize,
} from "./sessions/actions";
export { createTerminalComponent } from "./sessions/component";
export { generateSessionName } from "./sessions/worktree";
