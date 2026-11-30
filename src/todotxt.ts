/**
 * Custom todo.txt renderer: a non-terminal panel that reads, displays, and
 * edits a todo.txt file. Each task is an interactive row — click the checkbox
 * to toggle completion, type in the input bar to add a new entry, right-click
 * a task to send it to a coding agent. All changes are written back to the
 * file immediately.
 *
 * Format: http://todotxt.org/
 *   x (A) 2024-01-01 2024-01-02 Call Mom @phone +family
 *   │  │   │         │          │        │       │
 *   │  │   │         │          │        │       └─ project tag
 *   │  │   │         │          │        └──────── context tag
 *   │  │   │         │          └───────────────── description
 *   │  │   │         └──────────────────────────── completion date
 *   │  │   └────────────────────────────────────── creation date (optional)
 *   │  └────────────────────────────────────────── priority (optional, A-Z)
 *   └───────────────────────────────────────────── completion marker
 */

import { invoke } from "@tauri-apps/api/core";
import { awarenessFor, subscribeAwareness } from "./agent-awareness";
import { type ContextMenuItem, showContextMenu } from "./context-menu";
import { sessionModes } from "./modes";
import { assignmentFor, dispatchOpenTasks, dispatchTask, taskAssignments } from "./task-dispatch";
import {
  addTask as addTaskPure,
  highlightTags,
  parseTasks,
  type TodoTask,
  tasksKey,
  toggleTask as toggleTaskPure,
} from "./todotxt-core";

/** Agent modes that can receive a task (exclude the raw shell and this panel). */
function taskAgentModes() {
  return sessionModes().filter((s) => s.mode !== "raw" && s.mode !== "todotxt");
}

/** Live activity glyph for a dispatched task's agent session. */
function assignmentGlyph(panelId: string): string {
  const activity = awarenessFor(panelId)?.activity;
  switch (activity) {
    case "waiting":
      return "✋";
    case "working":
      return "●";
    case "idle":
      return "✓";
    case "starting":
      return "…";
    case "exited":
      return "✕";
    default:
      return "";
  }
}

/** Menu entries that hand one task to an independent agent session. */
function buildSendTaskMenu(taskText: string, onDone: () => void): ContextMenuItem[] {
  return taskAgentModes().map(({ mode, label, icon }) => ({
    label,
    icon,
    run: () => {
      void dispatchTask(taskText, mode)
        .then(onDone)
        .catch((err) => console.error("failed to dispatch task", err));
    },
  }));
}

/** Menu entries that hand every open task to its own agent session. */
function buildDispatchAllMenu(tasks: TodoTask[], onDone: () => void): ContextMenuItem[] {
  return taskAgentModes().map(({ mode, label, icon }) => ({
    label,
    icon,
    run: () => {
      void dispatchOpenTasks(tasks, mode)
        .then(onDone)
        .catch((err) => console.error("failed to dispatch tasks", err));
    },
  }));
}

/**
 * Toggle a task's completion: add/remove the `x ` prefix, set/clear the
 * completion date, and persist the file.
 */
async function toggleTask(tasks: TodoTask[], index: number, filePath: string): Promise<TodoTask[]> {
  toggleTaskPure(tasks, index);
  await writeTasks(tasks, filePath);
  return tasks;
}

/**
 * Add a new task at the end of the list and persist.
 */
async function addTask(tasks: TodoTask[], text: string, filePath: string): Promise<TodoTask[]> {
  addTaskPure(tasks, text);
  await writeTasks(tasks, filePath);
  return tasks;
}

/** Persist the current task list to the todo.txt file (best-effort). */
async function writeTasks(tasks: TodoTask[], filePath: string): Promise<void> {
  const content = `${tasks.map((t2) => t2.raw).join("\n")}\n`;
  await invoke("file_write", { path: filePath, content }).catch((err) =>
    console.error("failed to write todo.txt", err),
  );
}

/**
 * Set up the todo.txt panel inside `element`. Reads `todo.txt` from `cwd`,
 * renders every task as an interactive row, and wires up the input bar.
 */
