import { invoke } from "@tauri-apps/api/core";
import type { AddPanelPositionOptions, GroupNavigationDirection, IDockviewPanel } from "dockview";

import { clearAwareness } from "../agent-awareness";
import { isAgentModeAll } from "../agents";
import { blocksFor } from "../blocks";
import { agentUsesWorktree, customs, type Mode } from "../modes";
import {
  discardSession,
  getApi,
  nextPanelId,
  panelStatus,
  panelToSession,
  parkedKeyFor,
  parkedSessions,
  popClosedSession,
  recordClosedSession,
  refreshSidebarRunning,
  type SessionEntry,
  scheduleWorkspaceRefresh,
  sessions,
} from "../state";
import { clearIdle, clearNotify } from "../titles";

import { balanceSerializedLayout } from "./balance";
import { generateSessionName } from "./worktree";

/** Short tab-title label for a directory: last path segment. */
export function shortLabel(cwd: string): string {
  const last = cwd.split(/[\\/]/).filter(Boolean).pop();
  return last || cwd;
}

export function addPanelWithMode(
  mode: Mode,
  position?: AddPanelPositionOptions,
  cwd?: string,
  titleOverride?: string,
  /** Extra serialized params (e.g. the persistent-session key to re-attach). */
  options?: { sessionKey?: string },
): IDockviewPanel {
  // A fresh agent session without a pinned cwd gets a codename (the tab
  // title and the auto-created worktree's branch are both derived from it).
  // Agents that opt out of worktrees (the Editor) keep the plain mode title.
  const worktree = agentUsesWorktree(mode);
  const name =
    isAgentModeAll(mode, customs()) && !cwd && worktree
      ? (titleOverride ?? generateSessionName())
      : undefined;
  // A recorded title (e.g. a re-attached background session) wins over the
  // derived mode/codename label.
  const base = titleOverride ?? (isAgentModeAll(mode, customs()) ? (name ?? mode) : "shell");
  const title = cwd ? `${base}@${shortLabel(cwd)}` : base;
  const panel = getApi().addPanel({
    id: nextPanelId(),
    component: "terminal",
    title,
    params: {
      mode,
      cwd,
      ...(name ? { name } : {}),
      ...(options?.sessionKey ? { sessionKey: options.sessionKey } : {}),
    },
    ...(position ? { position } : {}),
  });
  panel.api.setActive();
  return panel;
}

/**
 * Reopen the most recently closed session (Ctrl+Shift+Z). Returns false when
 * the history is empty. The old PTY is gone, so this starts a fresh session
 * with the same mode and directory (and, for an auto-created worktree, a
 * fresh checkout under the same name).
 */
export function reopenLastClosedSession(): boolean {
  const closed = popClosedSession();
  if (!closed) return false;
  // A throwaway worktree is force-deleted when its session closes, so never
  // hand its stale path to the new session: resolveWorktree then mints a
  // fresh checkout, and the saved title doubles as its codename. Sessions
  // with a persistent cwd (raw shells, Editor, restored worktrees) reopen
  // right there.
  const cwd = closed.worktreeWasAuto ? undefined : closed.cwd;
  addPanelWithMode(closed.mode, undefined, cwd, closed.worktreeWasAuto ? closed.title : undefined);
  return true;
}

/** The terminal entry backing the currently focused panel, if any. */
export function activeSessionEntry(): SessionEntry | undefined {
  const panel = getApi().activePanel;
  if (!panel) return undefined;
  const sessionId = panelToSession.get(panel.id);
  if (sessionId === undefined) return undefined;
  return sessions.get(sessionId);
}

/**
 * Move focus to the pane adjacent in `direction` (vim-style), if one exists.
 * Returns true when the focus moved; false lets the caller pass the key
 * through to the shell (so Ctrl+L still clears the screen when there is no
 * pane to the right).
 */
export function movePaneFocus(direction: GroupNavigationDirection): boolean {
  const group = getApi().activePanel?.group;
  if (!group) return false;
  const adjacent = getApi().adjacentGroupInDirection(group, direction);
  if (!adjacent) return false;
  // Activate the group via its active panel; our component's
  // onDidActiveChange handler then focuses the terminal there.
  adjacent.activePanel?.api.setActive();
  return true;
}

