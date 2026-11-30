/**
 * Tests for the sidebar (sidebar.ts): drag sources, the live Running list
 * (live + background sessions), workspace strip/info rendering, and the
 * workspace switching/rename wiring.
 */

import { beforeEach, describe, expect, mock, test } from "bun:test";
import { Window as HappyWindow } from "happy-dom";

const win = new HappyWindow({ url: "http://localhost/" }) as unknown as Window;
const g = globalThis as Record<string, unknown>;
for (const key of [
  "window",
  "document",
  "navigator",
  "localStorage",
  "HTMLElement",
  "HTMLInputElement",
  "HTMLButtonElement",
  "Node",
  "Event",
  "KeyboardEvent",
  "MouseEvent",
  "CustomEvent",
  "DragEvent",
  "DataTransfer",
  "getComputedStyle",
]) {
  g[key] = (win as unknown as Record<string, unknown>)[key];
}
g.requestAnimationFrame = (cb: (t: number) => void) => {
  cb(0);
  return 0;
};

const invoked: Array<{ cmd: string; args: unknown }> = [];
mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: unknown) => {
    invoked.push({ cmd, args });
    if (cmd === "workspace_cwd") return "/home/me/project";
    if (cmd === "git_worktrees") {
      return {
        root: "/home/me/project",
        worktrees: [
          { branch: "dev", current: true },
          { branch: "feature", current: false },
        ],
      };
    }
    return undefined;
  },
}));

const sessionCalls = {
  addPanelWithMode: [] as unknown[][],
  killParkedSession: [] as number[],
};
mock.module("../sessions", () => ({
  addPanelWithMode: (...args: unknown[]) => {
    sessionCalls.addPanelWithMode.push(args);
    return { id: "new" };
  },
  killParkedSession: (sessionId: number) => {
    sessionCalls.killParkedSession.push(sessionId);
  },
  openSessionAtPoint: () => {},
  shortLabel: (cwd: string) => cwd.split(/[\\/]/).filter(Boolean).pop() ?? cwd,
}));

const workspaceCalls = {
  switchWorkspace: [] as number[],
  renameWorkspace: [] as Array<[number, string]>,
};
let currentSlot = 1;
let restored = false;
let slots: Array<{ slot: number; name?: string; hasLayout: boolean }> = [];
mock.module("../workspace", () => ({
  getCurrentSlot: () => currentSlot,
  getWorkspaceSlots: () => slots,
  getWorkspaceCwd: () => "/home/me/project",
  switchWorkspace: async (_api: unknown, slot: number) => {
    workspaceCalls.switchWorkspace.push(slot);
    currentSlot = slot;
    return restored;
  },
  renameWorkspace: async (slot: number, name: string) => {
    workspaceCalls.renameWorkspace.push([slot, name]);
  },
}));

const settingsUiCalls = { toggled: 0 };
mock.module("../settings-ui", () => ({
  toggleSettings: () => {
    settingsUiCalls.toggled++;
  },
  openSettings: () => {},
}));

const promptAnswers: Array<string | null> = [];
const promptCalls: unknown[] = [];
mock.module("../modal", () => ({
  openPromptModal: async (opts: unknown) => {
    promptCalls.push(opts);
    return promptAnswers.shift() ?? null;
  },
}));

mock.module("../terminal", () => ({
  syncTerminalCursorFocus: () => {},
}));

const sidebar = await import("../sidebar");
const state = await import("../state");
const settings = await import("../settings");

function makePanel(id: string, title: string, mode = "codex") {
  let active = false;
  let closed = 0;
  return {
    id,
    title,
    api: {
      getParameters: () => ({ mode }),
      setActive: () => {
        active = true;
      },
      close: () => {
        closed++;
      },
    },
    get active() {
      return active;
    },
    get closed() {
      return closed;
    },
  };
}

let panelA: ReturnType<typeof makePanel>;
let panelB: ReturnType<typeof makePanel>;
let activePanel: ReturnType<typeof makePanel> | undefined;

