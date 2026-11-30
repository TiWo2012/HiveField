/**
 * Backend event wiring: PTY output/exit events, plus the tab activity
 * indicator and agent-done notification bookkeeping they drive.
 */

import { listen } from "@tauri-apps/api/event";
import type { Terminal } from "@xterm/xterm";
import {
  clearAwareness,
  markCommandDone,
  markCommandStart,
  markExited,
  observeOutput,
  subscribeAwareness,
} from "./agent-awareness";
import { isAgentModeAll, modeLabelAll } from "./agents";
import { blocksFor } from "./blocks";
import { analyzeOutput, splitShellIntegration } from "./input-line";
import { customs } from "./modes";
import { ackOutput } from "./output-acks";
import {
  discardSession,
  isDiscardedSession,
  isPanelActive,
  panelStatus,
  parkedKeyFor,
  parkedSessions,
  pendingOutputs,
  refreshSidebarRunning,
  scheduleWorkspaceRefresh,
  sessions,
} from "./state";
import { writeToTerminal } from "./terminal";
import {
  armIdle,
  armNotify,
  clearIdle,
  clearNotify,
  INDICATOR_ACTIVITY,
  INDICATOR_DONE,
  INDICATOR_WAITING,
  notifyAgentDone,
  setIndicator,
} from "./titles";

/** One session's chunk inside a `pty://output` frame batch. */
export interface OutputChunk {
  sessionId: number;
  data: string;
  /** Cumulative bytes the backend has sent this session through this chunk. */
  sent: number;
}

/** Payload of a `pty://output` event: one frame for every streaming pane. */
export interface OutputBatchPayload {
  outputs: OutputChunk[];
}

/**
 * Write a chunk's text and boundary markers in their original order. Each
 * text segment waits for xterm's parse callback before the next marker is
 * recorded, so command-block anchors line up with what is actually on screen.
 * The chunk is acked once every segment (and therefore the whole write) has
 * been parsed, keeping the backend's flow control exact.
 */
function writeChunkWithBlocks(
  terminal: Terminal,
  data: string,
  sessionId: number,
  sent: number,
): void {
  const segments = splitShellIntegration(data);
  const tracker = blocksFor(terminal);
  let index = 0;
  const next = () => {
    while (index < segments.length) {
      const segment = segments[index];
      index++;
      if (segment.kind === "marker") {
        tracker.handleMarker(segment.marker);
        continue;
      }
      if (segment.text) {
        writeToTerminal(terminal, segment.text, next);
        return;
      }
    }
    ackOutput(sessionId, sent);
  };
  next();
}

/**
 * Handle one session's output chunk: track shell-integration markers for the
 * tab indicators, write the visible text to xterm, and ack the chunk once it
 * has been parsed (releasing the backend's flow control for this session).
 */
