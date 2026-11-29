import { openSessionAtPoint } from "../sessions";
import { getApi } from "../state";
import { openNewWindow } from "../windows";

import { setNewWindowIndicator } from "./indicator";
import { isHiveFieldDrag, resolveDragPayload, type SessionDrag } from "./payload";
import { DRAG_GRACE_MS, dndState } from "./state";

/**
 * Remove any drop-target overlay dockview left behind. WebKitGTK can swallow
 * the `drop`/`dragleave` that would normally clear it, leaving a grey
 * highlight stuck on the workspace after the mouse is released.
 */
export function clearStuckDropOverlay(): void {
  for (const dropzone of document.querySelectorAll<HTMLElement>(".dv-drop-target-dropzone")) {
    dropzone.parentElement?.classList.remove("dv-drop-target");
    dropzone.remove();
  }
}

/**
 * End the in-flight sidebar drag: drop the flag that makes isHiveFieldDrag()
 * accept every drag and drop the stored payload. Every release path (the
 * mouseup net, the drop handler) must call this — if a swallowed `dragend`
 * leaves dndState.sidebarDragActive set, isHiveFieldDrag() returns true for every
 * subsequent drag and resolveDragPayload() falls through to the stale
 * dndState.pendingSessionDrag for unrelated foreign drops. It also hides the
 * per-drag UI (the drop overlay, the new-window indicator). Note: the
 * sidebar `dragend` handler intentionally does NOT call this — it keeps the
 * payload alive for the grace window so a late WebKitGTK `drop` still
 * resolves.
 */
export function resetSidebarDndState(): void {
  dndState.sidebarDragActive = false;
  dndState.pendingSessionDrag = undefined;
  dndState.pendingSessionExpiresAt = 0;
  dndState.lastSidebarDragOver = undefined;
  dndState.sidebarDragOutside = false;
  setNewWindowIndicator(false);
  clearStuckDropOverlay();
}
/**
 * WebKitGTK workaround: dockview's own drop targets sometimes lose the final
 * `drop` (the preview overlay still shows while hovering — only the release
 * is dropped on the floor) or deliver it late. This layer makes the sidebar
 * drag resilient:
 *
 * - `dragover` records the last hovered workspace position and preventDefaults
 *   so WebKitGTK reliably fires the `drop`, and keeps the in-memory payload
 *   fresh for long drags;
 * - a capture-phase `drop` opens the session itself when dockview did not
 *   already (its overlay state can be missing at the release point);
 * - `dragend` on the sidebar recovers a swallowed `drop` by opening the
 *   session at the last hovered position;
 * - a `mouseup` net covers the worst case where even `dragend` never fires.
 */
