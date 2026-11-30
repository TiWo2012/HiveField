/**
 * Tests for the command palette's item list (palette-items.ts): pane entries,
 * every action's run callback, the snippet sub-picker, and workspace entries.
 * Every app dependency is replaced with a stub so building the list never
 * touches terminals, settings files, or the Tauri IPC.
 */

import { describe, expect, mock, test } from "bun:test";
import type { PaletteItem } from "../palette";

const calls = {
  addPanel: [] as unknown[],
  movePaneFocus: [] as string[],
  cycleTab: [] as number[],
  maximize: 0,
  fullscreen: 0,
  balance: 0,
  closePanel: 0,
  setActive: 0,
  focus: 0,
  renamePanel: 0,
  broadcast: 0,
  reopen: 0,
  writes: [] as Array<{ sessionId: number; data: string }>,
  diagnostics: 0,
  toggleSettings: 0,
  openSettings: [] as string[],
  switchWorkspace: [] as number[],
  renameWorkspace: [] as number[],
  pasted: [] as string[],
  paletteTitles: [] as string[],
  openDirectory: 0,
  openBootstrap: [] as string[],
  openSearch: 0,
  newWindow: 0,
  webDashboard: 0,
};

let broadcasting = false;
let paneMaximized = false;
let fullscreen = false;
let snippetHandler: ((snippet: { name: string; content: string }) => void) | undefined;

const panel = {
  id: "panel-1",
  title: "My tab",
  api: {
    getParameters: () => ({ mode: "opencode", cwd: "/home/me/project" }),
    setActive: () => calls.setActive++,
    close: () => calls.closePanel++,
  },
};
const panelToSession = new Map<string, number>([["panel-1", 1]]);
const sessions = new Map([
  [1, { cwd: "/home/me/project", terminal: { focus: () => calls.focus++ } }],
]);
const activeEntry = { terminal: { paste: (text: string) => calls.pasted.push(text) } };
const api = { panels: [panel], activePanel: panel };

mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === "pty_write") {
      calls.writes.push({ sessionId: Number(args?.sessionId), data: String(args?.data) });
    }
    return undefined;
  },
}));
mock.module("../agents", () => ({
  RAW_MODE: "raw",
  isKnownModeAll: () => true,
  modeIconAll: () => "✦",
  modeLabelAll: () => "Agent",
}));
mock.module("../persistent", () => ({
  detachedSessions: (sessions: Array<{ attached: boolean }>) => sessions.filter((s) => !s.attached),
  killPersistentSession: async () => {},
  listPersistentSessions: async () => [],
  reattachPersistentSession: () => {},
}));
mock.module("../bootstrap", () => ({
  openBootstrapModal: (cwd: string) => {
    calls.openBootstrap.push(cwd);
  },
  offerBootstrapIfEmpty: async () => {},
}));
mock.module("../broadcast", () => ({
  isBroadcasting: () => broadcasting,
  toggleBroadcast: () => {
    calls.broadcast++;
    broadcasting = !broadcasting;
    return broadcasting;
  },
}));
mock.module("../diagnostics", () => ({
  copyDiagnostics: async () => {
    calls.diagnostics++;
  },
}));
mock.module("../modes", () => ({
  customs: () => [],
  DEFAULT_MODE: "opencode",
  defaultMode: () => "opencode",
  sessionModes: () => [{ mode: "opencode", label: "opencode", icon: "✦" }],
}));
mock.module("../open-directory", () => ({
  openDirectory: async () => {
    calls.openDirectory++;
  },
}));
mock.module("../palette", () => ({
  openPaletteWith: (build: () => PaletteItem[], title: string) => {
    calls.paletteTitles.push(title);
    build();
  },
}));
mock.module("../search", () => ({
  openSearch: () => {
    calls.openSearch++;
  },
}));
mock.module("../blocks-ui", () => ({
  toggleBlocks: () => {},
  jumpToAdjacentBlock: () => false,
  jumpToLastFailure: () => false,
}));
mock.module("../sessions", () => ({
  activeSessionEntry: () => activeEntry,
  addPanelWithMode: (mode: string, position?: unknown) => {
    calls.addPanel.push([mode, position]);
  },
  balanceWorkspace: () => {
    calls.balance++;
    return true;
  },
  cycleTab: (direction: number) => {
    calls.cycleTab.push(direction);
    return true;
  },
  isFullscreen: () => fullscreen,
  isPaneMaximized: () => paneMaximized,
  movePaneFocus: (direction: string) => {
    calls.movePaneFocus.push(direction);
    return true;
  },
  reopenLastClosedSession: () => {
    calls.reopen++;
    return true;
  },
  shortLabel: (value: string) => value.split("/").filter(Boolean).pop() ?? value,
  toggleFullscreen: () => {
    calls.fullscreen++;
    fullscreen = !fullscreen;
    return true;
  },
  togglePaneMaximize: () => {
    calls.maximize++;
    paneMaximized = !paneMaximized;
    return true;
  },
}));
mock.module("../settings", () => ({
  subscribe: () => () => {},
  getSettings: () => ({
    keybinds: {
      newTab: "Ctrl+T",
      find: "Ctrl+Shift+F",
      openDirectory: "Ctrl+Shift+O",
      newWindow: "Ctrl+N",
      focusLeft: "Ctrl+Alt+Left",
      focusRight: "Ctrl+Alt+Right",
      focusUp: "Ctrl+Alt+Up",
      focusDown: "Ctrl+Alt+Down",
      nextTab: "Ctrl+Tab",
      previousTab: "Ctrl+Shift+Tab",
      renameTab: "F2",
      maximizePane: "Ctrl+Shift+M",
      balancePanes: "Ctrl+Shift+L",
      fullscreen: "Ctrl+F",
      closePanel: "Ctrl+W",
      broadcastToggle: "Ctrl+Shift+B",
      reopenSession: "Ctrl+Shift+Z",
      settings: "Ctrl+,",
      workspace2: "Ctrl+2",
    },
    promptSnippets: [{ name: "Prompt", content: "hello" }],
  }),
  updateSettings: async () => {},
}));
mock.module("../settings-ui", () => ({
  openSettings: (tab: string) => calls.openSettings.push(tab),
  toggleSettings: () => calls.toggleSettings++,
}));
mock.module("../sidebar", () => ({
  renameWorkspacePrompt: async (slot: number) => {
    calls.renameWorkspace.push(slot);
  },
  switchToWorkspace: (slot: number) => {
    calls.switchWorkspace.push(slot);
  },
}));
mock.module("../snippets", () => ({
  snippetPickerItems: (pick: (snippet: { name: string; content: string }) => void) => {
    snippetHandler = pick;
    return [];
  },
}));
mock.module("../state", () => ({
  getApi: () => api,
  isPanelActive: () => true,
  panelStatus: new Map(),
  panelToSession,
  sessions,
}));
mock.module("../titles", () => ({
  renamePanel: async () => {
    calls.renamePanel++;
  },
}));
mock.module("../windows", () => ({
  openNewWindow: () => {
    calls.newWindow++;
  },
}));
mock.module("../web-dashboard", () => ({
  openWebDashboard: async () => {
    calls.webDashboard++;
  },
}));
mock.module("../workspace", () => ({
  getCurrentSlot: () => 1,
  getWorkspaceCwd: () => "/home/me/project",
  getWorkspaceSlots: () => [
    { slot: 1, name: "docs", hasLayout: true },
    { slot: 2, hasLayout: false },
  ],
}));

const { buildPaletteItems } = await import("../palette-items");

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

function find(items: PaletteItem[], label: string): PaletteItem {
  const item = items.find((entry) => entry.label === label);
  if (!item) throw new Error(`no palette item labelled ${label}`);
  return item;
}

describe("pane items", () => {
  test("lists every open pane with its title, active marker, cwd and icon", () => {
    const items = buildPaletteItems();
    const pane = find(items, "My tab");
    expect(pane).toMatchObject({
      id: "panel-1",
      detail: "active · project",
      icon: "✦",
      group: "Panes",
    });
  });

  test("running a pane item activates and focuses its terminal", () => {
    const items = buildPaletteItems();
    find(items, "My tab").run();
    expect(calls.setActive).toBe(1);
    expect(calls.focus).toBe(1);
  });
});

