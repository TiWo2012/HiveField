import { describe, expect, test } from "bun:test";
import { edgePath, GRAPH_COLORS, layoutCommitGraph } from "./git-graph";

const commit = (hash: string, parents: string[] = []) => ({ hash, parents });

describe("layoutCommitGraph", () => {
  test("linear history stays in one lane", () => {
    const layout = layoutCommitGraph([commit("c", ["b"]), commit("b", ["a"]), commit("a")]);
    expect(layout.rows.map((row) => row.lane)).toEqual([0, 0, 0]);
    expect(layout.laneCount).toBe(1);
    expect(layout.edges).toHaveLength(2);
    expect(layout.edges[0]).toMatchObject({ fromRow: 0, fromLane: 0, toRow: 1, toLane: 0 });
  });

  test("branches get separate lanes and merge edges converge", () => {
    const layout = layoutCommitGraph([
      commit("merge", ["b", "c"]),
      commit("b", ["base"]),
      commit("c", ["base"]),
      commit("base"),
    ]);
    expect(layout.byHash.get("merge")?.lane).toBe(0);
    expect(layout.byHash.get("b")?.lane).toBe(0);
    expect(layout.byHash.get("c")?.lane).toBe(1);
    // The shared base collapses back onto the primary lane.
    expect(layout.byHash.get("base")?.lane).toBe(0);
    expect(layout.laneCount).toBe(2);
    // merge -> b, merge -> c, b -> base, c -> base
    expect(layout.edges).toHaveLength(4);
    expect(layout.edges.some((e) => e.fromLane === 0 && e.toLane === 1)).toBe(true);
  });

  test("disconnected roots reuse a freed lane", () => {
    const layout = layoutCommitGraph([commit("a"), commit("b")]);
    expect(layout.byHash.get("a")?.lane).toBe(0);
    expect(layout.byHash.get("b")?.lane).toBe(0);
    expect(layout.laneCount).toBe(1);
    expect(layout.edges).toHaveLength(0);
  });

  test("parents outside the fetched window are not connected", () => {
    const layout = layoutCommitGraph([commit("tip", ["missing"])]);
    expect(layout.edges).toHaveLength(0);
    expect(layout.laneCount).toBe(1);
  });

  test("duplicate hashes are ignored", () => {
    const layout = layoutCommitGraph([commit("a"), commit("a")]);
    expect(layout.rows).toHaveLength(1);
  });

  test("empty history yields an empty one-lane layout", () => {
    const layout = layoutCommitGraph([]);
    expect(layout.rows).toHaveLength(0);
    expect(layout.edges).toHaveLength(0);
    expect(layout.laneCount).toBe(1);
  });

  test("colors come from the assigned lane", () => {
    const layout = layoutCommitGraph([commit("a"), commit("b")]);
    expect(layout.byHash.get("a")?.color).toBe(0);
    expect(layout.byHash.get("b")?.color).toBe(0);
    const branched = layoutCommitGraph([
      commit("merge", ["b", "c"]),
      commit("b", ["base"]),
      commit("c"),
      commit("base"),
    ]);
    expect(branched.byHash.get("c")?.color).toBe(1 % GRAPH_COLORS.length);
  });
});

describe("edgePath", () => {
  test("straight edge stays on one x coordinate", () => {
    expect(edgePath({ fromRow: 0, fromLane: 0, toRow: 1, toLane: 0, color: 0 }, 20, 10)).toBe(
      "M 5 10 L 5 30",
    );
  });

  test("lane change uses a cubic curve", () => {
    const path = edgePath({ fromRow: 0, fromLane: 0, toRow: 1, toLane: 1, color: 0 }, 20, 10);
    expect(path.startsWith("M 5 10 C")).toBe(true);
    expect(path.endsWith("15 30")).toBe(true);
  });
});
