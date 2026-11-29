import { isKnownModeAll } from "../agents";
import { customs, type Mode } from "../modes";

import { dndState } from "./state";

/** A session start request carried across a drag or passed to a panel. */
export interface SessionDrag {
  mode: Mode;
  /** Directory the shell should start in (e.g. a worktree path). */
  cwd?: string;
}

/** Custom MIME type used to drag sidebar entries into the dockview layout. */
export const DND_MIME = "application/x-hivefield-session";

/** Serialize a session drag payload (JSON, so it carries the optional cwd). */
export function serializeDrag(drag: SessionDrag): string {
  return JSON.stringify(drag);
}

/**
 * Read the requested session (mode + optional cwd) from a drag payload.
 * Tolerates platforms (WebKitGTK / Tauri on Linux) that only preserve the
 * `text/plain` target across a drag instead of our custom MIME type, and
 * falls back to a bare mode string for compatibility.
 */
export function readDragPayload(dt: DataTransfer | null | undefined): SessionDrag | undefined {
  if (!dt) return undefined;
  let raw: string;
  try {
    raw = dt.getData(DND_MIME) || dt.getData("text/plain");
  } catch {
    // Some WebKitGTK builds throw on getData() for foreign MIME types;
    // the in-memory drag payload covers those cases.
    return undefined;
  }
  if (!raw) return undefined;
  try {
    const parsed = JSON.parse(raw) as { mode?: unknown; cwd?: unknown };
    if (
      parsed &&
      typeof parsed === "object" &&
      typeof parsed.mode === "string" &&
      isKnownModeAll(parsed.mode, customs())
    ) {
      return {
        mode: parsed.mode as Mode,
        cwd: typeof parsed.cwd === "string" ? parsed.cwd : undefined,
      };
    }
  } catch {
    // Not JSON — fall through to the bare-mode legacy payload.
  }
  return isKnownModeAll(raw, customs()) ? { mode: raw as Mode } : undefined;
}

/** Safely read the MIME types a drag exposes (WebKitGTK can hide/null them). */
function dataTransferTypes(dt: DataTransfer | null | undefined): string[] {
  if (!dt?.types) return [];
  try {
    return Array.from(dt.types);
  } catch {
    return [];
  }
}

/**
 * True while one of our sidebar sessions is being dragged over a drop
 * target. The module-level flag is authoritative (payloads are unreadable
 * during `dragover` on WebKitGTK); the dataTransfer checks are a fallback for
 * platforms that do expose the payload. dockview's own tab drags set
 * `text/plain` to `""`, so this never collides with its internal DnD.
 */
export function isHiveFieldDrag(dt: DataTransfer | null | undefined): boolean {
  if (dndState.sidebarDragActive) return true;
  if (!dt) return false;
  const types = dataTransferTypes(dt);
  if (types.includes(DND_MIME)) return true;
  return types.includes("text/plain") && readDragPayload(dt) !== undefined;
}

/**
 * Resolve the session a drop carries: prefer the live dataTransfer payload
 * (reliable in `drop` events), falling back to the payload captured at
 * `dragstart` — but only while a sidebar drag is actually in flight, so a
 * stale payload is never applied to an unrelated drop.
 */
export function resolveDragPayload(dt: DataTransfer | null | undefined): SessionDrag | undefined {
  const live = readDragPayload(dt);
  if (live) return live;

  // Fall back to the payload captured at `dragstart`: WebKitGTK strips the
  // transfer entirely (getData returns "" and `types` is empty), and it can
  // also deliver the `drop` *after* `dragend`. The in-memory copy stays
  // resolvable for a short grace window, refreshed while the drag hovers.
  if (Date.now() > dndState.pendingSessionExpiresAt) return undefined;
  if (!dt) return dndState.pendingSessionDrag;
  try {
    if (dt.getData(DND_MIME) || dt.getData("text/plain")) {
      // The transfer is readable but didn't parse as a session — a foreign
      // drag (external text, a file), not one of ours.
      return undefined;
    }
  } catch {
    // getData threw: treat like a stripped WebKitGTK transfer.
  }
  if (dataTransferTypes(dt).includes("Files")) return undefined;
  return dndState.pendingSessionDrag;
}

/** Small floating label used as the custom drag image for sidebar entries. */
export function buildDragGhost(source: { icon: string; label: string }): HTMLElement {
  const ghost = document.createElement("div");
  ghost.className = "drag-ghost";
  const icon = document.createElement("span");
  icon.className = "drag-ghost-icon";
  icon.textContent = source.icon;
  ghost.appendChild(icon);
  ghost.appendChild(document.createTextNode(source.label));
  return ghost;
}
