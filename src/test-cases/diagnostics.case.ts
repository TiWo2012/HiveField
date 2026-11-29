/**
 * Tests for the "Copy diagnostics" action (diagnostics.ts): it fetches the
 * backend blob and puts the formatted report on the clipboard.
 */

import { describe, expect, mock, test } from "bun:test";

const blob = {
  app: "hivefield",
  version: "0.1.2",
  os: "linux",
  arch: "x86_64",
  installDir: null,
  launchDir: "/home/me/project",
  gitRepo: "/home/me/project",
  gitCommit: "abc123",
  settingsSchemaVersion: 1,
  worktreeBaseDir: null,
  logFile: null,
};

let failInvoke = false;
const copied: string[] = [];
mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) => {
    if (cmd !== "diagnostics") throw new Error(`unexpected command ${cmd}`);
    if (failInvoke) throw new Error("backend unavailable");
    return blob;
  },
}));

mock.module("../clipboard", () => ({
  copyText: async (text: string) => {
    copied.push(text);
  },
}));

const diagnostics = await import("../diagnostics");

describe("copyDiagnostics", () => {
  test("formats the backend blob and copies it", async () => {
    copied.length = 0;
    failInvoke = false;
    await diagnostics.copyDiagnostics();
    expect(copied).toHaveLength(1);
    expect(copied[0]).toContain("hiveField diagnostics");
    expect(copied[0]).toContain("version: 0.1.2");
    expect(copied[0]).toContain("installDir: (none)");
  });

  test("propagates backend failures to the caller", async () => {
    copied.length = 0;
    failInvoke = true;
    await expect(diagnostics.copyDiagnostics()).rejects.toThrow("backend unavailable");
    expect(copied).toHaveLength(0);
  });
});
