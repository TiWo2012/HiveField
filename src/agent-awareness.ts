/**
 * Agent awareness: a best-effort read of what each terminal session is doing,
 * derived from the output it prints.
 *
 * The terminal only sees a stream of bytes, so there is no reliable API for
 * "the agent is waiting for you". This module keeps a short, ANSI-stripped
 * tail of each session's visible output and classifies it into a small state
 * machine:
 *
 *  - `starting` — a fresh session that has not printed anything yet
 *  - `working`  — output is flowing (or it printed an explicit busy marker)
 *  - `waiting`  — output has settled on something that looks like a prompt or
 *                 a yes/no/approval question, so the agent needs the user
 *  - `idle`     — quiet, with no prompt-looking tail (e.g. a finished report)
 *  - `exited`   — the PTY is gone
 *
 * The classification is deliberately heuristic: false positives are worse
 * than false negatives, because a false "waiting" badge trains the user to
 * ignore it. Only high-confidence prompts/questions flip the state.
 *
 * Records are keyed by the same status key the title/indicator bookkeeping
 * uses (`panel id` or `parked:<sessionId>`), so awareness survives workspace
 * parking exactly like tab titles do.
 */

import { invoke } from "@tauri-apps/api/core";
import { isAgentModeAll, modeLabelAll } from "./agents";
import { customs } from "./modes";
import { getSettings } from "./settings";
import { isPanelActive, isWindowFocused } from "./state";

/** What a session is currently doing (as far as its output reveals). */
export type AgentActivity = "starting" | "working" | "waiting" | "idle" | "exited";

/** One session's awareness record. */
export interface AgentAwareness {
  activity: AgentActivity;
  /** Short human-readable explanation for the badge/tooltip. */
  reason: string;
  /** Epoch ms of the last output chunk. */
  lastOutputAt: number;
  /** Epoch ms when `activity` last changed. */
  updatedAt: number;
  /** Mode id / label captured when the session was first observed. */
  mode?: string;
  label?: string;
  /** True once a waiting episode has been surfaced to the user. */
  notified: boolean;
}

interface Record extends AgentAwareness {
  tail: string;
}

/** Only the tail matters; bound it so a chatty session cannot grow forever. */
const TAIL_LIMIT = 4000;

/** Output seen this recently counts as "working". */
export const WORKING_WINDOW_MS = 1200;

/** How long to wait after the last chunk before re-classifying a session. */
export const SETTLE_MS = WORKING_WINDOW_MS + 100;

const records = new Map<string, Record>();
const timers = new Map<string, ReturnType<typeof setTimeout>>();
const listeners = new Set<(key: string, next: AgentAwareness, prev?: AgentAwareness) => void>();

/** Subscribe to activity transitions (used by notifications and the sidebar). */
export function subscribeAwareness(
  listener: (key: string, next: AgentAwareness, prev?: AgentAwareness) => void,
): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** The current awareness for a status key, if it has ever produced output. */
export function awarenessFor(key: string): AgentAwareness | undefined {
  return records.get(key);
}

/** Snapshot of every tracked session. */
export function awarenessEntries(): ReadonlyArray<[string, AgentAwareness]> {
  return [...records.entries()];
}

/* ---------------------------------------------------------------------------
 * Pure classification helpers (unit-tested without timers or DOM).
 * ------------------------------------------------------------------------- */

/**
 * Remove ANSI/VT escape sequences from terminal output, mirroring the Rust
 * `strip_ansi` helper used by the HTTP API's transcript reads. Kept
 * best-effort: printable text and newlines survive, control sequences do not.
 */
export function stripAnsi(input: string): string {
  let out = "";
  let i = 0;
  while (i < input.length) {
    const ch = input[i];
    if (ch !== "\x1b") {
      out += ch;
      i++;
      continue;
    }
    const next = input[i + 1];
    if (next === "[") {
      // CSI: parameters/intermediates, then one final byte (@-~).
      i += 2;
      while (i < input.length) {
        const code = input.charCodeAt(i);
        i++;
        if (code >= 0x40 && code <= 0x7e) break;
      }
    } else if (next === "]") {
      // OSC: ends with BEL or ST (ESC \).
      i += 2;
      while (i < input.length) {
        if (input[i] === "\x07") {
          i++;
          break;
        }
        if (input[i] === "\x1b" && input[i + 1] === "\\") {
          i += 2;
          break;
        }
        i++;
      }
    } else if (next === "P" || next === "^" || next === "_") {
      // DCS / PM / APC: ends with ST.
      i += 2;
      while (i < input.length) {
        if (input[i] === "\x1b" && input[i + 1] === "\\") {
          i += 2;
          break;
        }
        i++;
      }
    } else if (next === "(" || next === ")" || next === "*" || next === "+") {
      i += 3; // charset selection: ESC ( <byte>
    } else {
      i += 2; // two-byte escape (e.g. ESC 7)
    }
  }
  return out;
}

/**
 * The last non-blank visible line of terminal output, with carriage-return
 * redraws and ANSI sequences normalized away. TUI agents redraw whole
 * screens, so the final line is usually the most meaningful one.
 */
