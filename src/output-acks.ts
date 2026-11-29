/**
 * PTY output acknowledgements.
 *
 * The backend batches all panes' output into one event per frame and throttles
 * each session while too much output is unacknowledged (see `pty.rs`
 * `OutputHub`). A chunk's `sent` value is its cumulative byte count, so the
 * frontend only has to report the highest `sent` it has parsed — no byte
 * arithmetic, and non-ASCII text cannot make the accounting drift.
 *
 * xterm parses writes asynchronously, so acks are recorded from the write
 * callback and flushed once per task instead of invoking the backend for every
 * chunk.
 */

import { invoke } from "@tauri-apps/api/core";

interface OutputAck {
  sessionId: number;
  sent: number;
}

/** Highest parsed `sent` per session, waiting to be flushed. */
const pending = new Map<number, number>();
let scheduled: ReturnType<typeof setTimeout> | undefined;

/** Record that xterm has parsed a session's output through `sent`. */
export function ackOutput(sessionId: number, sent: number): void {
  const previous = pending.get(sessionId);
  if (previous !== undefined && previous >= sent) return;
  pending.set(sessionId, sent);
  if (scheduled !== undefined) return;
  scheduled = setTimeout(flushOutputAcks, 0);
}

/** Send the accumulated acks in one IPC command. */
export function flushOutputAcks(): void {
  if (scheduled !== undefined) {
    clearTimeout(scheduled);
    scheduled = undefined;
  }
  if (pending.size === 0) return;
  const acks: OutputAck[] = Array.from(pending, ([sessionId, sent]) => ({
    sessionId,
    sent,
  }));
  pending.clear();
  invoke("pty_ack", { acks }).catch(() => {});
}
