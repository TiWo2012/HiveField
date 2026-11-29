/**
 * Right sidebar: git operations + visual commit graph + a workspace file
 * explorer.
 *
 * Git work is intentionally shelling out through the `git_*` IPC commands
 * (see src-tauri/src/git.rs); this module only owns presentation and the
 * action flow. The commit graph layout lives in git-graph.ts (pure and
 * unit-tested), while every mutation (stage, commit, rollback, checkout,
 * branch switch, fetch/pull/push) re-reads the status/history from the
 * repository so the sidebar always reflects real git state.
 *
 * The file explorer is scoped to the window's launch directory by the backend
 * `file_list` command; clicking a file types its shell-quoted path into the
 * active terminal, matching the OS file-drop behavior.
 *
 * The implementation lives in `./right-sidebar/*`; this module is the public
 * surface.
 */

export {
  hideRightSidebar,
  initRightSidebar,
  isRightSidebarVisible,
  refreshRightSidebar,
  showRightSidebar,
  toggleRightSidebar,
} from "./right-sidebar/shell";
