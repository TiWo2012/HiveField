/**
 * DOM element references shared by the sidebar sections. `buildSidebar`
 * creates the containers once; each section module renders into its own.
 */
export interface SidebarState {
  runningEl: HTMLElement | null;
  workspaceEl: HTMLElement | null;
  workspacesEl: HTMLElement | null;
  sourcesEl: HTMLElement | null;
}

export const sidebarState: SidebarState = {
  runningEl: null,
  workspaceEl: null,
  workspacesEl: null,
  sourcesEl: null,
};
