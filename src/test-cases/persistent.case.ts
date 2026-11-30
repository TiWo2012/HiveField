/**
 * Tests for the persistent-session frontend (persistent.ts): the setting
 * toggle, IPC listing/killing with the backend unavailable, and re-attaching
 * a detached session through the session launcher.
 */

import { beforeEach, describe, expect, mock, test } from "bun:test";

const invokes: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
let tmuxSessions: Array<import("../persistent").PersistentSessionInfo> = [];
let failTmux = false;

mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    invokes.push({ cmd, args });
    if (cmd === "tmux_sessions") {
      if (failTmux) throw new Error("tmux is not installed");
      return tmuxSessions;
    }
    if (cmd === "tmux_kill" && failTmux) throw new Error("tmux is not installed");
    return undefined;
  },
}));

const panelCalls: unknown[][] = [];
mock.module("../sessions/actions", () => ({
  addPanelWithMode: (...args: unknown[]) => {
    panelCalls.push(args);
    return { id: "restored" };
  },
}));

const persistent = await import("../persistent");
const { DEFAULT_SETTINGS, updateSettings } = await import("../settings");

beforeEach(async () => {
  invokes.length = 0;
  panelCalls.length = 0;
  tmuxSessions = [];
  failTmux = false;
  await updateSettings({ ...DEFAULT_SETTINGS });
});

describe("persistenceEnabled", () => {
  test("follows the persistentSessions setting", async () => {
    expect(persistent.persistenceEnabled()).toBe(false);
    await updateSettings({ persistentSessions: true });
    expect(persistent.persistenceEnabled()).toBe(true);
  });
});

describe("listPersistentSessions", () => {
  test("returns the sessions reported by the backend", async () => {
    tmuxSessions = [
      { key: "abc", name: "hivefield-abc", mode: "opencode", attached: false, createdAt: 1 },
    ];
    await expect(persistent.listPersistentSessions()).resolves.toEqual(tmuxSessions);
    expect(invokes.filter((i) => i.cmd === "tmux_sessions")).toHaveLength(1);
  });

  test("returns an empty list when the backend has no tmux", async () => {
    failTmux = true;
    await expect(persistent.listPersistentSessions()).resolves.toEqual([]);
  });
});

describe("killPersistentSession", () => {
  test("asks the backend to kill the session", async () => {
    await persistent.killPersistentSession("abc");
    expect(invokes).toContainEqual({ cmd: "tmux_kill", args: { key: "abc" } });
  });

  test("swallows a backend failure instead of rejecting", async () => {
    failTmux = true;
    await expect(persistent.killPersistentSession("abc")).resolves.toBeUndefined();
  });
});

describe("reattachPersistentSession", () => {
  test("opens a pane carrying the session key", () => {
    const session = {
      key: "abc",
      name: "hivefield-abc",
      mode: "opencode",
      title: "Persistent agent",
      cwd: "/home/me/project",
      attached: false,
      createdAt: 1,
    };
    persistent.reattachPersistentSession(session);
    expect(panelCalls).toEqual([
      ["opencode", undefined, "/home/me/project", "Persistent agent", { sessionKey: "abc" }],
    ]);
  });
});