export function handleOutputChunk(chunk: OutputChunk): void {
  const { sessionId, data, sent } = chunk;
  // Output for a session that was already torn down: drop it (but tell the
  // backend, in case the session still exists there) instead of buffering it
  // forever.
  if (isDiscardedSession(sessionId)) {
    ackOutput(sessionId, sent);
    return;
  }

  const entry = sessions.get(sessionId);
  if (entry) {
    // Shell-integration markers drive the tab completion indicator and the
    // command-block tracker. Text is written in order, between markers, so a
    // marker's buffer line is recorded only after xterm parsed what precedes
    // it (a marker's line would otherwise be one chunk stale).
    const { markers, text } = analyzeOutput(data);
    writeChunkWithBlocks(entry.terminal, data, sessionId, sent);
    // Parked (background-workspace) sessions keep a status under a unique
    // `parked:<id>` key so they can never collide with a live panel that
    // happens to reuse the same panel id.
    const statusKey = parkedSessions.has(sessionId)
      ? parkedKeyFor(sessionId)
      : entry.panel && panelStatus.has(entry.panel.id)
        ? entry.panel.id
        : undefined;
    if (statusKey) {
      // Awareness observes the same visible text/markers as the indicator
      // bookkeeping, so the sidebar/status bar can say *why* a session needs
      // attention instead of only "quiet for a while".
      if (markers.includes("C")) markCommandStart(statusKey);
      if (markers.includes("D")) markCommandDone(statusKey);
      if (text.length > 0) {
        observeOutput(statusKey, text, {
          mode: entry.mode,
          label: modeLabelAll(entry.mode, customs()),
        });
      }
      // Agent-done notifications run for every session (active or not): a
      // completion signal (OSC 133;D or a quiet window after output)
      // reports "done"; notifyAgentDone decides whether the user is
      // actually watching and skips if so.
      const st = panelStatus.get(statusKey);
      if (st && isAgentModeAll(entry.mode, customs())) {
        if (markers.includes("D")) {
          clearNotify(statusKey);
          notifyAgentDone(statusKey, entry);
        } else if (markers.includes("C") || text.length > 0) {
          // New command started / visible output: a fresh completion
          // episode, so the next "done" may notify again.
          st.notified = false;
          if (text.length > 0) armNotify(statusKey, entry);
        }
      }
      // The tab activity/completion indicator only applies to background
      // tabs; the active one is already in view. Parked sessions are never
      // active.
      if (!isPanelActive(entry.panel?.id ?? "")) {
        if (markers.includes("D")) {
          // Command finished (OSC 133;D): mark the tab done immediately.
          clearIdle(statusKey);
          setIndicator(statusKey, INDICATOR_DONE);
        } else if (markers.includes("C")) {
          // Command started: nothing to show yet.
        } else if (text.length > 0) {
          // Visible output in a background tab: activity, then "done" once
          // the tab stays quiet.
          setIndicator(statusKey, INDICATOR_ACTIVITY);
          armIdle(statusKey);
        }
      }
    }
    return;
  }
  // Analyze the output before buffering, same as the live-session path
  // above, so shell-integration markers (OSC 133) don't leak into xterm.js
  // when the pending chunks are replayed. The markers themselves are lost
  // for tab indicators — an acceptable trade-off for a rare edge case.
  const { text } = analyzeOutput(data);
  if (text) {
    const buf = pendingOutputs.get(sessionId) ?? [];
    buf.push({ text, sent });
    pendingOutputs.set(sessionId, buf);
  } else {
    ackOutput(sessionId, sent);
  }
}

export async function registerGlobalListeners() {
  // Awareness transitions drive the background-tab indicator: a settled
  // prompt shows "?" and resumed output shows the activity dot. The idle
  // timer remains a fallback for sessions awareness has not classified.
  subscribeAwareness((key, next) => {
    if (isPanelActive(key)) return;
    if (next.activity === "waiting") {
      clearIdle(key);
      setIndicator(key, INDICATOR_WAITING);
    } else if (next.activity === "working") {
      setIndicator(key, INDICATOR_ACTIVITY);
      armIdle(key);
    }
  });

  await listen<OutputBatchPayload>("pty://output", (event) => {
    for (const chunk of event.payload.outputs) handleOutputChunk(chunk);
  });

  await listen<{ sessionId: number; code: number }>("pty://exit", (event) => {
    const { sessionId, code } = event.payload;
    discardSession(sessionId);
    pendingOutputs.delete(sessionId);
    const entry = sessions.get(sessionId);
    if (entry) {
      if (parkedSessions.has(sessionId)) {
        // The session finished while its workspace was hidden: no panel
        // removal will come to clean it up, so do it here. (The "[process
        // exited]" note would only land in an off-screen terminal.)
        parkedSessions.delete(sessionId);
        sessions.delete(sessionId);
        entry.terminal.dispose();
        const parkedKey = parkedKeyFor(sessionId);
        clearIdle(parkedKey);
        clearNotify(parkedKey);
        clearAwareness(parkedKey);
        panelStatus.delete(parkedKey);
        refreshSidebarRunning();
        scheduleWorkspaceRefresh();
        return;
      }
      if (entry.panel) markExited(entry.panel.id);
      writeToTerminal(entry.terminal, `\r\n[process exited with code ${code}]\r\n`);
    }
  });
}