/**
 * Cycle focus to the next/previous tab (panel) in the workspace, wrapping
 * around at both ends (Ctrl+Tab / Ctrl+Shift+Tab). Panels cycle in dockview's
 * layout order — group by group, then left to right within a group — the same
 * order the command palette lists them in. Returns true when a panel was
 * active (so the caller always consumes the key); false when the layout has
 * no active panel at all.
 */
export function cycleTab(direction: 1 | -1): boolean {
  const api = getApi();
  const active = api.activePanel;
  if (!active) return false;
  const panels = api.panels;
  if (panels.length > 1) {
    const index = panels.indexOf(active);
    const next = panels[(index + direction + panels.length) % panels.length];
    next.api.setActive();
  }
  return true;
}

/**
 * True when `panel` (default: the active panel) is maximized. This is
 * dockview's per-panel maximize, which fills the terminal area with the
 * panel's group — the same visual as fullscreen, but tracked on the panel so
 * the action follows the pane being acted on. Context menus pass the
 * right-clicked panel explicitly: a right-click does not activate its group,
 * so the active panel can be a different pane.
 */
export function isPaneMaximized(panel?: IDockviewPanel): boolean {
  return (panel ?? getApi().activePanel)?.api.isMaximized() ?? false;
}

/**
 * Toggle maximize on `panel` (default: the active pane, for Ctrl+Shift+M):
 * the pane's group fills the whole terminal area; pressing again restores the
 * layout. Returns true when a panel was available.
 */
export function togglePaneMaximize(panel?: IDockviewPanel): boolean {
  const target = panel ?? getApi().activePanel;
  if (!target) return false;
  if (target.api.isMaximized()) {
    target.api.exitMaximized();
  } else {
    target.api.maximize();
  }
  return true;
}

/**
 * True when a panel is currently fullscreened (dockview has a maximized
 * group). With a single panel the workspace is trivially fullscreen, but the
 * flag stays false so a Ctrl+F toggle does nothing there.
 */
export function isFullscreen(): boolean {
  return getApi().hasMaximizedGroup();
}

/**
 * Toggle fullscreen on the active panel (Ctrl+F): maximize its group so the
 * active split/tab fills the whole terminal area, hiding every other group;
 * pressing again restores the layout. Returns true when a panel was active.
 */
export function toggleFullscreen(): boolean {
  const api = getApi();
  const panel = api.activePanel;
  if (!panel) return false;
  if (api.hasMaximizedGroup()) {
    api.exitMaximizedGroup();
  } else {
    api.maximizeGroup(panel);
  }
  return true;
}

/**
 * Balance every split in the current workspace (Ctrl+Shift+L): keep the pane
 * topology but divide each split evenly, so all panes stay visible and get the
 * largest equal share of the available space. Returns true when there were
 * panes to balance.
 *
 * The layout is applied through dockview's `fromJSON` with
 * `reuseExistingPanels`, which rewrites the grid without recreating panels —
 * terminals and their PTYs keep running. Any maximize/fullscreen state is
 * cleared first, otherwise the balanced panes would stay hidden. The active
 * pane is re-activated afterwards so keyboard focus does not jump.
 */
export function balanceWorkspace(): boolean {
  const api = getApi();
  if (api.panels.length === 0) return false;

  // All panes must be visible for the result to be useful: leave pane zoom
  // and group fullscreen before re-laying the grid.
  if (api.hasMaximizedGroup()) api.exitMaximizedGroup();
  const active = api.activePanel;
  if (active?.api.isMaximized()) active.api.exitMaximized();

  if (api.panels.length > 1) {
    const balanced = balanceSerializedLayout(api.toJSON());
    api.fromJSON(balanced, { reuseExistingPanels: true });
  }

  // Restoring the grid rebuilt groups around the reused panels; put focus
  // back on the pane the user was looking at.
  active?.api.setActive();
  return true;
}

/**
 * Open a session at the given client coordinates, mirroring dockview's own
 * drop-target zones: split the hovered group by edge quadrant, dock to the
 * outer layout edge, or (fallback) split the active panel to the right.
 * Returns true when a session was opened.
 */
