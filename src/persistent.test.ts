/**
 * Tests for the frontend half of persistent sessions (persistent.ts): keys are
 * valid tmux session-name suffixes, and detached-session filtering only keeps
 * sessions no pane is attached to.
 */

import { describe, expect, test } from "bun:test";
import { detachedSessions, newSessionKey, type PersistentSessionInfo } from "./persistent";

/** Mirrors the backend's `valid_key` rule (see pty/tmux.rs). */
const VALID_KEY = /^[A-Za-z0-9_-]{1,64}$/;

function session(key: string, attached: boolean): PersistentSessionInfo {
  return { key, name: `hivefield-${key}`, mode: "raw", attached, createdAt: 0 };
}

describe("newSessionKey", () => {
  test("generates keys the backend accepts", () => {
    for (let i = 0; i < 50; i++) {
      const key = newSessionKey();
      expect(key).toMatch(VALID_KEY);
    }
  });

  test("generates distinct keys", () => {
    const keys = new Set(Array.from({ length: 100 }, () => newSessionKey()));
    expect(keys.size).toBe(100);
  });
});

describe("detachedSessions", () => {
  test("keeps only sessions with no attached client", () => {
    expect(
      detachedSessions([session("a", false), session("b", true), session("c", false)]),
    ).toEqual([session("a", false), session("c", false)]);
  });

  test("is empty when every session is attached", () => {
    expect(detachedSessions([session("a", true)])).toEqual([]);
  });
});
