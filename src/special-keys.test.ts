/**
 * Tests for the special-keys bar (special-keys.ts): the key catalog is sane
 * and unique, and clicking a key routes its bytes to the active session.
 */

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { DEFAULT_SETTINGS } from "./settings";
import {
  applySpecialKeysSetting,
  isSpecialKeysVisible,
  SPECIAL_KEYS,
  sendSpecialKey,
} from "./special-keys";
import { panelToSession, setApi } from "./state";

type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
type Internals = { invoke?: Invoke };

let calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
let originalInvoke: Invoke | undefined;

function testWindow(): { __TAURI_INTERNALS__?: Internals } {
  return (globalThis as unknown as { window: { __TAURI_INTERNALS__?: Internals } }).window;
}

beforeEach(() => {
  calls = [];
  const internals = testWindow().__TAURI_INTERNALS__ ?? {};
  testWindow().__TAURI_INTERNALS__ = internals;
  originalInvoke = internals.invoke;
  internals.invoke = (cmd, args) => {
    calls.push({ cmd, args });
    return Promise.resolve();
  };
  panelToSession.clear();
  setApi({ activePanel: { id: "p1" }, panels: [{ id: "p1" }] } as never);
  panelToSession.set("p1", 7);
});

afterEach(() => {
  const internals = testWindow().__TAURI_INTERNALS__;
  if (internals) internals.invoke = originalInvoke;
});

describe("SPECIAL_KEYS", () => {
  test("ids and labels are unique", () => {
    const ids = new Set(SPECIAL_KEYS.map((k) => k.id));
    const labels = new Set(SPECIAL_KEYS.map((k) => k.label));
    expect(ids.size).toBe(SPECIAL_KEYS.length);
    expect(labels.size).toBe(SPECIAL_KEYS.length);
  });

  test("covers the control keys a terminal needs", () => {
    const data = new Set(SPECIAL_KEYS.map((k) => k.data));
    for (const seq of ["\x1b", "\t", "\x03", "\x1b[A", "\x1b[B", "\x1b[C", "\x1b[D"]) {
      expect(data.has(seq)).toBe(true);
    }
  });

  test("never emits an empty sequence", () => {
    for (const key of SPECIAL_KEYS) {
      expect(key.data.length).toBeGreaterThan(0);
      expect(key.title.length).toBeGreaterThan(0);
    }
  });
});

describe("sendSpecialKey", () => {
  test("writes the bytes to the active session", async () => {
    sendSpecialKey("\x1b[A");
    await Promise.resolve();
    expect(calls).toHaveLength(1);
    expect(calls[0].cmd).toBe("pty_write");
    expect(calls[0].args).toEqual({ sessionId: 7, data: "\x1b[A" });
  });

  test("is a no-op when no pane is active", async () => {
    setApi({ activePanel: undefined, panels: [] } as never);
    sendSpecialKey("\x1b");
    await Promise.resolve();
    expect(calls).toHaveLength(0);
  });
});

describe("defaults", () => {
  test("the bar is enabled by default", () => {
    expect(DEFAULT_SETTINGS.specialKeysBar).toBe(true);
    expect(typeof isSpecialKeysVisible()).toBe("boolean");
  });

  test("applySpecialKeysSetting is safe before the bar is mounted", () => {
    expect(() => applySpecialKeysSetting()).not.toThrow();
  });
});