export function openSessionAtPoint(
  clientX: number,
  clientY: number,
  drag: { mode: Mode; cwd?: string },
): boolean {
  const terminalEl = document.getElementById("terminal")!;
  const rect = terminalEl.getBoundingClientRect();
  const x = clientX - rect.left;
  const y = clientY - rect.top;
  if (x < 0 || y < 0 || x > rect.width || y > rect.height) return false;

  // Same edge-zone ratio as the dropOverlayModel above (30%).
  const EDGE = 0.3;
  // dockview's outer-layout edge overlay activates within this many px.
  const OUTER_EDGE_PX = 10;

  const el = document.elementFromPoint(clientX, clientY);
  const groupEl = el?.closest(".dv-groupview");
  const group = groupEl ? getApi().groups.find((g) => g.element === groupEl) : undefined;

  let position: AddPanelPositionOptions | undefined;
  if (group && groupEl) {
    const contentEl = groupEl.querySelector<HTMLElement>(":scope > .dv-content-container");
    if (contentEl) {
      const cr = contentEl.getBoundingClientRect();
      const xp = (clientX - cr.left) / cr.width;
      const yp = (clientY - cr.top) / cr.height;
      let direction: "above" | "below" | "left" | "right" | "within";
      if (xp < EDGE) direction = "left";
      else if (xp > 1 - EDGE) direction = "right";
      else if (yp < EDGE) direction = "above";
      else if (yp > 1 - EDGE) direction = "below";
      else direction = "right"; // center -> split right (kitty-style)
      position = { direction, referenceGroup: group };
    }
  } else {
    // Outer layout edge — mirror dockview's root edge drop target.
    let direction: "above" | "below" | "left" | "right" | undefined;
    if (x < OUTER_EDGE_PX) direction = "left";
    else if (x > rect.width - OUTER_EDGE_PX) direction = "right";
    else if (y < OUTER_EDGE_PX) direction = "above";
    else if (y > rect.height - OUTER_EDGE_PX) direction = "below";
    if (direction) position = { direction };
  }

  if (position) {
    addPanelWithMode(drag.mode, position, drag.cwd);
  } else {
    // The pointer is inside the terminal but not over a group or an
    // outer-edge zone (e.g. a gutter between groups). Default to
    // splitting the active panel to the right so a released session
    // never silently disappears.
    const active = getApi().activePanel;
    addPanelWithMode(
      drag.mode,
      active ? { direction: "right", referencePanel: active } : undefined,
      drag.cwd,
    );
  }
  return true;
}

/**
 * Force-delete the throwaway worktree an auto-created agent session owns
 * (no-op for raw shells, the Editor, and sessions restored into an existing
 * checkout). Runs git in the repo the worktree came from, so closing a session
 * still cleans up after the window has switched to another project.
 */
export function removeSessionWorktree(entry: SessionEntry): void {
  if (!entry.worktreePath) return;
  invoke("git_worktree_remove", {
    path: entry.worktreePath,
    force: true,
    ...(entry.repoCwd ? { cwd: entry.repoCwd } : {}),
  }).catch((err) => console.error("failed to remove session worktree", err));
}

/**
 * Kill a session parked in the background (sidebar ✕): the shell dies, the
 * terminal is disposed, and the parked record is dropped. The workspace's
 * saved layout still lists the panel, so restoring it spawns a fresh session.
 */
export function killParkedSession(sessionId: number): void {
  const entry = sessions.get(sessionId);
  if (entry) {
    // Remember it for Ctrl+Shift+Z before tearing it down (the sidebar ✕ is
    // the only way to close a session whose workspace is hidden).
    recordClosedSession({
      mode: entry.mode,
      cwd: entry.cwd,
      title: panelStatus.get(parkedKeyFor(sessionId))?.baseTitle ?? entry.mode,
      worktreeWasAuto: entry.worktreePath !== undefined,
    });
    invoke("pty_kill", { sessionId }).catch(() => {});
    // Auto-created throwaway worktrees are torn down with the session.
    removeSessionWorktree(entry);
    blocksFor(entry.terminal).dispose();
    entry.terminal.dispose();
  }
  const parked = parkedSessions.get(sessionId);
  sessions.delete(sessionId);
  parkedSessions.delete(sessionId);
  discardSession(sessionId);
  if (parked) {
    const parkedKey = parkedKeyFor(sessionId);
    clearIdle(parkedKey);
    clearNotify(parkedKey);
    clearAwareness(parkedKey);
    panelStatus.delete(parkedKey);
  }
  refreshSidebarRunning();
  scheduleWorkspaceRefresh();
}
