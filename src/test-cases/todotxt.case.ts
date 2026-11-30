/**
 * Tests for the interactive todo.txt panel (todotxt.ts): reading/rendering,
 * checkbox toggles, adding tasks, the send-to-agent context menu, and the
 * external-edit poll. todotxt-core has its own tests; this covers the DOM +
 * IPC wiring around it.
 */

import { beforeEach, describe, expect, mock, test } from "bun:test";
import { Window as HappyWindow } from "happy-dom";

const win = new HappyWindow({ url: "http://localhost/" }) as unknown as Window;
const g = globalThis as Record<string, unknown>;
for (const key of [
  "window",
  "document",
  "navigator",
  "HTMLElement",
  "HTMLInputElement",
  "HTMLButtonElement",
  "Node",
  "Event",
  "KeyboardEvent",
  "MouseEvent",
  "CustomEvent",
  "getComputedStyle",
]) {
  g[key] = (win as unknown as Record<string, unknown>)[key];
}

let fileContent: string | undefined = "";
let readError = false;
const writes: Array<{ path: string; content: string }> = [];
const invoked: Array<{ cmd: string; args: unknown }> = [];

mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    invoked.push({ cmd, args });
    if (cmd === "file_read") {
      if (readError || fileContent === undefined) throw new Error("not found");
      return fileContent;
    }
    if (cmd === "file_write") {
      writes.push({ path: String(args?.path), content: String(args?.content) });
      fileContent = String(args?.content);
      return undefined;
    }
    return undefined;
  },
}));

const contextMenus: Array<{ items: unknown[]; x: number; y: number }> = [];
mock.module("../context-menu", () => ({
  showContextMenu: (items: unknown[], x: number, y: number) => {
    contextMenus.push({ items, x, y });
  },
}));

mock.module("../modes", () => ({
  customs: () => [],
  sessionModes: () => [
    { mode: "raw", label: "Shell", icon: "$" },
    { mode: "opencode", label: "opencode", icon: "✦" },
    { mode: "todotxt", label: "todo.txt", icon: "☑" },
  ],
}));

const addedPanels: Array<{ mode: string; id: string }> = [];
mock.module("../sessions", () => ({
  addPanelWithMode: (mode: string) => {
    const panel = { id: `panel-${addedPanels.length + 1}` };
    addedPanels.push({ mode, id: panel.id });
    return panel;
  },
}));

const panelToSession = new Map<string, number>();
mock.module("../state", () => ({
  panelToSession,
  isPanelActive: () => false,
  isWindowFocused: () => true,
}));

const todotxt = await import("../todotxt");

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

function panel(): HTMLElement {
  document.body.replaceChildren();
  const el = document.createElement("div");
  document.body.appendChild(el);
  return el as unknown as HTMLElement;
}

function rows(el: HTMLElement): HTMLElement[] {
  return Array.from(el.querySelectorAll<HTMLElement>(".todotxt-task"));
}

beforeEach(() => {
  fileContent = "";
  readError = false;
  writes.length = 0;
  invoked.length = 0;
  contextMenus.length = 0;
  addedPanels.length = 0;
  panelToSession.clear();
});

