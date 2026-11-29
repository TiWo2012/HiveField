/**
 * Tests for "Open Directory…" (open-directory.ts): opening a folder must
 * switch the window's project — backend cwd first, then the frontend
 * workspace — and only seed a default session when nothing was restored.
 */

import { beforeEach, describe, expect, mock, test } from "bun:test";

const calls = {
  invoke: [] as [string, Record<string, unknown> | undefined][],
  switchProject: [] as string[],
  addPanel: [] as unknown[][],
  killed: [] as number[],
  refresh: 0,
};
let currentCwd: string | undefined = "/projects/old";
let switchResult = false;
let defaultMode: string | undefined = "opencode";
let dialogPick: string | null = "/projects/new";
let setCwdFails = false;
let apiPanels: { id: string }[] = [];

const parkedSessions = new Map<number, unknown>();

// `@tauri-apps/api/dpi` (loaded transitively by the dialog plugin) imports
// helpers from core, so keep the real exports alongside the invoke mock.
import * as actualCore from "@tauri-apps/api/core";

mock.module("@tauri-apps/api/core", () => ({
  ...actualCore,
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    calls.invoke.push([cmd, args]);
    if (cmd === "window_set_cwd") {
      if (setCwdFails) throw "not a directory";
      return String(args?.cwd);
    }
    return undefined;
  },
}));
mock.module("@tauri-apps/plugin-dialog", () => ({
  open: async () => dialogPick,
}));
mock.module("../agents", () => ({ RAW_MODE: "raw" }));
mock.module("../modes", () => ({
  defaultMode: () => defaultMode,
}));
mock.module("../right-sidebar", () => ({
  refreshRightSidebar: () => calls.refresh++,
}));
mock.module("../sessions", () => ({
  addPanelWithMode: (...args: unknown[]) => calls.addPanel.push(args),
  killParkedSession: (id: number) => calls.killed.push(id),
}));
mock.module("../state", () => ({
  bumpPanelCounter: () => {},
  getApi: () => ({ panels: apiPanels }),
  parkedSessions,
}));
mock.module("../workspace", () => ({
  getWorkspaceCwd: () => currentCwd,
  switchProject: async (_api: unknown, path: string) => {
    calls.switchProject.push(path);
    return switchResult;
  },
}));

const { openDirectory, openDirectoryAt } = await import("../open-directory");

beforeEach(() => {
  calls.invoke.length = 0;
  calls.switchProject.length = 0;
  calls.addPanel.length = 0;
  calls.killed.length = 0;
  calls.refresh = 0;
  currentCwd = "/projects/old";
  switchResult = false;
  defaultMode = "opencode";
  dialogPick = "/projects/new";
  setCwdFails = false;
  apiPanels = [];
  parkedSessions.clear();
});

describe("openDirectoryAt", () => {
  test("re-scopes the window backend-first, then switches the workspace", async () => {
    await openDirectoryAt("/projects/new");

    expect(calls.invoke[0]).toEqual(["window_set_cwd", { cwd: "/projects/new" }]);
    // Only after the backend cwd is updated may the frontend switch, so
    // restored/spawned panels already resolve against the new project.
    const setCwdIndex = calls.invoke.findIndex(([cmd]) => cmd === "window_set_cwd");
    expect(setCwdIndex).toBe(0);
    expect(calls.switchProject).toEqual(["/projects/new"]);
    // No saved layout: seed the default agent in the new project.
    expect(calls.addPanel).toEqual([["opencode"]]);
    expect(calls.invoke.some(([cmd]) => cmd === "project_touch")).toBe(true);
    expect(calls.refresh).toBe(1);
  });

  test("a restored layout is not followed by an extra default session", async () => {
    switchResult = true;
    apiPanels = [{ id: "panel-3" }, { id: "panel-7" }];
    await openDirectoryAt("/projects/new");
    expect(calls.addPanel).toEqual([]);
  });

  test("falls back to a raw shell when no default agent is configured", async () => {
    defaultMode = undefined;
    await openDirectoryAt("/projects/new");
    expect(calls.addPanel).toEqual([["raw"]]);
  });

  test("opening the current project does not switch or tear anything down", async () => {
    await openDirectoryAt("/projects/old");
    expect(calls.switchProject).toEqual([]);
    expect(calls.addPanel).toEqual([["opencode"]]);
  });

  test("stops parked sessions from the outgoing project", async () => {
    parkedSessions.set(4, {});
    parkedSessions.set(9, {});
    await openDirectoryAt("/projects/new");
    expect(calls.killed).toEqual([4, 9]);
  });

  test("a rejected backend switch leaves the app untouched", async () => {
    setCwdFails = true;
    await openDirectoryAt("/not/a/dir");
    expect(calls.switchProject).toEqual([]);
    expect(calls.addPanel).toEqual([]);
    expect(calls.refresh).toBe(0);
  });
});

describe("openDirectory picker", () => {
  test("opens the chosen folder", async () => {
    await openDirectory();
    expect(calls.switchProject).toEqual(["/projects/new"]);
  });

  test("cancelling the dialog is a no-op", async () => {
    dialogPick = null;
    await openDirectory();
    expect(calls.invoke).toEqual([]);
    expect(calls.switchProject).toEqual([]);
  });
});