export function setupSidebarDndFallback() {
  const terminalEl = document.getElementById("terminal")!;
  const inTerminal = (clientX: number, clientY: number) => {
    const r = terminalEl.getBoundingClientRect();
    return clientX >= r.left && clientX <= r.right && clientY >= r.top && clientY <= r.bottom;
  };

  // Track where a sidebar drag hovers so a swallowed `drop` can still open
  // the session from `dragend`. Cleared when the pointer leaves the workspace
  // so a release over the sidebar stays a cancel.
  document.addEventListener(
    "dragover",
    (e) => {
      if (!isHiveFieldDrag(e.dataTransfer)) return;
      // Keep the in-memory payload fresh for arbitrarily long drags.
      dndState.pendingSessionExpiresAt = Date.now() + DRAG_GRACE_MS;
      // Outside the window bounds means the drag left the window (the
      // gesture that opens the dragged session in a new window).
      dndState.sidebarDragOutside =
        e.clientX < 0 ||
        e.clientY < 0 ||
        e.clientX > window.innerWidth ||
        e.clientY > window.innerHeight;
      // The new-window drop indicator follows the Alt modifier on every hover
      // (keyboard events may not reach the page mid-drag on WebKitGTK).
      setNewWindowIndicator(e.altKey);
      if (inTerminal(e.clientX, e.clientY)) {
        // preventDefault so WebKitGTK reliably delivers the final `drop`.
        e.preventDefault();
        dndState.lastSidebarDragOver = { clientX: e.clientX, clientY: e.clientY };
      } else {
        dndState.lastSidebarDragOver = undefined;
      }
    },
    true,
  );

  // A `dragleave` with no related target means the pointer left the document
  // (the window). This is the reliable "drag out of the window" signal —
  // WebKitGTK stops delivering `dragover` events once the pointer is outside.
  document.addEventListener(
    "dragleave",
    (e) => {
      if (!dndState.sidebarDragActive) return;
      if (e.relatedTarget === null) dndState.sidebarDragOutside = true;
    },
    true,
  );

  // Worst-case recovery: if a sidebar drag produced neither a `drop` nor a
  // `dragend` (WebKitGTK can lose the drag state machine after showing the
  // overlay), the first `mouseup` is the release — open the session at the
  // last hovered position.
  document.addEventListener(
    "mouseup",
    () => {
      // Not our drag (or it already ended): nothing to clean up — and a late
      // WebKitGTK `drop` may still be on its way, so leave the grace window
      // intact.
      if (!dndState.sidebarDragActive) return;
      if (
        dndState.dragOpenedSession ||
        // A drag that left the window belongs to the new-window gesture;
        // never fall back to splitting the pane it hovered before leaving.
        dndState.sidebarDragOutside ||
        !dndState.lastSidebarDragOver ||
        !dndState.pendingSessionDrag
      ) {
        // Nothing left to release: a session already opened through the drop
        // path, a drag that left the window, or a drag that ended without
        // ever hovering the terminal whose `dragend` was swallowed. Either
        // way this mouseup ends the drag — clear the in-flight state so a
        // stuck dndState.sidebarDragActive can't make isHiveFieldDrag() accept every
        // subsequent drag and let the stale payload leak into an unrelated
        // foreign drop.
        resetSidebarDndState();
        return;
      }
      const { clientX, clientY } = dndState.lastSidebarDragOver;
      if (openSessionAtPoint(clientX, clientY, dndState.pendingSessionDrag)) {
        dndState.dragOpenedSession = true;
      }
      resetSidebarDndState();
    },
    true,
  );

  // Capture phase: this runs before dockview's own handlers and only acts if
  // they ended up not opening a session.
  document.addEventListener(
    "drop",
    (e) => {
      const drag = resolveDragPayload(e.dataTransfer);
      if (!drag) {
        // A drop that resolves to nothing (a foreign drag, or an expired
        // payload) still ends any stale in-flight sidebar drag — otherwise
        // the stuck flags would keep accepting every subsequent drop and
        // overlay. Clear them so the next drag starts clean.
        resetSidebarDndState();
        return;
      }
      dndState.dragSawDrop = true;
      e.preventDefault(); // don't let the webview insert/paste the payload
      const before = getApi().panels.length;
      setTimeout(() => {
        // A drop that opened a session in a *new* window (the Alt indicator
        // or a drag-out) sets dndState.dragOpenedSession synchronously; dockview opens
        // in-window drops synchronously (panels grew). Either way the drag is
        // over — drop the in-flight state so a swallowed `dragend` can't
        // leave it set.
        if (dndState.dragOpenedSession || getApi().panels.length > before) {
          resetSidebarDndState();
          return;
        }
        if (openSessionAtPoint(e.clientX, e.clientY, drag)) {
          dndState.dragOpenedSession = true;
        }
        resetSidebarDndState();
      }, 0);
    },
    true,
  );

  // The Alt modifier drives the new-window drop indicator. During an HTML5
  // drag WebKitGTK may stop delivering key events to the page, so `dragover`
  // also refreshes it from `altKey`; these handlers cover the case where Alt
  // is pressed before the drag starts (the keydown fires before dragstart).
  // Losing focus (dragging out onto another app) hides it defensively.
  window.addEventListener("keydown", (e) => {
    if (e.key === "Alt" && dndState.sidebarDragActive) setNewWindowIndicator(true);
  });
  window.addEventListener("keyup", (e) => {
    if (e.key === "Alt" && dndState.sidebarDragActive) setNewWindowIndicator(false);
  });
  window.addEventListener("blur", () => setNewWindowIndicator(false));
}
/**
 * The sidebar's drag-start handler records the in-flight drag state.
 * `dndState.sidebarDragActive`/`dndState.pendingSessionDrag` are exported as writable bindings
 * so the sidebar can set them; this helper keeps the assignments in one place.
 */
