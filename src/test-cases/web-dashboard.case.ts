/**
 * The web dashboard opener: resolves the authenticated URL from the backend
 * and hands it to the system browser.
 */

import { describe, expect, mock, test } from "bun:test";

const invoked: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
const url = "http://127.0.0.1:4777/#token=abc123";
let fail = false;

mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    invoked.push({ cmd, args });
    if (cmd === "web_dashboard_url") {
      if (fail) throw new Error("disabled");
      return url;
    }
    return undefined;
  },
}));

const { openWebDashboard } = await import("../web-dashboard");

describe("openWebDashboard", () => {
  test("opens the URL returned by the backend", async () => {
    invoked.length = 0;
    fail = false;
    await openWebDashboard();
    expect(invoked).toEqual([
      { cmd: "web_dashboard_url", args: undefined },
      { cmd: "open_url", args: { url } },
    ]);
  });

  test("propagates a disabled-API error instead of opening a dead URL", async () => {
    invoked.length = 0;
    fail = true;
    await expect(openWebDashboard()).rejects.toThrow("disabled");
    expect(invoked).toEqual([{ cmd: "web_dashboard_url", args: undefined }]);
    fail = false;
  });
});