export async function setupTodoTxtPanel(
  element: HTMLElement,
  cwd: string,
  onFocus: () => void,
): Promise<void> {
  element.classList.add("todotxt-panel");

  const filePath = `${cwd}/todo.txt`;

  // --- read the file ---
  let raw: string;
  try {
    raw = await invoke<string>("file_read", { path: filePath });
  } catch {
    // File doesn't exist yet: start empty.
    raw = "";
  }
  let tasks: TodoTask[] = parseTasks(raw);

  // --- build DOM ---
  const list = document.createElement("div");
  list.className = "todotxt-list";

  const inputRow = document.createElement("div");
  inputRow.className = "todotxt-input-row";
  const inputIcon = document.createElement("span");
  inputIcon.className = "todotxt-input-icon";
  inputIcon.textContent = "+";
  const input = document.createElement("input");
  input.className = "todotxt-input";
  input.type = "text";
  input.placeholder = "Add a task…";
  inputRow.append(inputIcon, input);

  // Toolbar: open-task count + one-click dispatch to independent agents.
  const toolbar = document.createElement("div");
  toolbar.className = "todotxt-toolbar";
  const openCount = document.createElement("span");
  openCount.className = "todotxt-open-count";
  const dispatchBtn = document.createElement("button");
  dispatchBtn.className = "todotxt-dispatch";
  dispatchBtn.type = "button";
  dispatchBtn.textContent = "Dispatch open tasks…";
  dispatchBtn.title = "Send every open task to its own independent agent session";
  dispatchBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    const rect = dispatchBtn.getBoundingClientRect();
    showContextMenu(
      [
        {
          label: "Dispatch open tasks to",
          icon: "↗",
          submenu: buildDispatchAllMenu(tasks, refreshList),
        },
      ],
      rect.left,
      rect.bottom,
    );
  });
  toolbar.append(openCount, dispatchBtn);

  element.append(toolbar, list, inputRow);

  // --- render helpers ---
  function renderTask(task: TodoTask, i: number): HTMLElement {
    const row = document.createElement("div");
    row.className = "todotxt-task";
    if (task.done) row.classList.add("done");

    // Checkbox
    const cb = document.createElement("span");
    cb.className = "todotxt-checkbox";
    cb.textContent = task.done ? "☑" : "☐";
    cb.addEventListener("click", async (e) => {
      e.stopPropagation();
      tasks = await toggleTask(tasks, i, filePath);
      refreshList();
    });

    // Priority badge
    const prio = document.createElement("span");
    prio.className = "todotxt-priority";
    prio.textContent = task.priority ? `(${task.priority})` : "";

    // Text
    const desc = document.createElement("span");
    desc.className = "todotxt-desc";
    desc.textContent = task.text || task.raw;

    // Highlight @contexts and +projects. highlightTags() escapes the task
    // text before inserting spans, so markup in a task line stays inert.
    if (task.text) desc.innerHTML = highlightTags(task.text);

    // Dates
    const dates = document.createElement("span");
    dates.className = "todotxt-dates";
    const dateParts: string[] = [];
    if (task.created) dateParts.push(task.created);
    if (task.completed) dateParts.push(`→ ${task.completed}`);
    dates.textContent = dateParts.join(" ");

    row.append(cb, prio, desc, dates);

    // Which independent agent session owns this task (if dispatched).
    const taskText = task.text || task.raw;
    const assigned = assignmentFor(taskText);
    if (assigned) {
      const aw = awarenessFor(assigned.panelId);
      const badge = document.createElement("span");
      badge.className = `todotxt-assigned${aw ? ` ${aw.activity}` : ""}`;
      const glyph = assignmentGlyph(assigned.panelId);
      badge.textContent = `→ ${assigned.label}${glyph ? ` ${glyph}` : ""}`;
      badge.title = aw
        ? `${assigned.label}: ${aw.activity} — ${aw.reason}`
        : `Dispatched to ${assigned.label} in pane ${assigned.panelId}`;
      row.appendChild(badge);
    }

    // Right-click → send task to agent
    row.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      // The task text to send omits the priority prefix to avoid confusing
      // the agent with todo.txt markup.
      const sendText = task.text || task.raw.replace(/^x\s+/, "").replace(/^\([A-Z]\)\s+/, "");
      const menu: ContextMenuItem[] = [
        {
          label: "Send task to agent",
          icon: "↗",
          submenu: buildSendTaskMenu(sendText, refreshList),
        },
        {
          label: "Dispatch all open tasks to agent",
          icon: "⇉",
          submenu: buildDispatchAllMenu(tasks, refreshList),
        },
      ];
      showContextMenu(menu, e.clientX, e.clientY);
    });

    return row;
  }

  function refreshList(): void {
    list.replaceChildren();
    const open = tasks.filter((t) => !t.done).length;
    openCount.textContent =
      tasks.length === 0 ? "no tasks" : `${open} open · ${tasks.length - open} done`;
    dispatchBtn.disabled = open === 0;
    if (tasks.length === 0) {
      const empty = document.createElement("div");
      empty.className = "todotxt-empty";
      empty.textContent = "No tasks yet — add one below";
      list.appendChild(empty);
      return;
    }
    for (let i = 0; i < tasks.length; i++) {
      list.appendChild(renderTask(tasks[i], i));
    }
  }

  refreshList();

  // --- input handling ---
  input.addEventListener("keydown", async (e) => {
    if (e.key === "Enter" && input.value.trim()) {
      e.preventDefault();
      const text = input.value;
      input.value = "";
      tasks = await addTask(tasks, text, filePath);
      refreshList();
    }
  });

  // Focus the input when the panel is activated.
  element.addEventListener("click", () => {
    onFocus();
    input.focus();
  });

  // Initial focus
  setTimeout(() => input.focus(), 50);

  // --- poll for external edits ---
  // Other processes (a coding agent ticking off its task, an editor, a git
  // checkout…) may rewrite todo.txt behind this panel's back. Re-read the
  // file every 30s and refresh the list when the on-disk content diverges
  // from what's shown. Local edits already write the file immediately, so a
  // poll that reads back identical content is a no-op — no flicker, and the
  // input bar (which lives outside the list) keeps focus while typing.
  const POLL_MS = 30_000;

  async function pollForUpdates(): Promise<void> {
    // Panel closed (dockview removed the element): stop polling.
    if (!element.isConnected) {
      clearInterval(pollTimer);
      return;
    }
    let raw: string;
    try {
      raw = await invoke<string>("file_read", { path: filePath });
    } catch {
      // Unreadable (transient error or file deleted): keep showing the
      // current list rather than wiping it on a spurious failure.
      return;
    }
    const fresh = parseTasks(raw);
    if (tasksKey(fresh) === tasksKey(tasks)) return;
    tasks = fresh;
    refreshList();
  }

  const pollTimer = window.setInterval(pollForUpdates, POLL_MS);

  // Review board: keep assigned-task badges in sync with live agent activity
  // (working / waiting for input / idle). Unsubscribe when the panel goes away.
  const unsubAwareness = subscribeAwareness((key) => {
    if (!element.isConnected) {
      unsubAwareness();
      return;
    }
    if (taskAssignments().some((a) => a.panelId === key)) refreshList();
  });
}