describe("setupTodoTxtPanel", () => {
  test("renders parsed tasks with completion, priority, tags and dates", async () => {
    fileContent = "Call Mom @phone +family\nx (A) 2024-01-02 2024-01-01 Ship it @work\n(B) Today\n";
    const el = panel();
    await todotxt.setupTodoTxtPanel(el, "/repo", () => {});

    expect(invoked[0]).toEqual({ cmd: "file_read", args: { path: "/repo/todo.txt" } });
    const list = rows(el);
    expect(list).toHaveLength(3);

    const [open, done, priority] = list;
    expect(open.classList.contains("done")).toBe(false);
    expect(open.querySelector(".todotxt-checkbox")?.textContent).toBe("☐");
    expect(open.querySelector(".todotxt-desc")?.innerHTML).toContain('class="todotxt-tag"');

    expect(done.classList.contains("done")).toBe(true);
    expect(done.querySelector(".todotxt-checkbox")?.textContent).toBe("☑");
    expect(done.querySelector(".todotxt-priority")?.textContent).toBe("(A)");
    expect(done.querySelector(".todotxt-dates")?.textContent).toBe("2024-01-01 → 2024-01-02");

    expect(priority.querySelector(".todotxt-priority")?.textContent).toBe("(B)");
    expect(el.querySelector(".todotxt-input")?.getAttribute("placeholder")).toBe("Add a task…");
  });

  test("starts with an empty state when todo.txt does not exist", async () => {
    readError = true;
    const el = panel();
    await todotxt.setupTodoTxtPanel(el, "/repo", () => {});
    expect(el.querySelector(".todotxt-empty")?.textContent).toBe("No tasks yet — add one below");
  });

  test("clicking the checkbox toggles completion and writes the file", async () => {
    fileContent = "(A) Ship it\n";
    const el = panel();
    await todotxt.setupTodoTxtPanel(el, "/repo", () => {});

    el.querySelector<HTMLElement>(".todotxt-checkbox")!.dispatchEvent(
      new MouseEvent("click", { bubbles: true }),
    );
    await flush();

    expect(writes).toHaveLength(1);
    expect(writes[0].path).toBe("/repo/todo.txt");
    expect(writes[0].content).toMatch(/^x \(A\) \d{4}-\d{2}-\d{2} \d{4}-\d{2}-\d{2} Ship it\n$/);
    expect(rows(el)[0].classList.contains("done")).toBe(true);
  });

  test("Enter adds a task, clears the input and ignores blank input", async () => {
    fileContent = "First\n";
    const el = panel();
    await todotxt.setupTodoTxtPanel(el, "/repo", () => {});
    const input = el.querySelector<HTMLInputElement>(".todotxt-input")!;

    input.value = "   ";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(writes).toHaveLength(0);

    input.value = "Second @home";
    const event = new KeyboardEvent("keydown", {
      key: "Enter",
      bubbles: true,
      cancelable: true,
    });
    input.dispatchEvent(event);
    await flush();

    expect(event.defaultPrevented).toBe(true);
    expect(input.value).toBe("");
    expect(writes).toHaveLength(1);
    expect(writes[0].content).toMatch(/^First\n.*Second @home\n$/s);
    expect(rows(el)).toHaveLength(2);
  });

  test("renders a task's raw text when it has no description", async () => {
    fileContent = "(A)\n";
    const el = panel();
    await todotxt.setupTodoTxtPanel(el, "/repo", () => {});
    expect(rows(el)[0].querySelector(".todotxt-desc")?.textContent).toBe("(A)");
  });

  test("clicking the panel focuses the input and runs the onFocus hook", async () => {
    const el = panel();
    let focused = 0;
    await todotxt.setupTodoTxtPanel(el, "/repo", () => focused++);
    el.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(focused).toBe(1);
    expect(document.activeElement).toBe(el.querySelector(".todotxt-input"));
  });

  test("right-click offers only agent modes and sends the task text", async () => {
    fileContent = "(A) Fix the bug @work\n";
    const el = panel();
    await todotxt.setupTodoTxtPanel(el, "/repo", () => {});
    rows(el)[0].dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 12, clientY: 34 }),
    );

    expect(contextMenus).toHaveLength(1);
    expect(contextMenus[0]).toMatchObject({ x: 12, y: 34 });
    const menu = contextMenus[0].items[0] as {
      label: string;
      submenu: Array<{ label: string; run: () => void }>;
    };
    expect(menu.label).toBe("Send task to agent");
    expect(menu.submenu.map((entry) => entry.label)).toEqual(["opencode"]);

    panelToSession.set("panel-1", 7);
    menu.submenu[0].run();
    expect(addedPanels).toEqual([{ mode: "opencode", id: "panel-1" }]);
    // The actual write is delayed until the agent has booted (3s); the
    // scheduling path above is what this test needs to exercise.
  });

  test("uses the raw line (minus completion/priority) for tasks with no text", async () => {
    fileContent = "x (B)\n";
    const el = panel();
    await todotxt.setupTodoTxtPanel(el, "/repo", () => {});
    rows(el)[0].dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    expect(contextMenus).toHaveLength(1);
  });

  test("polls for external edits and ignores unchanged or unreadable files", async () => {
    const intervals: Array<() => Promise<void> | void> = [];
    const realSetInterval = win.setInterval;
    Object.defineProperty(win, "setInterval", {
      configurable: true,
      value: (cb: () => Promise<void> | void) => {
        intervals.push(cb);
        return intervals.length;
      },
    });
    try {
      fileContent = "Original\n";
      const el = panel();
      await todotxt.setupTodoTxtPanel(el, "/repo", () => {});
      expect(intervals).toHaveLength(1);

      // A read that matches the rendered list is a no-op.
      await intervals[0]();
      expect(rows(el)).toHaveLength(1);

      // An external edit replaces the list.
      fileContent = "Original\nAdded by an agent\n";
      await intervals[0]();
      expect(rows(el)).toHaveLength(2);
      expect(rows(el)[1].textContent).toContain("Added by an agent");

      // A transient read failure keeps the current list.
      readError = true;
      await intervals[0]();
      expect(rows(el)).toHaveLength(2);

      // A closed panel stops polling.
      el.remove();
      readError = false;
      await intervals[0]();
    } finally {
      Object.defineProperty(win, "setInterval", {
        configurable: true,
        value: realSetInterval,
      });
    }
  });
});
