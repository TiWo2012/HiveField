/**
 * Tests for windows.ts: "New Window" forwards the launch directory and an
 * optional start mode to the backend, and backend failures stay non-fatal.
 */

import { beforeEach, describe, expect, mock, test } from "bun:test";

const invoked: Array<{ cmd: string; args: unknown }> = [];
let shouldFail = false;
let cwd: string | undefined = "/home/me/project";

mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: unknown) => {
    invoked.push({ cmd, args });
    if (shouldFail) throw new Error("backend unavailable");
    return undefined;
  },
}));

mock.module("../workspace", () => ({
  getWorkspaceCwd: () => cwd,
}));

const windows = await import("../windows");

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  invoked.length = 0;
  shouldFail = false;
  cwd = "/home/me/project";
});

describe("openNewWindow", () => {
  test("opens a window scoped to the launch directory", async () => {
    windows.openNewWindow();
    await flush();
    expect(invoked).toEqual([{ cmd: "window_new", args: { cwd: "/home/me/project" } }]);
  });

  test("passes the requested start mode", async () => {
    windows.openNewWindow("opencode");
    await flush();
    expect(invoked).toEqual([
      { cmd: "window_new", args: { cwd: "/home/me/project", startMode: "opencode" } },
    ]);
  });

  test("omits the cwd until the workspace has resolved one", async () => {
    cwd = undefined;
    windows.openNewWindow("raw");
    await flush();
    expect(invoked).toEqual([{ cmd: "window_new", args: { cwd: undefined, startMode: "raw" } }]);
  });

  test("swallows backend failures", async () => {
    shouldFail = true;
    const errors: unknown[] = [];
    const originalError = console.error;
    console.error = (...args: unknown[]) => errors.push(args);
    try {
      windows.openNewWindow();
      await flush();
    } finally {
      console.error = originalError;
    }
    expect(errors).toHaveLength(1);
    expect(invoked[0]?.cmd).toBe("window_new");
  });
});
