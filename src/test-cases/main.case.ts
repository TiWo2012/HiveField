/**
 * Integration wiring test for the composition root (main.ts). Every feature
 * module is replaced with a recorder so the test can assert that init()
 * builds the dockview layout, wires the global handlers/overlays, and starts
 * the deferred splash flow without running a real terminal.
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
  "location",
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

const calls = {
  loadSettings: 0,
  registerListeners: 0,
  buildSidebar: 0,
  setupKeyboard: 0,
  setupContextMenu: 0,
  initStatusBar: 0,
  initFileDrop: 0,
  initSearch: 0,
  initPalette: 0,
  applyUiTheme: 0,
  bindWorkspaceSave: 0,
  renderWorkspaceStrip: 0,
  loadWorkspaces: 0,
  addPanelWithMode: [] as unknown[][],
  openDirectory: 0,
  openDirectoryAt: [] as string[],
  openNewWindow: 0,
  rerunSearch: 0,
  refreshStatusBar: 0,
  scheduleGitReport: 0,
  updateCheck: 0,
  splashMounted: 0,
  splashHidden: 0,
  setupDndFallback: 0,
  renderWorkspaceStripCalls: 0,
};

mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) => {
    if (cmd === "dir_exists") return true;
    return undefined;
  },
}));

const menuListeners = new Map<string, () => Promise<void> | void>();
mock.module("@tauri-apps/api/event", () => ({
  listen: async (name: string, handler: () => Promise<void> | void) => {
    menuListeners.set(name, handler);
    return () => {};
  },
}));

let focused = true;
mock.module("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    isFocused: async () => focused,
    onFocusChanged: () => {},
  }),
}));

const dockviewCallbacks: Record<string, (...args: unknown[]) => void> = {};
let dockviewOptions: Record<string, unknown> | undefined;
const fakePanels: unknown[] = [];
const fakeApi = {
  panels: fakePanels,
  activePanel: undefined,
  getPanel: () => undefined,
  onUnhandledDragOver: (cb: (...args: unknown[]) => void) => {
    dockviewCallbacks.dragOver = cb;
  },
  onDidDrop: (cb: (...args: unknown[]) => void) => {
    dockviewCallbacks.drop = cb;
  },
  onDidRemovePanel: (cb: (...args: unknown[]) => void) => {
    dockviewCallbacks.removePanel = cb;
  },
  onDidActivePanelChange: (cb: (...args: unknown[]) => void) => {
    dockviewCallbacks.activePanelChange = cb;
  },
  onDidAddPanel: (cb: (...args: unknown[]) => void) => {
    dockviewCallbacks.addPanel = cb;
  },
  onDidLayoutChange: (cb: (...args: unknown[]) => void) => {
    dockviewCallbacks.layoutChange = cb;
  },
};
mock.module("dockview", () => ({
  createDockview: (_el: unknown, options: Record<string, unknown>) => {
    dockviewOptions = options;
    return fakeApi;
  },
  positionToDirection: () => "within",
}));
mock.module("dockview/dist/styles/dockview.css", () => ({}));
mock.module("../styles.css", () => ({}));

mock.module("../agents", () => ({
  isKnownModeAll: () => true,
  RAW_MODE: "raw",
}));
mock.module("../agent-awareness", () => ({
  clearAwareness: () => {},
}));
mock.module("../dnd", () => ({
  isHiveFieldDrag: () => false,
  markDragOpenedSession: () => {},
  resolveDragPayload: () => ({ mode: "codex", cwd: "/tmp/from-drag" }),
  setupSidebarDndFallback: () => {
    calls.setupDndFallback++;
  },
}));
mock.module("../file-drop", () => ({
  initFileDrop: async () => {
    calls.initFileDrop++;
  },
  shellQuote: (path: string) => `'${path}'`,
}));
mock.module("../git-toast", () => ({
  scheduleGitDiffReport: () => {
    calls.scheduleGitReport++;
  },
}));
mock.module("../keyboard", () => ({ setupKeyboard: () => calls.setupKeyboard++ }));
mock.module("../listeners", () => ({
  registerGlobalListeners: async () => {
    calls.registerListeners++;
  },
}));
mock.module("../menus", () => ({ setupContextMenu: () => calls.setupContextMenu++ }));
mock.module("../modes", () => ({
  customs: () => [],
  defaultMode: () => "opencode",
  sessionModes: () => [{ mode: "opencode", label: "opencode", icon: "✦" }],
}));
mock.module("../open-directory", () => ({
  openDirectory: async () => {
    calls.openDirectory++;
  },
  openDirectoryAt: async (path: string) => {
    calls.openDirectoryAt.push(path);
  },
}));
mock.module("../palette", () => ({
  initPalette: () => {
    calls.initPalette++;
  },
}));
mock.module("../palette-items", () => ({ buildPaletteItems: () => [] }));
mock.module("../blocks-ui", () => ({
  initBlocksUi: () => {},
  refreshBlocks: () => {},
}));
let searchOpen = false;
mock.module("../search", () => ({
  initSearch: () => {
    calls.initSearch++;
  },
  isSearchOpen: () => searchOpen,
  rerunSearch: () => calls.rerunSearch++,
}));
mock.module("../api-bridge", () => ({
  initApiBridge: () => {},
}));
mock.module("../sessions", () => ({
  activeSessionEntry: () => undefined,
  addPanelWithMode: (...args: unknown[]) => {
    calls.addPanelWithMode.push(args);
    return { id: "new-panel" };
  },
  createTerminalComponent: () => null,
  reopenLastClosedSession: () => true,
  removeSessionWorktree: () => {},
}));
mock.module("../settings", () => ({
  loadSettings: async () => {
    calls.loadSettings++;
  },
  getSettings: () => ({
    theme: "default",
    fontFamily: "Maple Mono",
    keybinds: {},
  }),
  updateSettings: async () => {},
  subscribe: () => () => {},
}));
mock.module("../sidebar", () => ({
  buildSidebar: () => calls.buildSidebar++,
  refreshSidebarRunning: () => {},
  refreshWorkspaceInfo: async () => {},
  renderWorkspaceStrip: () => {
    calls.renderWorkspaceStripCalls++;
  },
  scheduleWorkspaceRefresh: () => {},
  syncSidebarSourcesToSettings: () => {},
}));
let splashOptions: Record<string, unknown> | undefined;
mock.module("../splash", () => ({
  mountSplash: (_container: unknown, opts: Record<string, unknown>) => {
    calls.splashMounted++;
    splashOptions = opts;
    return {
      hide: () => {
        calls.splashHidden++;
      },
    };
  },
}));
mock.module("../special-keys", () => ({
  initSpecialKeys: () => {},
  applySpecialKeysSetting: () => {},
}));
mock.module("../status-bar", () => ({
  initStatusBar: () => {
    calls.initStatusBar++;
  },
  refreshStatusBar: () => {
    calls.refreshStatusBar++;
  },
}));
mock.module("../terminal", () => ({
  applyTerminalSettings: () => {},
  applyUiTheme: () => calls.applyUiTheme++,
  ensureTerminalFont: () => {},
  syncSize: () => {},
  syncTerminalCursorFocus: () => {},
}));
mock.module("../themes", () => ({
  getTheme: () => ({ dockview: {}, ui: {} }),
}));
mock.module("../titles", () => ({
  clearIndicator: () => {},
  panelForTabElement: () => undefined,
  renamePanel: async () => {},
}));
mock.module("../update-prompt", () => ({
  checkForUpdatesOnStartup: async () => {
    calls.updateCheck++;
  },
}));
mock.module("../windows", () => ({
  openNewWindow: () => calls.openNewWindow++,
}));
let workspaceSlots: Array<{ slot: number; hasLayout: boolean }> = [{ slot: 1, hasLayout: true }];
let restoreResult = false;
const workspaceCalls: string[] = [];
mock.module("../workspace", () => ({
  bindWorkspaceSave: () => {
    calls.bindWorkspaceSave++;
  },
  clearCurrentWorkspaceIfEmpty: () => workspaceCalls.push("clear"),
  getWorkspaceCwd: () => "/home/me/project",
  getWorkspaceSlots: () => workspaceSlots,
  loadWorkspaces: async () => {
    calls.loadWorkspaces++;
  },
  restoreWorkspace: async () => restoreResult,
}));

function buildDom(): void {
  document.body.replaceChildren();
  for (const id of ["terminal", "sidebar", "status-bar"]) {
    const el = document.createElement("div");
    el.id = id;
    document.body.appendChild(el);
  }
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

let firstSetup = true;

beforeEach(() => {
  buildDom();
  focused = true;
  searchOpen = false;
  workspaceSlots = [{ slot: 1, hasLayout: true }];
  restoreResult = false;
  // The first beforeEach runs after main's startup import: keep its recorded
  // calls/options for the startup assertions below.
  if (firstSetup) {
    firstSetup = false;
    return;
  }
  for (const [key, value] of Object.entries(calls)) {
    if (Array.isArray(value)) (value as unknown[]).length = 0;
    else if (typeof value === "number") (calls as Record<string, unknown>)[key] = 0;
  }
});

// main.ts runs init() on import; the mocks above make that deterministic.
await import("../main");
for (let i = 0; i < 20 && calls.splashMounted === 0; i++) await flush();
const startupCalls = structuredClone(calls);
const startupDockviewOptions = dockviewOptions;
const startupMenuKeys = [...menuListeners.keys()];
const startupCallbackKeys = Object.keys(dockviewCallbacks);

describe("startup wiring", () => {
  test("loads settings and registers global listeners first", () => {
    expect(startupCalls.loadSettings).toBe(1);
    expect(startupCalls.scheduleGitReport).toBe(1);
    expect(startupCalls.registerListeners).toBe(1);
    expect(startupCalls.updateCheck).toBe(1);
  });

  test("builds dockview with the terminal component and edge-drop overlay", () => {
    expect(startupDockviewOptions).toBeDefined();
    expect(startupDockviewOptions?.createComponent).toBeDefined();
    expect(startupDockviewOptions?.disableFloatingGroups).toBe(true);
    expect(startupCalls.buildSidebar).toBe(1);
    expect(startupCalls.applyUiTheme).toBeGreaterThanOrEqual(1);
  });

  test("wires every global handler and overlay", () => {
    expect(startupCalls.setupKeyboard).toBe(1);
    expect(startupCalls.setupContextMenu).toBe(1);
    expect(startupCalls.initStatusBar).toBe(1);
    expect(startupCalls.initSearch).toBe(1);
    expect(startupCalls.initPalette).toBe(1);
    expect(startupCalls.initFileDrop).toBe(1);
    expect(startupCalls.setupDndFallback).toBe(1);
    expect(startupCalls.bindWorkspaceSave).toBe(1);
  });

  test("loads workspaces and mounts the welcome screen by default", () => {
    expect(startupCalls.loadWorkspaces).toBe(1);
    expect(startupCalls.splashMounted).toBe(1);
    expect(splashOptions).toMatchObject({
      cwd: "/home/me/project",
      hasSavedWorkspace: true,
      hasDefaultSession: true,
    });
    expect(splashOptions?.quickAgents).toEqual([
      { mode: "opencode", label: "opencode", icon: "✦" },
    ]);
  });

  test("registers the native menu event handlers", () => {
    expect(startupMenuKeys).toContain("menu://open-directory");
    expect(startupMenuKeys).toContain("menu://new-window");
  });

  test("keeps the layout-change listeners connected", () => {
    expect(startupCallbackKeys).toContain("addPanel");
    expect(startupCallbackKeys).toContain("drop");
    expect(startupCallbackKeys).toContain("removePanel");
    expect(startupCallbackKeys).toContain("activePanelChange");
    expect(startupCallbackKeys).toContain("layoutChange");
  });
});

describe("runtime event handlers", () => {
  test("menu events only act in the focused window", async () => {
    await menuListeners.get("menu://open-directory")?.();
    await menuListeners.get("menu://new-window")?.();
    expect(calls.openDirectory).toBe(1);
    expect(calls.openNewWindow).toBe(1);

    focused = false;
    await menuListeners.get("menu://open-directory")?.();
    await menuListeners.get("menu://new-window")?.();
    expect(calls.openDirectory).toBe(1);
    expect(calls.openNewWindow).toBe(1);
  });

  test("a sidebar drop opens a split session with the dragged mode/cwd", () => {
    dockviewCallbacks.drop?.({
      nativeEvent: { dataTransfer: {} },
      position: "within",
      panel: undefined,
      group: undefined,
    });
    expect(calls.addPanelWithMode[0]).toEqual(["codex", { direction: "right" }, "/tmp/from-drag"]);
  });

  test("any new panel dismisses the splash", () => {
    dockviewCallbacks.addPanel?.();
    expect(calls.splashHidden).toBeGreaterThanOrEqual(1);
  });

  test("active-panel changes refresh search highlights and the status bar", () => {
    searchOpen = true;
    dockviewCallbacks.activePanelChange?.();
    expect(calls.rerunSearch).toBe(1);
    expect(calls.refreshStatusBar).toBe(1);

    searchOpen = false;
    dockviewCallbacks.activePanelChange?.();
    expect(calls.rerunSearch).toBe(1);
    expect(calls.refreshStatusBar).toBe(2);
  });

  test("layout changes re-render the workspace strip", () => {
    const before = calls.renderWorkspaceStripCalls;
    dockviewCallbacks.layoutChange?.();
    expect(calls.renderWorkspaceStripCalls).toBe(before + 1);
  });
});

describe("splash actions", () => {
  test("Continue restores the saved layout and does not spawn when restored", async () => {
    restoreResult = true;
    (splashOptions!.onContinue as () => void)();
    await flush();
    expect(calls.splashHidden).toBe(1);
    expect(calls.addPanelWithMode).toEqual([]);
  });

  test("Continue with nothing saved opens the default agent", async () => {
    restoreResult = false;
    (splashOptions!.onContinue as () => void)();
    await flush();
    expect(calls.addPanelWithMode[0]?.[0]).toBe("opencode");
  });

  test("a dropped folder with no saved workspace opens it as the project", async () => {
    restoreResult = false;
    (splashOptions!.onDropPath as (path: string) => void)("/tmp/dropped");
    await flush();
    expect(calls.openDirectoryAt).toEqual(["/tmp/dropped"]);
    expect(calls.addPanelWithMode).toEqual([]);
  });

  test("quick-start, new-session and skip actions dispatch", async () => {
    (splashOptions!.onNewSession as (mode: string) => void)("codex");
    expect(calls.addPanelWithMode[0]?.[0]).toBe("codex");
    (splashOptions!.onSkip as () => void)();
    expect(calls.addPanelWithMode).toHaveLength(2);
    (splashOptions!.onOpenProject as (path: string) => void)("/tmp/project");
    expect(calls.openDirectoryAt).toEqual(["/tmp/project"]);
    (splashOptions!.onForgetProject as (path: string) => void)("/tmp/project");
  });
});