export function beginSidebarDrag(drag: SessionDrag): void {
  dndState.sidebarDragActive = true;
  dndState.pendingSessionDrag = drag;
  dndState.pendingSessionExpiresAt = Date.now() + DRAG_GRACE_MS;
  dndState.dragSawDrop = false;
  dndState.dragOpenedSession = false;
  dndState.lastSidebarDragOver = undefined;
  dndState.sidebarDragOutside = false;
  setNewWindowIndicator(false);
}

/**
 * Called by the dockview drop integration (main.ts) when a drop actually
 * opened a session, so the dragend/mouseup fallbacks don't double-open.
 */
export function markDragOpenedSession(): void {
  dndState.dragOpenedSession = true;
}

/**
 * The sidebar's `dragend` handler. Fires whether the drag was dropped or
 * cancelled. WebKitGTK sometimes swallows the final `drop` (the overlay was
 * shown, the release did nothing): if no drop was delivered and no session
 * opened, release the session at the last hovered workspace position
 * instead. The in-memory payload stays resolvable for a grace window so a
 * `drop` that arrives after `dragend` still opens its session.
 */
export function endSidebarDrag(e: DragEvent): void {
  dndState.sidebarDragActive = false;
  setNewWindowIndicator(false);
  if (!dndState.dragOpenedSession && !dndState.dragSawDrop && dndState.pendingSessionDrag) {
    // Decide where the drag actually ended. WebKitGTK's dragend
    // coordinates are not always trustworthy (a drop outside the window
    // can report stale in-window coordinates, especially on Wayland), and
    // its `dragleave` can fire spuriously with a null relatedTarget. So:
    // coordinates clearly outside the window, or ambiguous coordinates
    // combined with the dragleave flag, mean the session was dragged out
    // and belongs in a brand-new window; clearly-inside coordinates win
    // over a spurious dragleave flag.
    const MARGIN = 8;
    const clearlyInside =
      e.clientX >= MARGIN &&
      e.clientY >= MARGIN &&
      e.clientX <= window.innerWidth - MARGIN &&
      e.clientY <= window.innerHeight - MARGIN;
    const clearlyOutside =
      e.clientX < 0 ||
      e.clientY < 0 ||
      e.clientX > window.innerWidth ||
      e.clientY > window.innerHeight;
    const endedOutside = clearlyOutside || (dndState.sidebarDragOutside && !clearlyInside);
    if (endedOutside) {
      openNewWindow(dndState.pendingSessionDrag.mode);
      dndState.dragOpenedSession = true;
    } else if (dndState.lastSidebarDragOver) {
      // In-window release (WebKitGTK swallowed the `drop`): open the
      // session at the last hovered workspace position.
      const { clientX, clientY } = dndState.lastSidebarDragOver;
      if (openSessionAtPoint(clientX, clientY, dndState.pendingSessionDrag)) {
        dndState.dragOpenedSession = true;
      }
    }
  }
  // Clear any drop overlay dockview never got a chance to remove.
  clearStuckDropOverlay();
  dndState.lastSidebarDragOver = undefined;
  dndState.sidebarDragOutside = false;
}