export function lastVisibleLine(tail: string): string {
  const clean = stripAnsi(tail).replace(/\r/g, "\n");
  const lines = clean.split("\n");
  for (let i = lines.length - 1; i >= 0; i--) {
    const line = lines[i].trim();
    if (line) return line;
  }
  return "";
}

/** High-confidence "the agent wants input" patterns. */
const WAITING_PATTERNS: ReadonlyArray<{ re: RegExp; reason: string }> = [
  {
    re: /\b(?:do you want|would you like|shall i|should i)\b[^\n?]{0,120}\?/i,
    reason: "asks a question",
  },
  {
    re: /\b(?:continue|proceed|approve|confirm|overwrite|retry|allow|deny)\b[^\n?]{0,120}\?/i,
    reason: "asks for confirmation",
  },
  { re: /\[(?:y\/n|Y\/n|y\/N)\]/i, reason: "yes/no prompt" },
  { re: /\b(?:yes|no)\s*\/\s*(?:no|yes)\b/i, reason: "yes/no prompt" },
  {
    re: /\bpress (?:enter|any key|space|return)\b/i,
    reason: "waits for Enter",
  },
  {
    re: /\bwaiting for (?:input|your input|you|approval|confirmation|response|instructions)\b/i,
    reason: "waiting for input",
  },
  {
    re: /\b(?:input|response|approval|confirmation) (?:needed|required)\b/i,
    reason: "input needed",
  },
  {
    re: /\b(?:needs?|awaiting) (?:your )?(?:input|approval|confirmation|review)\b/i,
    reason: "waiting for input",
  },
];

/**
 * A trailing prompt marker (`>`, `❯`, `$`, `#`, `%`) on its own line. TUI
 * agents draw their composer as `> ` / `❯ `, and interactive CLIs fall back to
 * a shell-style prompt. The marker may be followed by an empty composer box,
 * so allow trailing whitespace only (not arbitrary text).
 */
