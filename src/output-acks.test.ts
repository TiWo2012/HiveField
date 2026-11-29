/**
 * Tests for PTY output acknowledgements: acks are coalesced to the highest
 * parsed `sent` per session and flushed to the backend in one command.
 */

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { ackOutput, flushOutputAcks } from "./output-acks";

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
});

afterEach(() => {
  // Flush any scheduled ack before restoring the shared test stub, so it
  // cannot call the next test file's `invoke`.
  flushOutputAcks();
  const internals = testWindow().__TAURI_INTERNALS__;
  if (internals) internals.invoke = originalInvoke;
});

describe("ackOutput", () => {
  test("flushes the highest sent value per session in one command", () => {
    ackOutput(1, 10);
    ackOutput(1, 5); // stale ack must not move the mark backwards
    ackOutput(2, 3);
    flushOutputAcks();

    expect(calls).toHaveLength(1);
    expect(calls[0].cmd).toBe("pty_ack");
    expect(calls[0].args?.acks).toEqual([
      { sessionId: 1, sent: 10 },
      { sessionId: 2, sent: 3 },
    ]);
  });

  test("clears pending acks after a flush", () => {
    ackOutput(1, 10);
    flushOutputAcks();
    flushOutputAcks();
    expect(calls).toHaveLength(1);
  });

  test("ignores a stale ack for the same session", () => {
    ackOutput(7, 42);
    ackOutput(7, 41);
    flushOutputAcks();
    expect(calls[0].args?.acks).toEqual([{ sessionId: 7, sent: 42 }]);
  });

  test("flushes automatically on the next task", async () => {
    ackOutput(3, 9);
    await new Promise((resolve) => setTimeout(resolve, 5));
    expect(calls).toHaveLength(1);
    expect(calls[0].args?.acks).toEqual([{ sessionId: 3, sent: 9 }]);
  });

  test("does nothing when there is nothing to ack", () => {
    flushOutputAcks();
    expect(calls).toHaveLength(0);
  });
});
