/**
 * Commit-graph layout for the right sidebar's visual history.
 *
 * Git history is a DAG, but a terminal sidebar only has room for a compact
 * lane drawing. This module assigns every commit a row/lane and emits the
 * edges between them, so the UI can draw the graph as an SVG behind the
 * commit rows. It is pure (no DOM), which keeps the tricky lane bookkeeping
 * testable.
 */

/** Minimal commit shape needed for layout (git_log returns more fields). */
export interface GraphCommit {
  hash: string;
  parents: string[];
}

export interface GraphRow {
  hash: string;
  /** Zero-based graph column. */
  lane: number;
  /** Index into GRAPH_COLORS. */
  color: number;
}

export interface GraphEdge {
  fromRow: number;
  fromLane: number;
  toRow: number;
  toLane: number;
  color: number;
}

export interface GraphLayout {
  /** One entry per commit, in the same order (newest first). */
  rows: GraphRow[];
  /** hash -> row, for quickly finding a parent's position. */
  byHash: Map<string, GraphRow>;
  edges: GraphEdge[];
  /** Number of lanes the graph needs (at least 1). */
  laneCount: number;
}

/** Lane palette; kept distinct from the theme so the graph stays readable. */
export const GRAPH_COLORS = [
  "#89b4fa",
  "#a6e3a1",
  "#f9e2af",
  "#f5c2e7",
  "#94e2d5",
  "#fab387",
  "#cba6f7",
  "#f38ba8",
] as const;

/**
 * Assign lanes to `commits` (newest first) and connect every commit to its
 * parents that are present in the list. Parents outside the fetched window
 * are left unconnected rather than drawing a misleading line through rows
 * that belong to other branches.
 *
 * The algorithm keeps a frontier of hashes expected in each lane. A commit
 * takes the lane already waiting for it, or the first free lane when it is a
 * new branch tip. Its first parent inherits that lane; additional (merge)
 * parents are placed in free lanes. Converging branches (both sides reaching
 * the same parent) collapse onto one lane at the shared parent.
 */
export function layoutCommitGraph(commits: readonly GraphCommit[]): GraphLayout {
  const rows: GraphRow[] = [];
  const byHash = new Map<string, GraphRow>();
  const lanes: Array<string | undefined> = [];

  for (const commit of commits) {
    if (!commit.hash || byHash.has(commit.hash)) continue;

    let lane = lanes.indexOf(commit.hash);
    if (lane === -1) {
      lane = lanes.indexOf(undefined);
      if (lane === -1) {
        lane = lanes.length;
        lanes.push(undefined);
      }
    }

    // If another lane was also waiting for this commit (two branches just
    // merged into it), collapse it so the drawing converges.
    for (let i = 0; i < lanes.length; i++) {
      if (i !== lane && lanes[i] === commit.hash) lanes[i] = undefined;
    }

    const row: GraphRow = {
      hash: commit.hash,
      lane,
      color: lane % GRAPH_COLORS.length,
    };
    rows.push(row);
    byHash.set(commit.hash, row);

    const [first, ...extra] = commit.parents;
    lanes[lane] = first;
    for (const parent of extra) {
      if (!parent || lanes.includes(parent)) continue;
      let free = lanes.indexOf(undefined);
      if (free === -1) {
        free = lanes.length;
        lanes.push(undefined);
      }
      lanes[free] = parent;
    }
  }

  // Trim lanes that never received a visible row so the SVG isn't wider than
  // the drawing it contains.
  const laneCount = Math.max(1, ...rows.map((row) => row.lane + 1));

  const edges: GraphEdge[] = [];
  const commitByHash = new Map(commits.map((commit) => [commit.hash, commit]));
  rows.forEach((row, fromRow) => {
    const commit = commitByHash.get(row.hash);
    if (!commit) return;
    for (const parentHash of commit.parents) {
      const parent = byHash.get(parentHash);
      if (!parent) continue;
      edges.push({
        fromRow,
        fromLane: row.lane,
        toRow: rows.indexOf(parent),
        toLane: parent.lane,
        color: row.color,
      });
    }
  });

  return { rows, byHash, edges, laneCount };
}

/**
 * SVG path for one edge. Straight down the same lane; an S-curve when the
 * parent sits in another lane. `rowHeight` must match the commit row height.
 */
export function edgePath(edge: GraphEdge, rowHeight: number, laneWidth: number): string {
  const x1 = edge.fromLane * laneWidth + laneWidth / 2;
  const y1 = edge.fromRow * rowHeight + rowHeight / 2;
  const x2 = edge.toLane * laneWidth + laneWidth / 2;
  const y2 = edge.toRow * rowHeight + rowHeight / 2;
  if (x1 === x2) return `M ${x1} ${y1} L ${x2} ${y2}`;
  const midY = (y1 + y2) / 2;
  return `M ${x1} ${y1} C ${x1} ${midY}, ${x2} ${midY}, ${x2} ${y2}`;
}
