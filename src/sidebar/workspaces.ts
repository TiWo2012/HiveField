import { openPromptModal } from "../modal";
import { transferAwareness } from "../agent-awareness";
import { addPanelWithMode } from "../sessions";
import { getSettings } from "../settings";
import {
  bumpPanelCounter,
  getApi,
  panelStatus,
  panelToSession,
  parkedKeyFor,
  parkedSessions,
  sessions,
} from "../state";
import { syncTerminalCursorFocus } from "../terminal";
import { clearIdle, clearNotify } from "../titles";
import { getCurrentSlot, getWorkspaceSlots, renameWorkspace, switchWorkspace } from "../workspace";

import { sidebarState } from "./state";

/* ---------------------------------------------------------------------------
 * Workspace switching (Ctrl+1…Ctrl+0) + sidebar slot strip
 * --------------------------------------------------------------------------- */

/**
 * Locate the terminal content element for a panel (it carries data-panel-id).
 */
function findTerminalElement(panelId: string): HTMLElement | null {
  return document.querySelector<HTMLElement>(`.terminal-panel[data-panel-id="${panelId}"]`);
}

/**
 * Park every live session of the current workspace before switching away: the
 * PTYs keep running and the terminal elements (scrollback included) are kept
 * off-screen, so the workspace can be restored intact later. The panel
 * removals that follow (`api.clear`) see the sessions in `parkedSessions` and
 * skip killing them; output keeps streaming into the hidden terminals and the
 * tab indicator / agent-done notifications keep working.
 *
 * Runs via the `beforeClear` hook of `switchWorkspace`, so it only fires when
 * a switch is actually in flight and `slot` is the workspace being left.
 *
 * The panel's title/notification status is re-keyed under `parked:<id>` so it
 * can never collide with a live panel that happens to reuse the same panel id
 * (serialized layouts can carry identical ids across slots/runs).
 */
function parkWorkspaceSessions(slot: number): void {
  for (const panel of getApi().panels) {
    const sessionId = panelToSession.get(panel.id);
    if (sessionId === undefined) continue;
    const entry = sessions.get(sessionId);
    if (!entry) continue;
    const element = findTerminalElement(panel.id);
    if (!element) continue;
    const parkedKey = parkedKeyFor(sessionId);
    const st = panelStatus.get(panel.id);
    if (st) {
      panelStatus.set(parkedKey, st);
      panelStatus.delete(panel.id);
    }
    // Keep the awareness record with the session, not the panel id.
    transferAwareness(panel.id, parkedKey);
    // Pending idle/notify timers were armed under the panel id and would
    // no-op now that the status moved; the next output event re-arms them
    // under the parked key.
    clearIdle(panel.id);
    clearNotify(panel.id);
    // The panel is about to be detached (api.clear runs next), and WebKitGTK
    // never fires a blur for a textarea removed from the DOM — leaving xterm
    // believing the terminal is still focused, so restoring the session into
    // an inactive pane would paint a filled cursor instead of an outlined one.
    // Blur explicitly first (a no-op for panes that were never focused).
    entry.terminal.blur();
    parkedSessions.set(sessionId, { slot, element });
  }
}

/**
 * Jump to a workspace slot: park the current layout's sessions so they keep
 * running in the background, save the layout, restore the target (closing the
 * live panels and re-attaching the target's parked sessions or respawning from
 * its saved layout), seed empty slots with a fresh opencode panel, and refresh
 * the strip.
 */
export function switchToWorkspace(slot: number): void {
  void switchWorkspace(getApi(), slot, (_panels, leavingSlot) =>
    parkWorkspaceSessions(leavingSlot),
  ).then((restored) => {
    // Restored panels carry serialized ids like `panel-1`, so bump the
    // counter past them before any new panel is added (avoids duplicates).
    for (const panel of getApi().panels) {
      const m = /^panel-(\d+)$/.exec(panel.id);
      if (m) bumpPanelCounter(parseInt(m[1], 10));
    }
    if (!restored) addPanelWithMode("opencode");
    renderWorkspaceStrip();
    // Reconcile cursor fill/outline state with the newly active pane after
    // parked sessions were re-attached and fresh ones spawned.
    syncTerminalCursorFocus();
  });
}

/** Last rendered strip state, so layout churn doesn't rebuild identical rows. */
let stripContainer: HTMLElement | null = null;
let stripSignature = "";

/** Re-render the sidebar workspace-slot strip from the workspace module. */
export function renderWorkspaceStrip(): void {
  const container = sidebarState.workspacesEl;
  if (!container) return;
  const current = getCurrentSlot();
  const slots = getWorkspaceSlots();
  const signature = `${current}|${slots
    .map((ws) => `${ws.slot}:${ws.hasLayout ? 1 : 0}:${ws.name ?? ""}`)
    .join(",")}`;
  // Dockview fires layout changes for drags/resizes that don't change the
  // slot list; rebuilding ten rows with fresh listeners each time is wasted.
  if (container === stripContainer && signature === stripSignature) return;
  stripContainer = container;
  stripSignature = signature;

  container.replaceChildren();
  for (const ws of slots) {
    const row = document.createElement("button");
    row.type = "button";
    row.className = "workspace-slot";
    if (ws.slot === current) row.classList.add("active");

    const num = document.createElement("span");
    num.className = "workspace-slot-num";
    num.textContent = String(ws.slot);

    const label = document.createElement("span");
    label.className = "workspace-slot-label";
    label.textContent = ws.name ?? `workspace ${ws.slot}`;

    const dot = document.createElement("span");
    dot.className = "workspace-slot-dot";
    if (ws.hasLayout) dot.classList.add("filled");

    row.append(num, label, dot);
    row.addEventListener("click", () => switchToWorkspace(ws.slot));
    row.addEventListener("dblclick", (e) => {
      e.stopPropagation();
      void renameWorkspacePrompt(ws.slot);
    });
    container.appendChild(row);
  }
}

/** Prompt for a workspace slot's name (double-click a strip row). */
export async function renameWorkspacePrompt(slot: number): Promise<void> {
  const ws = getWorkspaceSlots().find((w) => w.slot === slot);
  const name = await openPromptModal({
    title: `Rename workspace ${slot}`,
    label: "Workspace name",
    placeholder: "e.g. docs, backend, agents",
    hint: `Leave empty to clear the name. ${getSettings().keybinds.workspace1}…${getSettings().keybinds.workspace10} switches workspaces.`,
    value: ws?.name ?? "",
    confirmText: "Save",
  });
  if (name === null) return;
  await renameWorkspace(slot, name);
  renderWorkspaceStrip();
}