function setupSidebarDom(): HTMLElement {
  document.body.replaceChildren();
  const el = document.createElement("div");
  el.id = "sidebar";
  document.body.appendChild(el);
  return el as unknown as HTMLElement;
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(async () => {
  await settings.updateSettings({ ...settings.DEFAULT_SETTINGS });
  sessionCalls.addPanelWithMode = [];
  sessionCalls.killParkedSession = [];
  workspaceCalls.switchWorkspace = [];
  workspaceCalls.renameWorkspace = [];
  currentSlot = 1;
  restored = false;
  slots = Array.from({ length: 5 }, (_, i) => ({
    slot: i + 1,
    name: i === 1 ? "docs" : undefined,
    hasLayout: i === 2,
  }));
  settingsUiCalls.toggled = 0;
  promptAnswers.length = 0;
  promptCalls.length = 0;
  state.sessions.clear();
  state.parkedSessions.clear();
  state.panelStatus.clear();
  state.panelToSession.clear();
  panelA = makePanel("panel-a", "build");
  panelB = makePanel("panel-b", "● tests");
  activePanel = panelA;
  state.setApi({
    get panels() {
      return [panelA, panelB];
    },
    get activePanel() {
      return activePanel;
    },
  } as never);
  setupSidebarDom();
});

describe("buildSidebar", () => {
  test("builds drag sources for every visible mode plus the raw shell", () => {
    sidebar.buildSidebar();
    expect(document.querySelector(".sidebar-title")?.textContent).toBe("New session");
    const items = Array.from(document.querySelectorAll<HTMLElement>(".drag-item"));
    expect(items.map((i) => i.dataset.mode)).toEqual(
      settings.getSettings().visibleAgents.concat("raw"),
    );
    expect(items[0].textContent).toContain("✦");
    expect(items.at(-1)?.textContent).toContain("raw term");
    expect(items[0].draggable).toBe(true);
  });

  test("renders an empty Running list and the workspace strip", () => {
    state.setApi({ panels: [], activePanel: undefined } as never);
    sidebar.buildSidebar();
    sidebar.refreshSidebarRunning();
    expect(document.querySelector(".sidebar-empty")?.textContent).toContain("No sessions");
    const slotRows = Array.from(document.querySelectorAll<HTMLElement>(".workspace-slot"));
    expect(slotRows.map((r) => r.querySelector(".workspace-slot-num")?.textContent)).toEqual([
      "1",
      "2",
      "3",
      "4",
      "5",
    ]);
    expect(slotRows[0].classList.contains("active")).toBe(true);
    expect(slotRows[1].querySelector(".workspace-slot-label")?.textContent).toBe("docs");
    expect(slotRows[2].querySelector(".workspace-slot-dot")?.classList.contains("filled")).toBe(
      true,
    );
  });

  test("an unchanged workspace strip is not rebuilt on layout churn", () => {
    sidebar.buildSidebar();
    const before = Array.from(document.querySelectorAll<HTMLElement>(".workspace-slot"));
    sidebar.renderWorkspaceStrip();
    sidebar.renderWorkspaceStrip();
    const after = Array.from(document.querySelectorAll<HTMLElement>(".workspace-slot"));
    expect(after).toHaveLength(before.length);
    expect(after[0]).toBe(before[0]);
  });

  test("shows shortcut hints and opens settings from the gear", () => {
    sidebar.buildSidebar();
    const kbds = Array.from(document.querySelectorAll(".sidebar-shortcuts kbd")).map(
      (k) => k.textContent,
    );
    expect(kbds).toContain(settings.getSettings().keybinds.newTab);
    document
      .querySelector<HTMLButtonElement>(".sidebar-settings")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(settingsUiCalls.toggled).toBe(1);
  });

  test("a drag source advertises the session payload under both MIME types", () => {
    sidebar.buildSidebar();
    const item = document.querySelector<HTMLElement>('.drag-item[data-mode="codex"]')!;
    const data: Record<string, string> = {};
    const dt = {
      setData: (type: string, value: string) => {
        data[type] = value;
      },
      setDragImage: () => {},
      effectAllowed: "",
    };
    item.dispatchEvent(
      new Event("dragstart", { bubbles: true, cancelable: true }) as unknown as Event,
    );
    // happy-dom's generic Event has no dataTransfer; dispatch a custom one.
    const dragEvent = new Event("dragstart", { bubbles: true, cancelable: true });
    Object.defineProperty(dragEvent, "dataTransfer", { value: dt });
    item.dispatchEvent(dragEvent);
    expect(JSON.parse(data["application/x-hivefield-session"])).toEqual({ mode: "codex" });
    expect(data["text/plain"]).toBe(data["application/x-hivefield-session"]);
    expect(dt.effectAllowed).toBe("copy");
  });

  test("hidden agents disappear when the visible-agent setting changes", async () => {
    sidebar.buildSidebar();
    sidebar.syncSidebarSourcesToSettings();
    await settings.updateSettings({
      visibleAgents: settings.getSettings().visibleAgents.filter((id) => id !== "codex"),
    });
    const modes = Array.from(document.querySelectorAll<HTMLElement>(".drag-item")).map(
      (i) => i.dataset.mode,
    );
    expect(modes).not.toContain("codex");
    expect(modes).toContain("raw");
  });
});

describe("Running list", () => {
  test("lists live sessions newest first with mode icon, title and cwd", () => {
    panelB = makePanel("panel-b", "● tests", "raw");
    state.panelToSession.set("panel-a", 1);
    state.panelToSession.set("panel-b", 2);
    state.sessions.set(1, {
      mode: "codex",
      cwd: "/home/me/project",
      terminal: { focus: () => {} },
    } as never);
    state.sessions.set(2, { mode: "raw", terminal: { focus: () => {} } } as never);
    state.panelStatus.set("panel-a", {
      baseTitle: "build",
      indicator: "",
      userTitle: false,
      preRenameTitle: undefined,
      notified: false,
    });
    sidebar.buildSidebar();
    sidebar.refreshSidebarRunning();

    const rows = Array.from(document.querySelectorAll<HTMLElement>(".sidebar-session"));
    expect(rows).toHaveLength(2);
    // Newest (panel-b) first.
    expect(rows[0].querySelector(".sidebar-session-title")?.textContent).toBe("tests");
    expect(rows[0].dataset.mode).toBe("raw");
    expect(rows[1].querySelector(".sidebar-session-title")?.textContent).toBe("build");
    expect(rows[1].querySelector(".sidebar-session-cwd")?.textContent).toBe("project");
    expect(rows[1].querySelector(".sidebar-session-status")?.classList.contains("active")).toBe(
      true,
    );
  });

  test("clicking a live session activates the panel and focuses its terminal", () => {
    let focused = 0;
    state.panelToSession.set("panel-a", 1);
    state.sessions.set(1, {
      mode: "codex",
      terminal: { focus: () => focused++ },
    } as never);
    sidebar.buildSidebar();
    sidebar.refreshSidebarRunning();
    const rows = document.querySelectorAll<HTMLElement>(".sidebar-session");
    rows[1].dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(panelA.active).toBe(true);
    expect(focused).toBe(1);
  });

  test("the close button closes the panel without activating it", () => {
    state.panelToSession.set("panel-a", 1);
    state.sessions.set(1, { mode: "codex", terminal: { focus: () => {} } } as never);
    sidebar.buildSidebar();
    sidebar.refreshSidebarRunning();
    document
      .querySelectorAll<HTMLElement>(".sidebar-session")[1]
      .querySelector<HTMLButtonElement>(".sidebar-session-close")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(panelA.closed).toBe(1);
    expect(panelA.active).toBe(false);
  });

  test("parked sessions are listed as background rows and can be killed", () => {
    state.sessions.set(9, { mode: "opencode", cwd: "/tmp/work", panel: undefined } as never);
    state.parkedSessions.set(9, { slot: 3, element: document.createElement("div") });
    state.panelStatus.set(state.parkedKeyFor(9), {
      baseTitle: "parked title",
      indicator: "",
      userTitle: false,
      preRenameTitle: undefined,
      notified: false,
    });
    sidebar.buildSidebar();
    sidebar.refreshSidebarRunning();
    const row = document.querySelector<HTMLElement>(".sidebar-session.background")!;
    expect(row.title).toContain("workspace 3");
    expect(row.querySelector(".sidebar-session-title")?.textContent).toBe("parked title");
    expect(row.querySelector(".sidebar-session-status")?.textContent).toBe("◌");

    row
      .querySelector<HTMLButtonElement>(".sidebar-session-close")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(sessionCalls.killParkedSession).toEqual([9]);
  });

  test("clicking a background row switches back to its workspace", async () => {
    state.sessions.set(9, { mode: "opencode", terminal: { focus: () => {} } } as never);
    state.parkedSessions.set(9, { slot: 4, element: document.createElement("div") });
    sidebar.buildSidebar();
    sidebar.refreshSidebarRunning();
    document
      .querySelector<HTMLElement>(".sidebar-session.background")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    expect(workspaceCalls.switchWorkspace).toEqual([4]);
  });

  test("a title change reuses every row and patches only the changed one", () => {
    sidebar.buildSidebar();
    sidebar.refreshSidebarRunning();

    const before = Array.from(document.querySelectorAll<HTMLElement>(".sidebar-session"));
    expect(before).toHaveLength(2);

    // Newest first: panel-b, then panel-a. Rename only panel-a.
    panelA.title = "build (done)";
    sidebar.refreshSidebarRunning();

    const after = Array.from(document.querySelectorAll<HTMLElement>(".sidebar-session"));
    expect(after).toHaveLength(2);
    // The unchanged row and the changed row keep their DOM nodes instead of
    // being torn down and recreated with fresh listeners.
    expect(after[0]).toBe(before[0]);
    expect(after[1]).toBe(before[1]);
    expect(after[1].querySelector(".sidebar-session-title")?.textContent).toBe("build (done)");
  });
});

describe("workspace info and switching", () => {
  test("refreshWorkspaceInfo renders directory, branch, worktrees and count", async () => {
    sidebar.buildSidebar();
    await sidebar.refreshWorkspaceInfo();
    const rows = Array.from(document.querySelectorAll<HTMLElement>(".workspace-row")).map((r) => ({
      label: r.querySelector(".workspace-row-label")?.textContent,
      value: r.querySelector(".workspace-row-value")?.textContent,
    }));
    expect(rows).toEqual([
      { label: "Directory", value: "project" },
      { label: "Branch", value: "dev" },
      { label: "Worktrees", value: "2" },
      { label: "Sessions", value: "2" },
    ]);
    expect(invoked.some((i) => i.cmd === "workspace_cwd")).toBe(true);
    expect(invoked.some((i) => i.cmd === "git_worktrees")).toBe(true);
  });

  test("an unchanged workspace section is not rebuilt on debounced refreshes", async () => {
    sidebar.buildSidebar();
    await sidebar.refreshWorkspaceInfo();
    const before = Array.from(document.querySelectorAll<HTMLElement>(".workspace-row"));
    await sidebar.refreshWorkspaceInfo();
    const after = Array.from(document.querySelectorAll<HTMLElement>(".workspace-row"));
    expect(after).toHaveLength(before.length);
    expect(after[0]).toBe(before[0]);
  });

  test("workspace row clicks switch to that slot", async () => {
    sidebar.buildSidebar();
    const rows = document.querySelectorAll<HTMLElement>(".workspace-slot");
    rows[2].dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    expect(workspaceCalls.switchWorkspace).toEqual([3]);
    expect(sidebar !== undefined).toBe(true);
  });

  test("switching to an un-restored slot opens a default opencode panel", async () => {
    sidebar.buildSidebar();
    sidebar.switchToWorkspace(3);
    await flush();
    expect(workspaceCalls.switchWorkspace).toEqual([3]);
    expect(sessionCalls.addPanelWithMode[0]?.[0]).toBe("opencode");
  });

  test("a restored slot does not spawn a new panel", async () => {
    restored = true;
    sidebar.buildSidebar();
    sidebar.switchToWorkspace(2);
    await flush();
    expect(sessionCalls.addPanelWithMode).toEqual([]);
  });

  test("double-clicking a workspace renames it via the prompt", async () => {
    sidebar.buildSidebar();
    promptAnswers.push("backend");
    const row = document.querySelectorAll<HTMLElement>(".workspace-slot")[0];
    row.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    await flush();
    expect(promptCalls.at(-1)).toMatchObject({ title: "Rename workspace 1" });
    expect(workspaceCalls.renameWorkspace).toEqual([[1, "backend"]]);
  });

  test("an empty rename clears the name", async () => {
    sidebar.buildSidebar();
    promptAnswers.push("");
    await sidebar.renameWorkspacePrompt(2);
    expect(workspaceCalls.renameWorkspace).toEqual([[2, ""]]);
  });

  test("cancelling the rename prompt changes nothing", async () => {
    sidebar.buildSidebar();
    promptAnswers.push(null);
    await sidebar.renameWorkspacePrompt(2);
    expect(workspaceCalls.renameWorkspace).toEqual([]);
    expect(promptCalls.at(-1)).toMatchObject({ value: "docs" });
  });
});
