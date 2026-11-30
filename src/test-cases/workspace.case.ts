/**
 * Tests for workspace persistence and switching (workspace.ts): loading the
 * per-cwd document, renaming/clearing slots, switching layouts, restoring,
 * and the debounced layout-change binding.
 */

import { beforeEach, describe, expect, mock, test } from "bun:test";

interface Panel {
  id: string;
  api: { setActive: () => void };
}

function layout(panelId = "panel-1") {
  return {
    grid: { root: { type: "branch", data: [] } },
    panels: { [panelId]: { id: panelId, contentComponent: "terminal" } },
  };
}

const cwd = "/home/me/project";
let cwdError = false;
let savedDoc: unknown = {};
let getError = false;
const setCalls: Array<{ cwd: string; layout: unknown }> = [];

mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === "workspace_cwd") {
      if (cwdError) throw new Error("no cwd");
      return cwd;
    }
    if (cmd === "workspace_get") {
      if (getError) throw new Error("unreadable");
      return savedDoc;
    }
    if (cmd === "workspace_set") {
      setCalls.push({ cwd: String(args?.cwd), layout: args?.layout });
      return undefined;
    }
    return undefined;
  },
}));

const workspace = await import("../workspace");

function makeApi(
  options: {
    panels?: Panel[];
    activePanel?: Panel;
    saved?: unknown;
    onDidLayoutChange?: (cb: () => void) => void;
    maximized?: boolean;
  } = {},
) {
  const panels = options.panels ?? [];
  const api = {
    panels,
    activePanel: options.activePanel,
    toJSON: () => {
      api.toJSONCalls++;
      return options.saved ?? layout();
    },
    clear: () => {
      api.cleared++;
      panels.length = 0;
    },
    fromJSON: (value: unknown) => {
      api.restored.push(value);
    },
    maximized: options.maximized ?? false,
    hasMaximizedGroup: () => api.maximized,
    exitMaximizedGroup: () => {
      api.exitMaximizedCalls++;
      api.maximized = false;
    },
    cleared: 0,
    restored: [] as unknown[],
    exitMaximizedCalls: 0,
    toJSONCalls: 0,
    onDidLayoutChange: (cb: () => void) => {
      options.onDidLayoutChange?.(cb);
    },
  };
  return api;
}

beforeEach(() => {
  savedDoc = {};
  getError = false;
  cwdError = false;
  setCalls.length = 0;
});

describe("loadWorkspaces", () => {
  test("resolves the cwd once and exposes the saved slots", async () => {
    savedDoc = {
      current: 2,
      slots: {
        "1": { name: "docs", layout: layout("panel-1") },
        "2": { layout: layout("panel-2") },
      },
    };
    await workspace.loadWorkspaces();
    expect(workspace.getWorkspaceCwd()).toBe("/home/me/project");
    expect(workspace.getCurrentSlot()).toBe(2);
    expect(workspace.getWorkspaceSlots()).toEqual([
      { slot: 1, name: "docs", hasLayout: true },
      { slot: 2, name: undefined, hasLayout: true },
    ]);
    expect(workspace.getSlotLabel(1)).toBe("docs");
    expect(workspace.getSlotLabel(2)).toBe("workspace 2");
  });

  test("keeps existing state when the backend read fails", async () => {
    savedDoc = { current: 1, slots: { "1": { name: "kept" } } };
    await workspace.loadWorkspaces();
    getError = true;
    await workspace.loadWorkspaces();
    expect(workspace.getSlotLabel(1)).toBe("kept");
  });
});

describe("renameWorkspace", () => {
  test("persists a trimmed name and writes the full document", async () => {
    savedDoc = { current: 3, slots: { "3": { name: "old" } } };
    await workspace.loadWorkspaces();
    setCalls.length = 0;

    await workspace.renameWorkspace(3, "  new name  ");
    expect(workspace.getSlotLabel(3)).toBe("new name");
    expect(setCalls).toHaveLength(1);
    expect(setCalls[0]).toEqual({
      cwd: "/home/me/project",
      layout: expect.objectContaining({
        current: 3,
        slots: { "3": { name: "new name" } },
      }),
    });
  });
});

