/**
 * Workspace layout balancing.
 *
 * "Balance" keeps the current pane topology (which pane is beside/below which)
 * but equalizes every split ratio, so all panes stay visible and each one gets
 * the largest equal share of its parent split. The pure helper here rewrites a
 * serialized dockview grid; `balanceWorkspace` in `./actions` applies it with
 * `reuseExistingPanels` so terminals are not recreated.
 */

import type { SerializedDockview } from "dockview";

type Orientation = "HORIZONTAL" | "VERTICAL";

/** Minimal shape of dockview's serialized grid nodes (leaves + branches). */
interface GridNode {
  type: "leaf" | "branch";
  data: unknown;
  size?: number;
  visible?: boolean;
}

interface SerializedGrid {
  root: GridNode;
  width: number;
  height: number;
  orientation: Orientation;
}

const opposite = (orientation: Orientation): Orientation =>
  orientation === "HORIZONTAL" ? "VERTICAL" : "HORIZONTAL";

/**
 * Recursively distribute `available` equally among a branch's visible
 * children, then descend using each child's new box dimensions.
 */
function balanceNode(
  node: GridNode,
  orientation: Orientation,
  width: number,
  height: number,
): void {
  if (node.type !== "branch" || !Array.isArray(node.data) || node.data.length === 0) return;
  const children = node.data as GridNode[];
  const visible = children.filter((child) => child.visible !== false);
  if (visible.length === 0) return;

  const hidden = children.filter((child) => child.visible === false);
  const extent = Math.max(0, orientation === "HORIZONTAL" ? width : height);
  const hiddenExtent = hidden.reduce((total, child) => total + (child.size ?? 0), 0);
  const available = Math.max(0, extent - hiddenExtent);
  const base = Math.floor(available / visible.length);

  let used = 0;
  for (let index = 0; index < visible.length; index++) {
    const child = visible[index];
    // Give the rounding remainder to the last child so the sizes add up to
    // the full extent instead of leaving a 1-2px gap.
    const size = index === visible.length - 1 ? Math.max(0, available - used) : base;
    used += size;
    child.size = size;

    const childWidth = orientation === "HORIZONTAL" ? size : width;
    const childHeight = orientation === "HORIZONTAL" ? height : size;
    balanceNode(child, opposite(orientation), childWidth, childHeight);
  }

  // Collapsed/hidden children keep their footprint, but their own internal
  // splits are balanced within it so expanding them later is balanced too.
  for (const child of hidden) {
    const childWidth = orientation === "HORIZONTAL" ? (child.size ?? 0) : width;
    const childHeight = orientation === "HORIZONTAL" ? height : (child.size ?? 0);
    balanceNode(child, opposite(orientation), childWidth, childHeight);
  }
}

/**
 * Return a copy of `layout` with every split ratio equalized. Floating/popout
 * groups and panel state are left untouched; only grid `size` fields change.
 */
export function balanceSerializedLayout(layout: SerializedDockview): SerializedDockview {
  // Layout documents are plain JSON, so a JSON round-trip is a safe deep copy
  // and keeps the caller's live/persisted snapshot untouched.
  const balanced = JSON.parse(JSON.stringify(layout)) as SerializedDockview;
  const grid = balanced.grid as unknown as SerializedGrid;
  if (!grid?.root) return balanced;
  balanceNode(grid.root, grid.orientation, grid.width, grid.height);
  return balanced;
}
