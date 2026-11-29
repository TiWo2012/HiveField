import { openNewWindow } from "../windows";

import { isHiveFieldDrag, resolveDragPayload } from "./payload";
import { DRAG_GRACE_MS, dndState } from "./state";

/**
 * Show or hide the "drop to open in a new window" indicator. It is a
 * full-window drop surface that appears only while a sidebar drag hovers with
 * Alt held (see `setupSidebarDndFallback`), so it never clutters normal
 * dragging. Its background is deliberately opaque — the OS window can be
 * transparent, and a translucent fill would let the desktop bleed through.
 * Dropping on it opens the dragged session in a brand-new window.
 */
export function setNewWindowIndicator(visible: boolean): void {
  if (visible === dndState.newWindowIndicatorVisible) return;
  dndState.newWindowIndicatorVisible = visible;
  if (!visible) {
    dndState.newWindowDropEl?.remove();
    dndState.newWindowDropEl = null;
    return;
  }
  if (!dndState.newWindowDropEl) {
    const el = document.createElement("div");
    el.className = "new-window-drop";
    const icon = document.createElement("span");
    icon.className = "new-window-drop-icon";
    icon.textContent = "⤢";
    const label = document.createElement("span");
    label.className = "new-window-drop-label";
    label.textContent = "Drop to open in a new window";
    const inner = document.createElement("div");
    inner.className = "new-window-drop-inner";
    inner.appendChild(icon);
    inner.appendChild(label);
    el.appendChild(inner);

    // Accept the drag so WebKitGTK reliably delivers the `drop`, and keep the
    // in-memory payload fresh for arbitrarily long hovers.
    el.addEventListener("dragover", (e) => {
      if (!isHiveFieldDrag(e.dataTransfer)) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
      dndState.pendingSessionExpiresAt = Date.now() + DRAG_GRACE_MS;
    });
    // Dropping on the indicator opens the session in a new window instead of
    // the current one. `dndState.dragSawDrop`/`dndState.dragOpenedSession` stop the dragend and
    // document-level fallbacks from also opening a split.
    el.addEventListener("drop", (e) => {
      const drag = resolveDragPayload(e.dataTransfer);
      if (!drag) return;
      e.preventDefault();
      e.stopPropagation();
      dndState.dragSawDrop = true;
      dndState.dragOpenedSession = true;
      setNewWindowIndicator(false);
      openNewWindow(drag.mode);
    });
    // Hide once the pointer truly leaves the overlay (i.e. the window); a
    // transition onto a child element keeps it up.
    el.addEventListener("dragleave", (e) => {
      const related = e.relatedTarget as Node | null;
      if (!related || !el.contains(related)) setNewWindowIndicator(false);
    });
    document.body.appendChild(el);
    dndState.newWindowDropEl = el;
  }
}