const PROMPT_MARKER_RE = /(?:^|\n)\s*(?:[│|]\s*)?(?:>|❯|›|\$|#|%|\?)\s*$/;

/** Text that means "actively working", even during a quiet redraw pause. */
const BUSY_PATTERNS: ReadonlyArray<{ re: RegExp; reason: string }> = [
  { re: /\besc(?:ape)? to interrupt\b/i, reason: "agent is working" },
  {
    re: /\b(?:thinking|working|running|generating|analyzing|searching)\b[.…\s]*$/i,
    reason: "agent is working",
  },
  { re: /[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏⣾⣽⣻⢿⡿⣟⣯⣷]\s*$/u, reason: "agent is working" },
];

/** Whether the tail's last visible line looks like a prompt awaiting input. */
export function detectWaitingPrompt(tail: string): string | undefined {
  const line = lastVisibleLine(tail);
  if (!line) return undefined;
  for (const { re, reason } of WAITING_PATTERNS) {
    if (re.test(line)) return reason;
  }
  if (PROMPT_MARKER_RE.test(stripAnsi(tail).replace(/\r/g, "\n"))) {
    return "prompt is ready";
  }
  return undefined;
}

/** Whether the tail looks like an agent that is actively working. */
export function detectBusySignal(tail: string): string | undefined {
  const line = lastVisibleLine(tail);
  if (!line) return undefined;
  for (const { re, reason } of BUSY_PATTERNS) {
    if (re.test(line)) return reason;
  }
  return undefined;
}

/**
 * Classify a tail given how long it has been quiet. Pure: no timers, no state.
 */
export function classifyActivity(
  tail: string,
  quietMs: number,
  sawOutput = true,
): { activity: AgentActivity; reason: string } {
  if (!sawOutput || !stripAnsi(tail).trim()) {
    return { activity: "starting", reason: "starting up" };
  }
  const busy = detectBusySignal(tail);
  if (busy) return { activity: "working", reason: busy };
  if (quietMs < WORKING_WINDOW_MS) return { activity: "working", reason: "producing output" };
  const waiting = detectWaitingPrompt(tail);
  if (waiting) return { activity: "waiting", reason: waiting };
  return { activity: "idle", reason: "output settled" };
}

/* ---------------------------------------------------------------------------
 * Stateful tracking.
 * ------------------------------------------------------------------------- */

function trimTail(tail: string): string {
  if (tail.length <= TAIL_LIMIT) return tail;
  return tail.slice(tail.length - TAIL_LIMIT);
}

function clearTimer(key: string): void {
  const timer = timers.get(key);
  if (timer !== undefined) {
    clearTimeout(timer);
    timers.delete(key);
  }
}

function setActivity(key: string, rec: Record, activity: AgentActivity, reason: string): void {
  const now = Date.now();
  if (rec.activity === activity && rec.reason === reason) return;
  const prev: AgentAwareness = { ...rec };
  rec.activity = activity;
  rec.reason = reason;
  rec.updatedAt = now;
  if (activity !== "waiting") rec.notified = false;
  for (const listener of listeners) listener(key, publicRecord(rec), prev);
  if (activity === "waiting") maybeNotifyWaiting(key, rec);
}

function publicRecord(rec: Record): AgentAwareness {
  const { tail: _tail, ...rest } = rec;
  return { ...rest };
}

function scheduleSettle(key: string): void {
  clearTimer(key);
  const timer = setTimeout(() => {
    timers.delete(key);
    settleAwareness(key);
  }, SETTLE_MS);
  // Tests and non-browser environments may run with a fake/absent timer.
  (timer as unknown as { unref?: () => void }).unref?.();
  timers.set(key, timer);
}

/**
 * Re-classify a session after its output has had time to settle. Exported so
 * tests can drive the clock without waiting for real timers.
 */
export function settleAwareness(key: string, now = Date.now()): AgentAwareness | undefined {
  const rec = records.get(key);
  if (!rec || rec.activity === "exited") return rec ? publicRecord(rec) : undefined;
  clearTimer(key);
  const quietMs = now - rec.lastOutputAt;
  const { activity, reason } = classifyActivity(rec.tail, quietMs);
  setActivity(key, rec, activity, reason);
  return publicRecord(rec);
}

/** Record a freshly spawned session with no output yet. */
export function markStarting(key: string, meta?: { mode?: string; label?: string }): void {
  const rec: Record = {
    activity: "starting",
    reason: "starting up",
    lastOutputAt: Date.now(),
    updatedAt: Date.now(),
    mode: meta?.mode,
    label: meta?.label,
    notified: false,
    tail: "",
  };
  records.set(key, rec);
  scheduleSettle(key);
}

/** Observe a chunk of visible output for a session. */
export function observeOutput(
  key: string,
  text: string,
  meta?: { mode?: string; label?: string },
): AgentAwareness | undefined {
  if (!records.has(key)) markStarting(key, meta);
  const rec = records.get(key);
  if (!rec || rec.activity === "exited") return rec ? publicRecord(rec) : undefined;
  if (meta?.mode) rec.mode = meta.mode;
  if (meta?.label) rec.label = meta.label;
  if (!text) return publicRecord(rec);

  rec.tail = trimTail(rec.tail + text);
  rec.lastOutputAt = Date.now();
  // A fresh chunk is a new waiting episode; the notification may fire again
  // once this burst settles on a prompt.
  rec.notified = false;
  setActivity(key, rec, "working", "producing output");
  scheduleSettle(key);
  return publicRecord(rec);
}

/** A shell-integration "command started" marker (OSC 133;C). */
export function markCommandStart(key: string): void {
  const rec = records.get(key);
  if (!rec || rec.activity === "exited") return;
  rec.notified = false;
  rec.lastOutputAt = Date.now();
  setActivity(key, rec, "working", "command running");
  scheduleSettle(key);
}

/** A shell-integration "command finished" marker (OSC 133;D). */
export function markCommandDone(key: string): void {
  const rec = records.get(key);
  if (!rec || rec.activity === "exited") return;
  rec.lastOutputAt = Date.now() - WORKING_WINDOW_MS;
  scheduleSettle(key);
}

/** The PTY exited: keep the final state visible but stop tracking output. */
export function markExited(key: string): void {
  const rec = records.get(key);
  clearTimer(key);
  if (!rec) return;
  rec.notified = true;
  setActivity(key, rec, "exited", "session ended");
}

/** Move awareness when a session is parked/restored under a new status key. */
export function transferAwareness(from: string, to: string): void {
  if (from === to) return;
  const rec = records.get(from);
  if (!rec) return;
  clearTimer(from);
  records.delete(from);
  records.set(to, rec);
  scheduleSettle(to);
}

/** Drop all tracking for a key (panel closed / session killed). */
export function clearAwareness(key: string): void {
  clearTimer(key);
  records.delete(key);
}

/** Test-only reset: clears records/listeners/timers. */
export function resetAwareness(): void {
  for (const key of timers.keys()) clearTimer(key);
  records.clear();
  listeners.clear();
}

/* ---------------------------------------------------------------------------
 * Notifications.
 * ------------------------------------------------------------------------- */

function maybeNotifyWaiting(key: string, rec: Record): void {
  if (rec.notified) return;
  rec.notified = true;
  // Only agents are worth interrupting the user for; a raw shell prompt is
  // not an agent that has "finished thinking".
  if (!rec.mode || !isAgentModeAll(rec.mode, customs())) return;
  // The user is looking at this very session: the tab/sidebar badge is enough.
  if (isWindowFocused() && isPanelActive(key)) return;

  const settings = getSettings();
  const label = rec.label || modeLabelAll(rec.mode, customs());
  const title = `${label} needs input`;
  const body = `${label} is waiting for you: ${rec.reason}.`;
  if (settings.desktopNotifications) {
    invoke("notify_desktop", { title, body }).catch((err) =>
      console.error("notify_desktop failed", err),
    );
  }
  if (settings.ntfyEnabled) {
    invoke("ntfy_send", { title, body }).catch((err) => console.error("ntfy_send failed", err));
  }
}