describe("clearCurrentWorkspaceIfEmpty", () => {
  test("drops an unnamed empty current slot from state and disk", async () => {
    savedDoc = { current: 1, slots: { "1": { layout: layout() } } };
    await workspace.loadWorkspaces();
    const api = makeApi({ panels: [] });
    await workspace.restoreWorkspace(api as never);
    setCalls.length = 0;

    workspace.clearCurrentWorkspaceIfEmpty();
    expect(workspace.getWorkspaceSlots()).not.toContainEqual(expect.objectContaining({ slot: 1 }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(setCalls).toHaveLength(1);
    expect(setCalls[0].layout).toMatchObject({ current: 1, slots: {} });
  });

  test("keeps a named slot and any slot with open panels", async () => {
    savedDoc = { current: 1, slots: { "1": { name: "named", layout: layout() } } };
    await workspace.loadWorkspaces();
    await workspace.restoreWorkspace(makeApi({ panels: [] }) as never);
    workspace.clearCurrentWorkspaceIfEmpty();
    expect(workspace.getSlotLabel(1)).toBe("named");

    savedDoc = { current: 1, slots: { "1": { layout: layout() } } };
    await workspace.loadWorkspaces();
    await workspace.restoreWorkspace(
      makeApi({ panels: [{ id: "p", api: { setActive() {} } }] }) as never,
    );
    workspace.clearCurrentWorkspaceIfEmpty();
    expect(workspace.getWorkspaceSlots()).toContainEqual({ slot: 1, hasLayout: true });
  });
});

describe("switchWorkspace", () => {
  beforeEach(async () => {
    savedDoc = {
      current: 1,
      slots: {
        "1": { layout: layout("panel-1") },
        "2": { name: "two", layout: layout("panel-2") },
        "3": { name: "empty" },
      },
    };
    await workspace.loadWorkspaces();
  });

  test("rejects out-of-range targets", async () => {
    const api = makeApi();
    expect(await workspace.switchWorkspace(api as never, 0)).toBe(false);
    expect(await workspace.switchWorkspace(api as never, 11)).toBe(false);
  });

  test("treats the current slot as a no-op based on live panels", async () => {
    const empty = makeApi({ panels: [] });
    expect(await workspace.switchWorkspace(empty as never, 1)).toBe(false);
    const live = makeApi({ panels: [{ id: "p", api: { setActive() {} } }] });
    expect(await workspace.switchWorkspace(live as never, 1)).toBe(true);
  });

  test("captures the outgoing layout, persists, and restores the target", async () => {
    const outgoing = layout("old-panel");
    const panels: Panel[] = [{ id: "old-panel", api: { setActive() {} } }];
    const api = makeApi({ panels, saved: outgoing });
    let before: { panels: unknown[]; leaving: number } | undefined;
    setCalls.length = 0;

    const switched = await workspace.switchWorkspace(api as never, 2, (leaving, slot) => {
      before = { panels: leaving, leaving: slot };
    });

    expect(switched).toBe(true);
    expect(before?.leaving).toBe(1);
    expect(api.cleared).toBe(1);
    expect(api.restored).toEqual([layout("panel-2")]);
    expect(setCalls).toHaveLength(1);
    expect(setCalls[0].layout).toMatchObject({
      current: 2,
      slots: {
        "1": { layout: outgoing },
        "2": { name: "two", layout: layout("panel-2") },
        "3": { name: "empty" },
      },
    });
    expect(workspace.getCurrentSlot()).toBe(2);
  });

  test("exits a maximized group before capturing the outgoing layout", async () => {
    const api = makeApi({
      panels: [{ id: "old-panel", api: { setActive() {} } }],
      maximized: true,
    });
    const capturedIn: boolean[] = [];
    const toJSON = api.toJSON;
    api.toJSON = () => {
      capturedIn.push(api.maximized);
      return toJSON();
    };

    await workspace.switchWorkspace(api as never, 2);

    // A maximized group must be restored first: serializing it in place makes
    // dockview unhide and re-fit every hidden pane (and save a transient view).
    expect(api.exitMaximizedCalls).toBe(1);
    expect(capturedIn).toEqual([false]);
  });

  test("returns false for an empty target slot", async () => {
    const api = makeApi({ panels: [{ id: "p", api: { setActive() {} } }] });
    expect(await workspace.switchWorkspace(api as never, 3)).toBe(false);
    expect(api.restored).toEqual([]);
    expect(workspace.getCurrentSlot()).toBe(3);
  });

  test("ignores a second switch while the first is mid-flight", async () => {
    const api = makeApi({ panels: [{ id: "p", api: { setActive() {} } }] });
    const first = workspace.switchWorkspace(api as never, 2);
    const second = workspace.switchWorkspace(api as never, 3);
    expect(await second).toBe(true);
    expect(await first).toBe(true);
    // The in-flight switch wins; the ignored keypress does not change slots.
    expect(workspace.getCurrentSlot()).toBe(2);
  });
});

describe("restoreWorkspace", () => {
  test("applies a saved layout for the current slot", async () => {
    savedDoc = { current: 2, slots: { "2": { layout: layout("panel-2") } } };
    const api = makeApi();
    expect(await workspace.restoreWorkspace(api as never)).toBe(true);
    expect(api.restored).toEqual([layout("panel-2")]);
  });

  test("returns false when the current slot has no layout", async () => {
    savedDoc = { current: 2, slots: { "2": { name: "named" } } };
    const api = makeApi();
    expect(await workspace.restoreWorkspace(api as never)).toBe(false);
    expect(api.restored).toEqual([]);
  });

  test("never throws when dockview rejects the saved layout", async () => {
    savedDoc = { current: 1, slots: { "1": { layout: layout() } } };
    const api = makeApi();
    api.fromJSON = () => {
      throw new Error("invalid layout");
    };
    expect(await workspace.restoreWorkspace(api as never)).toBe(false);
  });
});

describe("bindWorkspaceSave", () => {
  test("debounces layout changes and ignores empty layouts", async () => {
    savedDoc = { current: 1, slots: {} };
    await workspace.loadWorkspaces();
    let notify: (() => void) | undefined;
    const api = makeApi({
      panels: [{ id: "p", api: { setActive() {} } }],
      onDidLayoutChange: (cb) => {
        notify = cb;
      },
    });
    setCalls.length = 0;

    workspace.bindWorkspaceSave(api as never);
    // cwd is already known, so binding persists the current layout once.
    expect(notify).toBeDefined();
    notify?.();
    notify?.();
    await new Promise((resolve) => setTimeout(resolve, 550));
    expect(setCalls).toHaveLength(1);
    expect(setCalls[0].layout).toMatchObject({
      current: 1,
      slots: { "1": { layout: layout() } },
    });

    // A layout with no panels is not persisted.
    api.toJSON = () => ({ grid: {}, panels: {} });
    notify?.();
    await new Promise((resolve) => setTimeout(resolve, 550));
    expect(setCalls).toHaveLength(1);
  });

  test("skips serialization while a group is maximized, then saves on restore", async () => {
    savedDoc = { current: 1, slots: {} };
    await workspace.loadWorkspaces();
    let notify: (() => void) | undefined;
    const api = makeApi({
      panels: [{ id: "p", api: { setActive() {} } }],
      onDidLayoutChange: (cb) => {
        notify = cb;
      },
      maximized: true,
    });
    setCalls.length = 0;

    workspace.bindWorkspaceSave(api as never);
    notify?.();
    await new Promise((resolve) => setTimeout(resolve, 550));
    expect(api.toJSONCalls).toBe(0);
    expect(api.exitMaximizedCalls).toBe(0);
    expect(setCalls).toHaveLength(0);

    // Leaving maximize is a layout change of its own; that save captures the
    // restored (normal) grid.
    api.maximized = false;
    notify?.();
    await new Promise((resolve) => setTimeout(resolve, 550));
    expect(api.toJSONCalls).toBe(1);
    expect(setCalls).toHaveLength(1);
  });
});
