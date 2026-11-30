/**
 * Tests for the pure session helpers (sessions.ts): tab-label shortening and
 * fresh session codename generation. The lifecycle parts need dockview/xterm,
 * so only the DOM-free surface is covered here.
 *
 * sessions.ts transitively imports modules that attach global listeners on
 * load, so the test installs a minimal window/document stand-in first.
 */

import { afterAll, beforeAll, describe, expect, test } from "bun:test";

type SessionsModule = typeof import("./sessions");

let sessions: SessionsModule;
let state: typeof import("./state");
let restoreWindow: (() => void) | undefined;
let restoreDocument: (() => void) | undefined;

beforeAll(async () => {
  const g = globalThis as Record<string, unknown>;
  const hadWindow = "window" in g;
  const hadDocument = "document" in g;
  const oldWindow = g.window;
  const oldDocument = g.document;
  g.window = {
    addEventListener() {},
    removeEventListener() {},
    innerWidth: 1200,
    innerHeight: 800,
  };
  g.document = {
    querySelectorAll: () => [],
    addEventListener() {},
    removeEventListener() {},
    body: { appendChild() {} },
  };
  restoreWindow = () => {
    if (hadWindow) g.window = oldWindow;
    else delete g.window;
  };
  restoreDocument = () => {
    if (hadDocument) g.document = oldDocument;
    else delete g.document;
  };
  sessions = await import("./sessions");
  state = await import("./state");
});

afterAll(() => {
  restoreDocument?.();
  restoreWindow?.();
});

describe("shortLabel", () => {
  test("uses the last segment of a POSIX path", () => {
    expect(sessions.shortLabel("/home/me/projects/hivefield")).toBe("hivefield");
  });

  test("ignores trailing separators and repeated slashes", () => {
    expect(sessions.shortLabel("/home/me/projects/hivefield/")).toBe("hivefield");
    expect(sessions.shortLabel("/home//me/")).toBe("me");
  });

  test("handles Windows-style paths", () => {
    expect(sessions.shortLabel("C:\\Users\\me\\project")).toBe("project");
    expect(sessions.shortLabel("C:\\Users\\me\\project\\")).toBe("project");
    expect(sessions.shortLabel("C:\\")).toBe("C:");
  });

  test("keeps the full path when there is no segment (root)", () => {
    expect(sessions.shortLabel("/")).toBe("/");
    expect(sessions.shortLabel("")).toBe("");
  });
});

describe("togglePaneMaximize", () => {
  function fakePanel() {
    let maximized = false;
    const calls = { maximize: 0, exit: 0 };
    return {
      calls,
      panel: {
        api: {
          isMaximized: () => maximized,
          maximize: () => {
            maximized = true;
            calls.maximize++;
          },
          exitMaximized: () => {
            maximized = false;
            calls.exit++;
          },
        },
      },
    };
  }

  test("maximizes the active panel and reports its state", () => {
    const { panel, calls } = fakePanel();
    state.setApi({ activePanel: panel } as never);
    expect(sessions.isPaneMaximized()).toBe(false);
    expect(sessions.togglePaneMaximize()).toBe(true);
    expect(calls.maximize).toBe(1);
    expect(sessions.isPaneMaximized()).toBe(true);
  });

  test("restores an already-maximized pane", () => {
    const { panel, calls } = fakePanel();
    state.setApi({ activePanel: panel } as never);
    sessions.togglePaneMaximize();
    expect(sessions.togglePaneMaximize()).toBe(true);
    expect(calls.maximize).toBe(1);
    expect(calls.exit).toBe(1);
    expect(sessions.isPaneMaximized()).toBe(false);
  });

  test("does nothing without an active panel", () => {
    state.setApi({ activePanel: undefined } as never);
    expect(sessions.isPaneMaximized()).toBe(false);
    expect(sessions.togglePaneMaximize()).toBe(false);
  });
});

describe("balanceWorkspace", () => {
  function fakeBalanceApi(options: { panels?: number; fullscreen?: boolean } = {}) {
    let maximized = false;
    const calls = {
      exitGroup: 0,
      exitPanel: 0,
      fromJSON: [] as Array<{ layout: unknown; options: unknown }>,
      setActive: 0,
    };
    const panels = Array.from({ length: options.panels ?? 2 }, (_, index) => ({
      id: `panel-${index + 1}`,
      api: {
        isMaximized: () => maximized,
        exitMaximized: () => {
          maximized = false;
          calls.exitPanel++;
        },
        setActive: () => calls.setActive++,
      },
    }));
    const api = {
      panels,
      activePanel: panels[0],
      hasMaximizedGroup: () => options.fullscreen ?? false,
      exitMaximizedGroup: () => calls.exitGroup++,
      toJSON: () => ({
        grid: {
          root: {
            type: "branch",
            data: [
              { type: "leaf", data: { id: "panel-1", views: ["panel-1"] }, size: 700 },
              { type: "leaf", data: { id: "panel-2", views: ["panel-2"] }, size: 300 },
            ],
          },
          width: 1000,
          height: 800,
          orientation: "HORIZONTAL",
        },
        panels: {},
      }),
      fromJSON: (layout: unknown, fromOptions: unknown) => {
        calls.fromJSON.push({ layout, options: fromOptions });
      },
    };
    return { api, calls, setMaximized: () => (maximized = true) };
  }

  test("does nothing when the workspace has no panes", () => {
    const { api, calls } = fakeBalanceApi({ panels: 0 });
    state.setApi(api as never);
    expect(sessions.balanceWorkspace()).toBe(false);
    expect(calls.fromJSON).toEqual([]);
  });

  test("clears maximize/fullscreen and applies an even layout", () => {
    const { api, calls, setMaximized } = fakeBalanceApi({ fullscreen: true });
    setMaximized();
    state.setApi(api as never);

    expect(sessions.balanceWorkspace()).toBe(true);
    expect(calls.exitGroup).toBe(1);
    expect(calls.exitPanel).toBe(1);
    expect(calls.fromJSON).toHaveLength(1);
    expect(calls.fromJSON[0].options).toEqual({ reuseExistingPanels: true });

    const layout = calls.fromJSON[0].layout as {
      grid: { root: { data: Array<{ size: number }> } };
    };
    expect(layout.grid.root.data.map((child) => child.size)).toEqual([500, 500]);
    // Focus returns to the pane the user was looking at.
    expect(calls.setActive).toBe(1);
  });

  test("a single pane is already balanced and is not reloaded", () => {
    const { api, calls } = fakeBalanceApi({ panels: 1 });
    state.setApi(api as never);
    expect(sessions.balanceWorkspace()).toBe(true);
    expect(calls.fromJSON).toEqual([]);
    expect(calls.setActive).toBe(1);
  });
});

describe("generateSessionName", () => {
  test("produces a lowercase adjective-noun codename", () => {
    const name = sessions.generateSessionName();
    expect(name).toMatch(/^[a-z]+-[a-z]+$/);
  });

  test("produces different names across many draws", () => {
    const names = new Set(Array.from({ length: 40 }, () => sessions.generateSessionName()));
    // The generator has only ~500 combinations, but 40 independent draws
    // landing on one value would mean it is not random at all.
    expect(names.size).toBeGreaterThan(1);
  });
});
