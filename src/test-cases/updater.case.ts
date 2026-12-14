/**
 * Tests for the updater client (updater.ts): it must forward the backend
 * commands verbatim and unwrap the payload of the progress/done events it
 * listens for.
 */

import { describe, expect, mock, test } from "bun:test";

const invokes: Array<{ cmd: string; args: unknown }> = [];
const listeners = new Map<string, (event: { payload: unknown }) => void>();
const unlistenCalls: string[] = [];

mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: unknown) => {
    invokes.push({ cmd, args });
    if (cmd === "is_dev_build") return false;
    if (cmd === "updater_check") return { currentVersion: "1.0.0", latestVersion: "1.1.0" };
    if (cmd === "updater_install") return { version: "1.1.0", path: "/opt/hivefield" };
    throw new Error(`unexpected command ${cmd}`);
  },
}));

mock.module("@tauri-apps/api/event", () => ({
  listen: async (name: string, handler: (event: { payload: unknown }) => void) => {
    listeners.set(name, handler);
    return () => {
      unlistenCalls.push(name);
      listeners.delete(name);
    };
  },
}));

const { checkForUpdates, installUpdate, isDevBuild, onUpdateDone, onUpdateProgress } = await import(
  "../updater"
);

describe("updater commands", () => {
  test("isDevBuild invokes is_dev_build", async () => {
    expect(await isDevBuild()).toBe(false);
    expect(invokes.at(-1)).toEqual({ cmd: "is_dev_build", args: undefined });
  });

  test("checkForUpdates invokes updater_check and returns its result", async () => {
    const info = await checkForUpdates();
    expect(invokes.at(-1)).toEqual({ cmd: "updater_check", args: { source: "stable" } });
    expect(info.currentVersion).toBe("1.0.0");
    expect(info.latestVersion).toBe("1.1.0");
  });

  test("checkForUpdates forwards the dev update source", async () => {
    await checkForUpdates("dev");
    expect(invokes.at(-1)).toEqual({ cmd: "updater_check", args: { source: "dev" } });
  });

  test("installUpdate invokes updater_install and returns its result", async () => {
    const done = await installUpdate();
    expect(invokes.at(-1)).toEqual({ cmd: "updater_install", args: { source: "stable" } });
    expect(done).toEqual({ version: "1.1.0", path: "/opt/hivefield" });
  });

  test("installUpdate forwards the dev update source", async () => {
    await installUpdate("dev");
    expect(invokes.at(-1)).toEqual({ cmd: "updater_install", args: { source: "dev" } });
  });
});

describe("updater events", () => {
  test("onUpdateProgress unwraps the event payload and returns unlisten", async () => {
    const seen: unknown[] = [];
    const unlisten = await onUpdateProgress((progress) => seen.push(progress));
    expect(listeners.has("updater://progress")).toBe(true);
    listeners.get("updater://progress")?.({ payload: { percent: 42, total: 1000 } });
    expect(seen).toEqual([{ percent: 42, total: 1000 }]);
    unlisten();
    expect(unlistenCalls).toContain("updater://progress");
    expect(listeners.has("updater://progress")).toBe(false);
  });

  test("onUpdateDone unwraps the install result", async () => {
    const seen: unknown[] = [];
    const unlisten = await onUpdateDone((done) => seen.push(done));
    listeners.get("updater://done")?.({ payload: { version: "2.0.0", path: "/tmp/app" } });
    expect(seen).toEqual([{ version: "2.0.0", path: "/tmp/app" }]);
    unlisten();
    expect(listeners.has("updater://done")).toBe(false);
  });
});
