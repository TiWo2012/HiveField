import {
  beginSidebarDrag,
  buildDragGhost,
  DND_MIME,
  endSidebarDrag,
  type SessionDrag,
  serializeDrag,
} from "../dnd";
import { sessionModes } from "../modes";
import type { AppSettings } from "../settings";
import { getSettings, subscribe } from "../settings";

import { sidebarState } from "./state";

/** Last visible-agent selection, to detect when the sidebar sources need rebuilding. */
let lastVisibleAgents = visibleAgentsKey(getSettings());

/**
 * Key over the visible-agent selection AND the custom-agent registry: adding
 * or removing a custom agent changes the offered sources just like toggling
 * an existing one, so the sidebar must rebuild in both cases.
 */
function visibleAgentsKey(s: AppSettings): string {
  return `${s.visibleAgents.join(",")}|${s.customAgents.map((a) => a.id).join(",")}`;
}

/**
 * (Re)build the drag sources at the top of the sidebar from the currently
 * visible session modes. Re-run whenever the `visibleAgents` setting changes
 * so hidden agents leave the sidebar immediately.
 */
export function buildSidebarSources(): void {
  if (!sidebarState.sourcesEl) return;
  sidebarState.sourcesEl.replaceChildren();

  const title = document.createElement("div");
  title.className = "sidebar-title";
  title.textContent = "New session";
  sidebarState.sourcesEl.appendChild(title);

  const modes = sessionModes();

  for (const source of modes) {
    const item = document.createElement("div");
    item.className = "drag-item";
    item.dataset.mode = source.mode;
    item.draggable = true;

    const icon = document.createElement("span");
    icon.className = "drag-icon";
    icon.textContent = source.icon;
    item.appendChild(icon);
    item.appendChild(document.createTextNode(source.label));

    item.addEventListener("dragstart", (e) => {
      const dt = e.dataTransfer;
      if (!dt) return;
      // Remember the drag in module state: WebKitGTK only surfaces the
      // payload to `drop` handlers, never to `dragover`, and sometimes
      // strips our custom MIME type entirely. The flag drives dockview's
      // drop-overlay acceptance; the stored payload survives any MIME loss.
      const drag: SessionDrag = { mode: source.mode };
      beginSidebarDrag(drag);
      // Advertise the session under our own MIME type *and* as plain text:
      // some WebKitGTK builds only surface the text/plain target across a
      // drag. JSON carries the mode plus an optional worktree cwd.
      const payload = serializeDrag(drag);
      dt.setData(DND_MIME, payload);
      dt.setData("text/plain", payload);
      dt.effectAllowed = "copy";

      // Custom ghost so the drag reads as a session, not a text blob.
      const ghost = buildDragGhost(source);
      document.body.appendChild(ghost);
      dt.setDragImage(ghost, 8, 8);
      requestAnimationFrame(() => ghost.remove());
    });

    // `dragend` fires whether the drag was dropped or cancelled — see
    // endSidebarDrag (dnd.ts) for the WebKitGTK recovery logic.
    item.addEventListener("dragend", (e) => endSidebarDrag(e));

    sidebarState.sourcesEl.appendChild(item);
  }
}
/**
 * Rebuild the sidebar's drag sources whenever the visible-agent selection
 * changes, so hidden agents disappear (and re-enabled ones reappear) without
 * restarting the app. Registered by init after buildSidebar.
 */
export function syncSidebarSourcesToSettings(): void {
  subscribe((settings) => {
    const visibleKey = visibleAgentsKey(settings);
    if (visibleKey !== lastVisibleAgents) {
      lastVisibleAgents = visibleKey;
      buildSidebarSources();
    }
  });
}