describe("action items", () => {
  test("offers a toggle in the Actions group with the broadcast shortcut", () => {
    broadcasting = false;
    const item = find(buildPaletteItems(), "Broadcast input to all panes");
    expect(item.group).toBe("Actions");
    expect(item.detail).toBe("Ctrl+Shift+B");
    expect(item.icon).toBe("⤳");
  });

  test("shows a stop label while broadcasting", () => {
    broadcasting = true;
    expect(find(buildPaletteItems(), "Stop broadcasting input")).toBeDefined();
    broadcasting = false;
  });

  test("describes the maximize/fullscreen toggles from live state", () => {
    paneMaximized = true;
    fullscreen = true;
    const items = buildPaletteItems();
    expect(find(items, "Restore pane size")).toBeDefined();
    expect(find(items, "Exit fullscreen")).toBeDefined();
    paneMaximized = false;
    fullscreen = false;
  });

  test("the bootstrap action opens the dialog for the current project", () => {
    find(buildPaletteItems(), "Bootstrap project…").run();
    expect(calls.openBootstrap).toEqual(["/home/me/project"]);
  });

  test("every action run callback is wired to its helper", () => {
    const items = buildPaletteItems();
    find(items, "New opencode tab").run();
    find(items, "New opencode split").run();
    find(items, "Insert prompt…").run();
    find(items, "Find in terminal").run();
    find(items, "Open directory…").run();
    find(items, "New window").run();
    find(items, "Open web dashboard").run();
    find(items, "Focus pane left").run();
    find(items, "Focus pane right").run();
    find(items, "Focus pane up").run();
    find(items, "Focus pane down").run();
    find(items, "Next tab").run();
    find(items, "Previous tab").run();
    find(items, "Rename active tab").run();
    find(items, "Maximize active pane").run();
    find(items, "Fullscreen active pane").run();
    find(items, "Balance panes").run();
    find(items, "Close active panel").run();
    find(items, "Broadcast input to all panes").run();
    find(items, "Reopen last closed session").run();
    find(items, "Send SIGINT to all panes").run();
    find(items, "Close all panes").run();
    find(items, "Copy diagnostics").run();
    find(items, "Settings").run();
    find(items, "Keybindings…").run();

    expect(calls.addPanel).toEqual([
      ["opencode", undefined],
      ["opencode", { direction: "right" }],
    ]);
    expect(calls.paletteTitles).toEqual(["Pick a prompt to insert…"]);
    // Run the snippet sub-picker callback: it pastes into the active terminal.
    snippetHandler?.({ name: "Prompt", content: "hello" });
    expect(calls.pasted).toEqual(["hello"]);
    expect(calls.openDirectory).toBe(1);
    expect(calls.openSearch).toBe(1);
    expect(calls.newWindow).toBe(1);
    expect(calls.webDashboard).toBe(1);
    expect(calls.movePaneFocus).toEqual(["left", "right", "up", "down"]);
    expect(calls.cycleTab).toEqual([1, -1]);
    expect(calls.renamePanel).toBe(1);
    expect(calls.maximize).toBe(1);
    expect(calls.fullscreen).toBe(1);
    expect(calls.balance).toBe(1);
    expect(calls.closePanel).toBe(2);
    expect(calls.broadcast).toBe(1);
    expect(calls.reopen).toBe(1);
    expect(calls.writes).toEqual([{ sessionId: 1, data: "\x03" }]);
    expect(calls.diagnostics).toBe(1);
    expect(calls.toggleSettings).toBe(1);
    expect(calls.openSettings).toEqual(["keybinds"]);
  });

  test("asynchronous actions complete after the palette closes", async () => {
    // Reset the counters this test observes.
    calls.renamePanel = 0;
    calls.diagnostics = 0;
    calls.renameWorkspace.length = 0;
    const items = buildPaletteItems();
    find(items, "Rename active tab").run();
    find(items, "Copy diagnostics").run();
    find(items, "Rename workspace 1").run();
    await flush();
    expect(calls.renamePanel).toBe(1);
    expect(calls.diagnostics).toBe(1);
    expect(calls.renameWorkspace).toEqual([1]);
  });
});

describe("workspace items", () => {
  test("lists saved/named slots and switches to one when run", () => {
    const items = buildPaletteItems();
    const current = find(items, "Workspace 1 · docs");
    expect(current.detail).toBe("current");
    expect(current.group).toBe("Workspaces");
    const empty = find(items, "Workspace 2");
    expect(empty.detail).toBe("empty");
    empty.run();
    expect(calls.switchWorkspace).toEqual([2]);
  });
});
