import type { SessionDrag } from "./payload";

/** How long a captured drag payload stays resolvable after the drag ends. */
export const DRAG_GRACE_MS = 1000;

/**
 * In-flight sidebar drag state shared by the payload, indicator, and fallback
 * modules. A single object keeps every mutable field in one place while
 * avoiding cross-module reassignment of imported `let` bindings.
 */
export interface SidebarDndState {
  sidebarDragActive: boolean;
  pendingSessionDrag: SessionDrag | undefined;
  pendingSessionExpiresAt: number;
  dragSawDrop: boolean;
  dragOpenedSession: boolean;
  sidebarDragOutside: boolean;
  newWindowIndicatorVisible: boolean;
  newWindowDropEl: HTMLElement | null;
  lastSidebarDragOver: { clientX: number; clientY: number } | undefined;
}

export const dndState: SidebarDndState = {
  sidebarDragActive: false,
  pendingSessionDrag: undefined,
  pendingSessionExpiresAt: 0,
  dragSawDrop: false,
  dragOpenedSession: false,
  sidebarDragOutside: false,
  newWindowIndicatorVisible: false,
  newWindowDropEl: null,
  lastSidebarDragOver: undefined,
};
