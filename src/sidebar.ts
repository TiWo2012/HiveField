/**
 * The left sidebar: drag sources (one per visible session mode), the live
 * Running list (mirrors the dockview layout), the workspace-slot strip
 * (Ctrl+1…Ctrl+0) and the Workspace info section (launch dir, git
 * branch/worktrees, session count) — plus the workspace switching machinery
 * that parks/restores sessions across slots.
 *
 * The implementation lives in `./sidebar/*`; this module is the public surface.
 */

export { buildSidebar } from "./sidebar/build";
export { refreshSidebarRunning } from "./sidebar/running";
export { buildSidebarSources, syncSidebarSourcesToSettings } from "./sidebar/sources";
export { refreshWorkspaceInfo, scheduleWorkspaceRefresh } from "./sidebar/workspace-info";
export {
  renameWorkspacePrompt,
  renderWorkspaceStrip,
  switchToWorkspace,
} from "./sidebar/workspaces";
