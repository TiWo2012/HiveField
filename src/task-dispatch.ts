/**
 * Task distribution: send todo.txt tasks to independent agent sessions.
 *
 * The todo.txt panel already had a right-click "send this task to an agent"
 * path. This module turns that into a first-class dispatcher:
 *
 *  - one task → one fresh agent session (with its own worktree, via the
 *    normal `addPanelWithMode` path unless a profile opts out);
 *  - the task text is typed into the agent once it has booted;
 *  - assignments are remembered so the todo.txt panel can badge "→ agent"
 *    and a review/management view can tell which task is in whose hands.
 *
 * Dispatching deliberately does not tick tasks off. The agent (or a human)
 * still owns completion, and the todo.txt panel's external-edit poller picks
 * up whatever the agent writes back.
 */

import { invoke } from "@tauri-apps/api/core";
import type { IDockviewPanel } from "dockview";
import { agentForModeAll, modeLabelAll } from "./agents";
import { addPanelWithMode } from "./sessions";
import { getSettings } from "./settings";
import { panelToSession } from "./state";
import { parseTasks, type TodoTask } from "./todotxt-core";

/** How long to let an agent boot before typing the task into its prompt. */
export const AGENT_BOOT_MS = 3000;

/** One task handed to an agent session. */
export interface TaskAssignment {
  /** Normalized task text used as the assignment key. */
  key: string;
  /** Original task line (for display). */
  task: string;
  mode: string;
  label: string;
  panelId: string;
  sessionId?: number;
  /** Epoch ms when dispatched. */
  at: number;
}

const assignments = new Map<string, TaskAssignment>();

/** Stable key for a task line (ignores surrounding whitespace). */
export function taskKey(text: string): string {
  return text.trim().replace(/\s+/g, " ");
}

/** The current agent assignment for a task, if any. */
export function assignmentFor(text: string): TaskAssignment | undefined {
  return assignments.get(taskKey(text));
}

/** Snapshot of every dispatch (newest first). */
export function taskAssignments(): TaskAssignment[] {
  return [...assignments.values()].sort((a, b) => b.at - a.at);
}

/** Clear assignments (tests / a new todo.txt panel). */
export function resetTaskAssignments(): void {
  assignments.clear();
}

/**
 * Wait until a panel's PTY is registered and the agent has had time to boot,
 * then submit `text` as a prompt. Resolves with the session id, or undefined
 * when the panel/session disappeared first.
 */
function submitWhenReady(panel: IDockviewPanel, text: string): Promise<number | undefined> {
  return new Promise((resolve) => {
    let attempts = 0;
    const wait = () => {
      const sessionId = panelToSession.get(panel.id);
      if (sessionId === undefined) {
        if (++attempts < 80) {
          setTimeout(wait, 50);
          return;
        }
        resolve(undefined);
        return;
      }
      setTimeout(() => {
        // \r, not \n: TUI agents run stdin in raw mode where Enter is CR.
        invoke("pty_write", { sessionId, data: `${text}\r` }).catch((err) =>
          console.error("failed to write task to agent session", err),
        );
        resolve(sessionId);
      }, AGENT_BOOT_MS);
    };
    wait();
  });
}

/**
 * Dispatch one task to an independent session of `mode`. Returns the
 * assignment (which also records it for badges/review views).
 */
export async function dispatchTask(
  task: string,
  mode: string,
  options?: { cwd?: string; title?: string },
): Promise<TaskAssignment> {
  const text = task.trim();
  if (!text) throw new Error("cannot dispatch an empty task");
  const agent = agentForModeAll(mode, getSettings().customAgents);
  if (!agent || mode === "todotxt") {
    throw new Error(`mode '${mode}' cannot receive a task`);
  }

  const panel = addPanelWithMode(mode, undefined, options?.cwd, options?.title);
  const label = modeLabelAll(mode, getSettings().customAgents);
  const assignment: TaskAssignment = {
    key: taskKey(text),
    task: text,
    mode,
    label,
    panelId: panel.id,
    at: Date.now(),
  };
  assignments.set(assignment.key, assignment);
  const sessionId = await submitWhenReady(panel, text);
  if (sessionId !== undefined) assignment.sessionId = sessionId;
  return assignment;
}

/**
 * Dispatch every open (not done) task to its own independent agent session.
 * Tasks that already have a live assignment are skipped unless
 * `includeAssigned` is set.
 */
export async function dispatchOpenTasks(
  tasks: readonly TodoTask[],
  mode: string,
  options?: { includeAssigned?: boolean; cwd?: string },
): Promise<TaskAssignment[]> {
  const pending: Array<Promise<TaskAssignment>> = [];
  for (const task of tasks) {
    if (task.done) continue;
    const text = task.text || task.raw;
    if (!text.trim()) continue;
    if (!options?.includeAssigned && assignmentFor(text)) continue;
    pending.push(dispatchTask(text, mode, { cwd: options?.cwd }));
  }
  // Dispatch in parallel: each task owns a separate pane/session, so there is
  // no reason to wait for one agent's boot before starting the next.
  return Promise.all(pending);
}

/** Read `<cwd>/todo.txt` and dispatch its open tasks. */
export async function dispatchTasksFromFile(
  cwd: string,
  mode: string,
  options?: { includeAssigned?: boolean; texts?: readonly string[] },
): Promise<TaskAssignment[]> {
  const raw = await invoke<string>("file_read", { path: `${cwd}/todo.txt` });
  const tasks = parseTasks(raw);
  if (options?.texts && options.texts.length > 0) {
    const wanted = new Set(options.texts.map(taskKey));
    return dispatchOpenTasks(
      tasks.filter((t) => wanted.has(taskKey(t.text || t.raw))),
      mode,
      { includeAssigned: options.includeAssigned, cwd },
    );
  }
  return dispatchOpenTasks(tasks, mode, {
    includeAssigned: options?.includeAssigned,
    cwd,
  });
}
