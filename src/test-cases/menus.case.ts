/**
 * Tests for the right-click menu wiring (menus.ts): which menu a target gets,
 * the actions each item runs, split/session submenus, and copy/paste against
 * the right-clicked session.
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
  "getComputedStyle",
]) {
  g[key] = (win as unknown as Record<string, unknown>)[key];
}

mock.module("@tauri-apps/api/core", () => ({ invoke: async () => undefined }));

type MenuItem = import("../context-menu").ContextMenuItem;
const shown: Array<{ items: MenuItem[]; x: number; y: number }> = [];
mock.module("../context-menu", () => ({
  showContextMenu: (items: MenuItem[], x: number, y: number) => {
    shown.push({ items, x, y });
  },
}));

const sessionCalls = {
  addPanelWithMode: [] as unknown[][],
  toggleFullscreen: 0,
  togglePaneMaximize: 0,
  maximizeTarget: undefined as unknown,
  balanceWorkspace: 0,
};
let fullscreen = false;
let paneMaximized = false;
mock.module("../sessions", () => ({
  addPanelWithMode: (...args: unknown[]) => {
    sessionCalls.addPanelWithMode.push(args);
    return { id: "new-panel" };
  },
  balanceWorkspace: () => {
    sessionCalls.balanceWorkspace++;
    return true;
  },
  isFullscreen: () => fullscreen,
  toggleFullscreen: () => {
    sessionCalls.toggleFullscreen++;
  },
  isPaneMaximized: () => paneMaximized,
  togglePaneMaximize: (panel?: unknown) => {
    sessionCalls.togglePaneMaximize++;
    sessionCalls.maximizeTarget = panel;
  },
}));

const titleCalls = { rename: [] as string[] };
let tabPanel: unknown;
mock.module("../titles", () => ({
  renamePanel: async (panel: { id: string }) => {
    titleCalls.rename.push(panel.id);
  },
  panelForTabElement: () => tabPanel,
}));

const searchCalls = { open: 0 };
mock.module("../search", () => ({
  openSearch: () => {
    searchCalls.open++;
  },
}));

const blockCalls = { opened: 0 };
mock.module("../blocks-ui", () => ({
  openBlocks: () => {
    blockCalls.opened++;
  },
  jumpToAdjacentBlock: () => false,
  jumpToLastFailure: () => false,
}));

const clipboardCalls = { copies: [] as string[], paste: "clipboard text" };
mock.module("../clipboard", () => ({
  copyText: async (text: string) => {
    clipboardCalls.copies.push(text);
  },
  readClipboardText: async () => clipboardCalls.paste,
}));

const { setupContextMenu } = await import("../menus");
const state = await import("../state");
setupContextMenu();

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

type FakePanel = ReturnType<typeof makePanel>;

function makePanel(id: string, selected: string | null = null) {
  let active = false;
  let closed = 0;
  const pasted: string[] = [];
  return {
    id,
    title: `tab ${id}`,
    api: {
      setActive: () => {
        active = true;
      },
      close: () => {
        closed++;
      },
      getParameters: () => ({ mode: "codex" }),
      updateParameters: () => {},
      setTitle: () => {},
    },
    terminal: {
      hasSelection: () => selected !== null,
      getSelection: () => selected,
      paste: (text: string) => pasted.push(text),
      focus: () => {},
    },
    get active() {
      return active;
    },
    get closed() {
      return closed;
    },
    get pasted() {
      return pasted;
    },
  };
}

function itemsByLabel(items: MenuItem[], label: string): MenuItem {
  const found = items.find((i) => i.label === label);
  if (!found) throw new Error(`no menu item ${label}`);
  return found;
}

function fire(target: Element): void {
  target.dispatchEvent(
    new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
      clientX: 120,
      clientY: 80,
    }) as unknown as Event,
  );
}

let panel: FakePanel;

beforeEach(() => {
  document.body.replaceChildren();
  shown.length = 0;
  sessionCalls.addPanelWithMode = [];
  sessionCalls.toggleFullscreen = 0;
  sessionCalls.togglePaneMaximize = 0;
  sessionCalls.maximizeTarget = undefined;
  sessionCalls.balanceWorkspace = 0;
  titleCalls.rename = [];
  searchCalls.open = 0;
  clipboardCalls.copies = [];
  clipboardCalls.paste = "clipboard text";
  fullscreen = false;
  paneMaximized = false;
  panel = makePanel("panel-1");
  tabPanel = panel;
  state.sessions.clear();
  state.panelToSession.clear();
  state.sessions.set(1, { mode: "codex", terminal: panel.terminal, panel } as never);
  state.panelToSession.set("panel-1", 1);
  state.setApi({
    panels: [panel],
    activePanel: panel,
    getPanel: (id: string) => (id === panel.id ? panel : undefined),
    groups: [],
  } as never);
});

describe("pane menu", () => {
  function openPaneMenu(): MenuItem[] {
    const pane = document.createElement("div");
    pane.className = "terminal-panel";
    pane.dataset.panelId = "panel-1";
    document.body.appendChild(pane);
    fire(pane);
    expect(shown).toHaveLength(1);
    return shown[0].items;
  }

  test("right-click activates the pane and shows the full menu", () => {
    const items = openPaneMenu();
    expect(panel.active).toBe(true);
    expect(shown[0]).toMatchObject({ x: 120, y: 80 });
    expect(items.filter((i) => i.label).map((i) => i.label)).toEqual([
      "New session",
      "New split",
      "Copy",
      "Paste",
      "Send selection to",
      "Find",
      "Command blocks…",
      "Previous command block",
      "Next command block",
      "Jump to last failure",
      "Maximize pane",
      "Fullscreen",
      "Balance panes",
      "Rename tab",
      "Close panel",
    ]);
    expect(items.filter((i) => i.separator)).toHaveLength(3);
    expect(itemsByLabel(items, "Copy").disabled).toBe(true);
    expect(itemsByLabel(items, "Close panel").danger).toBe(true);
  });

  test("Copy is disabled without a selection and works with one", async () => {
    panel = makePanel("panel-1", "selected text");
    state.sessions.set(1, { mode: "codex", terminal: panel.terminal, panel } as never);
    const items = openPaneMenu();
    itemsByLabel(items, "Copy").run?.();
    await flush();
    expect(clipboardCalls.copies).toEqual(["selected text"]);
  });

  test("Copy without a selection does nothing", async () => {
    const items = openPaneMenu();
    expect(itemsByLabel(items, "Copy").disabled).toBe(true);
    itemsByLabel(items, "Copy").run?.();
    await flush();
    expect(clipboardCalls.copies).toEqual([]);
  });

  test("Paste reads the clipboard and pastes into the pane's terminal", async () => {
    clipboardCalls.paste = "pasted!";
    const items = openPaneMenu();
    itemsByLabel(items, "Paste").run?.();
    await flush();
    expect(panel.pasted).toEqual(["pasted!"]);
  });

  test("Find, Maximize, Fullscreen, Rename and Close dispatch to their modules", async () => {
    const items = openPaneMenu();
    itemsByLabel(items, "Find").run?.();
    expect(searchCalls.open).toBe(1);
    itemsByLabel(items, "Maximize pane").run?.();
    expect(sessionCalls.togglePaneMaximize).toBe(1);
    // A right-click does not activate its group, so the menu must maximize the
    // panel it was opened on, not whichever pane happens to be active.
    expect(sessionCalls.maximizeTarget).toBe(panel);
    itemsByLabel(items, "Fullscreen").run?.();
    expect(sessionCalls.toggleFullscreen).toBe(1);
    itemsByLabel(items, "Balance panes").run?.();
    expect(sessionCalls.balanceWorkspace).toBe(1);
    itemsByLabel(items, "Rename tab").run?.();
    await flush();
    expect(titleCalls.rename).toEqual(["panel-1"]);
    itemsByLabel(items, "Close panel").run?.();
    expect(panel.closed).toBe(1);
  });

  test("the Fullscreen and Maximize labels flip in their modes", () => {
    fullscreen = true;
    paneMaximized = true;
    const items = openPaneMenu();
    expect(itemsByLabel(items, "Exit fullscreen")).toBeDefined();
    expect(itemsByLabel(items, "Restore pane size")).toBeDefined();
  });

  test("New session offers every session mode and opens the chosen one", () => {
    const items = openPaneMenu();
    const submenu = itemsByLabel(items, "New session").submenu ?? [];
    expect(submenu.map((i) => i.label)).toContain("raw term");
    submenu[0].run?.();
    expect(sessionCalls.addPanelWithMode[0]?.[0]).toBe(
      submenu[0].label === "raw term" ? "raw" : submenu[0].label,
    );
  });

  test("New split offers four directions per mode against this panel", () => {
    const items = openPaneMenu();
    const submenu = itemsByLabel(items, "New split").submenu ?? [];
    expect(submenu.length).toBeGreaterThan(0);
    expect(submenu[0].submenu?.map((i) => i.label)).toEqual(["Right", "Left", "Up", "Down"]);
    submenu[0].submenu?.[1].run?.();
    expect(sessionCalls.addPanelWithMode[0]?.[1]).toMatchObject({
      direction: "left",
      referencePanel: panel,
    });
  });

  test("Send selection excludes the raw shell", () => {
    const items = openPaneMenu();
    const submenu = itemsByLabel(items, "Send selection to").submenu ?? [];
    expect(submenu.length).toBeGreaterThan(0);
    expect(submenu.map((i) => i.label)).not.toContain("raw term");
  });
});

describe("tab and group menus", () => {
  test("right-clicking a tab shows the tab menu", () => {
    const group = document.createElement("div");
    group.className = "dv-groupview";
    const tab = document.createElement("div");
    tab.className = "dv-tab";
    group.appendChild(tab);
    document.body.appendChild(group);
    fire(tab);
    expect(shown).toHaveLength(1);
    expect(shown[0].items.filter((i) => i.label).map((i) => i.label)).toEqual([
      "New split",
      "Maximize pane",
      "Fullscreen",
      "Balance panes",
      "Rename tab",
      "Close tab",
    ]);
    itemsByLabel(shown[0].items, "Maximize pane").run?.();
    expect(sessionCalls.maximizeTarget).toBe(panel);
    itemsByLabel(shown[0].items, "Close tab").run?.();
    expect(panel.closed).toBe(1);
  });

  test("group chrome falls back to the group's active panel", () => {
    const group = document.createElement("div");
    group.className = "dv-groupview";
    document.body.appendChild(group);
    state.setApi({
      panels: [panel],
      activePanel: panel,
      getPanel: () => panel,
      groups: [{ element: group, activePanel: panel, panels: [panel] }],
    } as never);
    fire(group);
    expect(shown).toHaveLength(1);
    expect(shown[0].items.some((i) => i.label === "Close tab")).toBe(true);
  });

  test("right-clicking elsewhere keeps the native menu", () => {
    const plain = document.createElement("div");
    document.body.appendChild(plain);
    const event = new MouseEvent("contextmenu", {
      bubbles: true,
      cancelable: true,
    });
    plain.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(false);
    expect(shown).toHaveLength(0);
  });
});
