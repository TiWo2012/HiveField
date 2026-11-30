/**
 * Tests for global keyboard dispatch (keyboard.ts): configured actions,
 * clipboard handling, pane/workspace/tab navigation, zoom clamping, and the
 * guards that keep shortcuts away from open UI overlays.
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

const calls = {
  addPanelWithMode: [] as unknown[][],
  openDirectory: 0,
  openNewWindow: 0,
  toggleSettings: 0,
  toggleBroadcast: 0,
  cycleTab: [] as number[],
  movePaneFocus: [] as string[],
  toggleFullscreen: 0,
  togglePaneMaximize: 0,
  balanceWorkspace: 0,
  reopenLastClosedSession: 0,
  switchToWorkspace: [] as number[],
  renamePanel: [] as string[],
  readText: 0,
  writeText: [] as string[],
  toggleBlocks: 0,
  blockJumps: [] as number[],
  failureJumps: 0,
};
let moveResult = true;
let paletteOpen = false;
let searchOpen = false;
let contextMenuOpen = false;
let pasteText = "pasted";
let selection: string | null = "selected";

// `@tauri-apps/api/dpi` (loaded via file-drop -> @tauri-apps/api/webview) imports
// helpers like `transformCallback` and `SERIALIZE_TO_IPC_FN` from core, so a
// bare `{ invoke }` mock breaks the import graph. Keep the real exports.
import * as actualCore from "@tauri-apps/api/core";

mock.module("@tauri-apps/api/core", () => ({
  ...actualCore,
  invoke: async () => undefined,
}));
mock.module("@tauri-apps/plugin-clipboard-manager", () => ({
  readText: async () => {
    calls.readText++;
    return pasteText;
  },
  writeText: async (text: string) => {
    calls.writeText.push(text);
  },
}));
mock.module("../sessions", () => ({
  activeSessionEntry: () => entry,
  addPanelWithMode: (...args: unknown[]) => calls.addPanelWithMode.push(args),
  balanceWorkspace: () => {
    calls.balanceWorkspace++;
    return true;
  },
  cycleTab: (delta: number) => calls.cycleTab.push(delta),
  movePaneFocus: (direction: string) => {
    calls.movePaneFocus.push(direction);
    return moveResult;
  },
  toggleFullscreen: () => calls.toggleFullscreen++,
  togglePaneMaximize: () => calls.togglePaneMaximize++,
  reopenLastClosedSession: () => {
    calls.reopenLastClosedSession++;
    return true;
  },
}));
mock.module("../broadcast", () => ({
  toggleBroadcast: () => calls.toggleBroadcast++,
}));
mock.module("../blocks-ui", () => ({
  toggleBlocks: () => calls.toggleBlocks++,
  jumpToAdjacentBlock: (direction: number) => {
    calls.blockJumps.push(direction);
    return true;
  },
  jumpToLastFailure: () => {
    calls.failureJumps++;
    return true;
  },
}));
mock.module("../context-menu", () => ({
  isContextMenuOpen: () => contextMenuOpen,
}));
mock.module("../palette", () => ({ isPaletteOpen: () => paletteOpen }));
mock.module("../search", () => ({ isSearchOpen: () => searchOpen }));
mock.module("../settings-ui", () => ({
  toggleSettings: () => calls.toggleSettings++,
}));
mock.module("../sidebar", () => ({
  switchToWorkspace: (slot: number) => calls.switchToWorkspace.push(slot),
}));
mock.module("../titles", () => ({
  renamePanel: async (panel: { id: string }) => {
    calls.renamePanel.push(panel.id);
  },
}));
mock.module("../windows", () => ({
  openNewWindow: () => calls.openNewWindow++,
}));
mock.module("../open-directory", () => ({
  openDirectory: async () => {
    calls.openDirectory++;
  },
}));

const keyboard = await import("../keyboard");
const settings = await import("../settings");
const state = await import("../state");

let closed = 0;
const entry = {
  terminal: {
    paste: (text: string) => (pasteText = text),
    getSelection: () => selection,
  },
};
const activePanel = {
  id: "panel-1",
  api: { close: () => closed++ },
};

function press(key: string, init: Record<string, unknown> = {}): KeyboardEvent {
  const event = new KeyboardEvent("keydown", {
    key,
    bubbles: true,
    cancelable: true,
    ...init,
  });
  win.dispatchEvent(event);
  return event as unknown as KeyboardEvent;
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

keyboard.setupKeyboard();

beforeEach(async () => {
  calls.addPanelWithMode = [];
  calls.openDirectory = 0;
  calls.openNewWindow = 0;
  calls.toggleSettings = 0;
  calls.toggleBroadcast = 0;
  calls.cycleTab = [];
  calls.movePaneFocus = [];
  calls.toggleFullscreen = 0;
  calls.togglePaneMaximize = 0;
  calls.balanceWorkspace = 0;
  calls.reopenLastClosedSession = 0;
  calls.switchToWorkspace = [];
  calls.renamePanel = [];
  calls.readText = 0;
  calls.writeText = [];
  calls.toggleBlocks = 0;
  calls.blockJumps = [];
  calls.failureJumps = 0;
  moveResult = true;
  paletteOpen = false;
  searchOpen = false;
  contextMenuOpen = false;
  selection = "selected";
  pasteText = "clipboard text";
  closed = 0;
  await settings.updateSettings({ ...settings.DEFAULT_SETTINGS });
  state.setApi({ panels: [], activePanel } as never);
});

describe("app actions", () => {
  test("Ctrl+Shift+T opens the default agent tab", () => {
    const event = press("T", { ctrlKey: true, shiftKey: true });
    expect(event.defaultPrevented).toBe(true);
    expect(calls.addPanelWithMode).toEqual([["opencode"]]);
  });

  test("Ctrl+Shift+O opens a directory", async () => {
    press("O", { ctrlKey: true, shiftKey: true });
    await flush();
    expect(calls.openDirectory).toBe(1);
  });

  test("Ctrl+Shift+N opens a new window", () => {
    press("N", { ctrlKey: true, shiftKey: true });
    expect(calls.openNewWindow).toBe(1);
  });

  test("Ctrl+Shift+W closes the active panel", () => {
    press("W", { ctrlKey: true, shiftKey: true });
    expect(closed).toBe(1);
  });

  test("Ctrl+Shift+Z reopens the last closed session", () => {
    const event = press("Z", { ctrlKey: true, shiftKey: true });
    expect(event.defaultPrevented).toBe(true);
    expect(event.cancelBubble).toBe(true);
    expect(calls.reopenLastClosedSession).toBe(1);
  });

  test("Ctrl+Shift+R renames the active tab", async () => {
    press("R", { ctrlKey: true, shiftKey: true });
    await flush();
    expect(calls.renamePanel).toEqual(["panel-1"]);
  });

  test("Ctrl+, opens settings", () => {
    press(",", { ctrlKey: true });
    expect(calls.toggleSettings).toBe(1);
  });

  test("Ctrl+Shift+B is consumed by the global shortcut handler", () => {
    const event = press("B", { ctrlKey: true, shiftKey: true });
    expect(event.defaultPrevented).toBe(true);
    expect(event.cancelBubble).toBe(true);
  });

  test("unbound / unrelated keys are left alone", () => {
    const event = press("q");
    expect(event.defaultPrevented).toBe(false);
    expect(calls.addPanelWithMode).toEqual([]);
  });
});

describe("clipboard", () => {
  test("Ctrl+Shift+V reads the clipboard and pastes it", async () => {
    const event = press("V", { ctrlKey: true, shiftKey: true });
    expect(event.defaultPrevented).toBe(true);
    await flush();
    expect(calls.readText).toBe(1);
    expect(pasteText).toBe("clipboard text");
  });

  test("Ctrl+Shift+C writes the selection", async () => {
    press("C", { ctrlKey: true, shiftKey: true });
    await flush();
    expect(calls.writeText).toEqual(["selected"]);
  });

  test("Ctrl+Shift+C with no selection falls through to the shell", async () => {
    selection = null;
    const event = press("C", { ctrlKey: true, shiftKey: true });
    await flush();
    expect(event.defaultPrevented).toBe(false);
    expect(calls.writeText).toEqual([]);
  });
});

describe("capture-phase navigation", () => {
  test("Ctrl+2 switches workspace and is consumed", () => {
    const event = press("2", { ctrlKey: true });
    expect(event.defaultPrevented).toBe(true);
    expect(calls.switchToWorkspace).toEqual([2]);
  });

  test("Ctrl+Tab and Ctrl+Shift+Tab cycle tabs", () => {
    press("Tab", { ctrlKey: true });
    press("Tab", { ctrlKey: true, shiftKey: true });
    expect(calls.cycleTab).toEqual([1, -1]);
  });

  test("Ctrl+F toggles fullscreen", () => {
    press("F", { ctrlKey: true });
    expect(calls.toggleFullscreen).toBe(1);
  });

  test("command-block shortcuts toggle, walk and jump to failure", () => {
    const toggle = press("K", { ctrlKey: true, shiftKey: true });
    expect(toggle.defaultPrevented).toBe(true);
    expect(calls.toggleBlocks).toBe(1);

    press("ArrowUp", { ctrlKey: true, shiftKey: true });
    press("ArrowDown", { ctrlKey: true, shiftKey: true });
    expect(calls.blockJumps).toEqual([-1, 1]);

    const failure = press("J", { ctrlKey: true, shiftKey: true });
    expect(failure.defaultPrevented).toBe(true);
    expect(calls.failureJumps).toBe(1);
  });

  test("Ctrl+Shift+M toggles maximize on the active pane", () => {
    const event = press("M", { ctrlKey: true, shiftKey: true });
    expect(event.defaultPrevented).toBe(true);
    expect(calls.togglePaneMaximize).toBe(1);
  });

  test("Ctrl+Shift+L balances the panes", () => {
    const event = press("L", { ctrlKey: true, shiftKey: true });
    expect(event.defaultPrevented).toBe(true);
    expect(event.cancelBubble).toBe(true);
    expect(calls.balanceWorkspace).toBe(1);
  });

  test("focus keys only intercept when an adjacent pane exists", () => {
    const consumed = press("H", { ctrlKey: true });
    expect(consumed.defaultPrevented).toBe(true);
    moveResult = false;
    const passed = press("L", { ctrlKey: true });
    expect(passed.defaultPrevented).toBe(false);
    expect(calls.movePaneFocus).toEqual(["left", "right"]);
  });

  test("zoom shortcuts update the font size", async () => {
    const before = settings.getSettings().fontSize;
    press("=", { ctrlKey: true });
    await flush();
    expect(settings.getSettings().fontSize).toBe(before + 1);
    press("-", { ctrlKey: true });
    await flush();
    expect(settings.getSettings().fontSize).toBe(before);
  });
});

describe("overlay guards", () => {
  test("shortcuts are ignored while the palette is open", () => {
    paletteOpen = true;
    const event = press("T", { ctrlKey: true, shiftKey: true });
    expect(event.defaultPrevented).toBe(false);
    expect(calls.addPanelWithMode).toEqual([]);
  });

  test("shortcuts are ignored while search is open", () => {
    searchOpen = true;
    press("N", { ctrlKey: true, shiftKey: true });
    expect(calls.openNewWindow).toBe(0);
  });

  test("shortcuts are ignored while a context menu is open", () => {
    contextMenuOpen = true;
    press("W", { ctrlKey: true, shiftKey: true });
    expect(closed).toBe(0);
  });

  test("shortcuts are ignored while the settings modal is mounted", () => {
    const backdrop = document.createElement("div");
    backdrop.className = "settings-backdrop";
    document.body.appendChild(backdrop);
    press("T", { ctrlKey: true, shiftKey: true });
    expect(calls.addPanelWithMode).toEqual([]);
    backdrop.remove();
  });
});

describe("zoomBy", () => {
  test("clamps to the configured font-size bounds", async () => {
    await settings.updateSettings({ fontSize: settings.FONT_SIZE_MAX });
    keyboard.zoomBy(1);
    await flush();
    expect(settings.getSettings().fontSize).toBe(settings.FONT_SIZE_MAX);

    await settings.updateSettings({ fontSize: settings.FONT_SIZE_MIN });
    keyboard.zoomBy(-1);
    await flush();
    expect(settings.getSettings().fontSize).toBe(settings.FONT_SIZE_MIN);
  });
});
