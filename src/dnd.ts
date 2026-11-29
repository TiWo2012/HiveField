/**
 * Sidebar session drag & drop: the drag payload serialization, the custom
 * drag ghost, the new-window drop indicator, and the WebKitGTK resilience
 * layer (stripped MIME types, swallowed `drop`s, late `dragend`s).
 *
 * The implementation lives in `./dnd/*`; this module is the public surface.
 */

export {
  beginSidebarDrag,
  clearStuckDropOverlay,
  endSidebarDrag,
  markDragOpenedSession,
  resetSidebarDndState,
  setupSidebarDndFallback,
} from "./dnd/fallback";
export { setNewWindowIndicator } from "./dnd/indicator";
export type { SessionDrag } from "./dnd/payload";
export {
  buildDragGhost,
  DND_MIME,
  isHiveFieldDrag,
  readDragPayload,
  resolveDragPayload,
  serializeDrag,
} from "./dnd/payload";
export { DRAG_GRACE_MS } from "./dnd/state";
