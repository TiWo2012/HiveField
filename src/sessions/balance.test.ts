/**
 * Tests for workspace layout balancing (sessions/balance.ts): split ratios are
 * equalized recursively while the pane topology and panel state stay intact.
 */

import { describe, expect, test } from "bun:test";
import type { SerializedDockview } from "dockview";
import { balanceSerializedLayout } from "./balance";

function leaf(id: string, size: number): Record<string, unknown> {
  return {
    type: "leaf",
    data: { id, views: [id], activeView: id },
    size,
  };
}

function branch(orientation: string, size: number, data: unknown[]): Record<string, unknown> {
  return { type: "branch", data, size, orientation };
}

function layout(root: unknown, width: number, height: number): SerializedDockview {
  return {
    grid: {
      root,
      width,
      height,
      orientation: "HORIZONTAL",
    },
    panels: {
      a: { id: "a", contentComponent: "terminal" },
      b: { id: "b", contentComponent: "terminal" },
      c: { id: "c", contentComponent: "terminal" },
    },
  } as unknown as SerializedDockview;
}

describe("balanceSerializedLayout", () => {
  test("equalizes every split recursively", () => {
    const input = layout(
      branch("HORIZONTAL", 1000, [
        leaf("a", 700),
        branch("VERTICAL", 300, [leaf("b", 100), leaf("c", 200)]),
      ]),
      1000,
      800,
    );

    const result = balanceSerializedLayout(input);
    const root = result.grid.root as unknown as {
      data: Array<{ size: number; data: unknown }>;
    };

    // The horizontal split becomes 50/50 ...
    expect(root.data[0].size).toBe(500);
    expect(root.data[1].size).toBe(500);
    // ... and the nested vertical split divides the full height evenly.
    const nested = root.data[1] as unknown as { data: Array<{ size: number }> };
    expect(nested.data.map((child) => child.size)).toEqual([400, 400]);
  });

  test("puts the rounding remainder on the last child", () => {
    const input = layout(
      branch("HORIZONTAL", 100, [leaf("a", 10), leaf("b", 10), leaf("c", 10)]),
      100,
      50,
    );

    const result = balanceSerializedLayout(input);
    const root = result.grid.root as unknown as { data: Array<{ size: number }> };
    expect(root.data.map((child) => child.size)).toEqual([33, 33, 34]);
  });

  test("does not mutate the input layout", () => {
    const input = layout(branch("HORIZONTAL", 1000, [leaf("a", 700), leaf("b", 300)]), 1000, 800);
    const before = JSON.parse(JSON.stringify(input));

    balanceSerializedLayout(input);

    expect(input).toEqual(before);
  });

  test("keeps hidden children out of the equal split", () => {
    const hidden = { ...leaf("b", 100), visible: false };
    const input = layout(
      branch("HORIZONTAL", 1000, [leaf("a", 10), leaf("c", 10), hidden]),
      1000,
      800,
    );

    const result = balanceSerializedLayout(input);
    const root = result.grid.root as unknown as {
      data: Array<{ id?: string; size: number; visible?: boolean }>;
    };
    expect(root.data[0].size).toBe(450);
    expect(root.data[1].size).toBe(450);
    expect(root.data[2].size).toBe(100);
    expect(root.data[2].visible).toBe(false);
  });

  test("leaves panels and a single-pane layout untouched", () => {
    const input = layout(branch("HORIZONTAL", 1000, [leaf("a", 1000)]), 1000, 800);
    const result = balanceSerializedLayout(input);
    const root = result.grid.root as unknown as { data: Array<{ size: number }> };
    expect(root.data[0].size).toBe(1000);
    expect(result.panels).toEqual(input.panels);
  });
});
