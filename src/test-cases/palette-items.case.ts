/**
 * Tests for the command palette's item list (palette-items.ts), focused on the
 * broadcast toggle action. Every app dependency is replaced with a stub so
 * building the list never touches terminals, settings files, or the Tauri IPC.
 */

import { describe, expect, mock, test } from "bun:test";

let broadcasting = false;
const toggles: boolean[] = [];

mock.module("@tauri-apps/api/core", () => ({
  invoke: async () => undefined,
}));
mock.module("../agents", () => ({
  isKnownModeAll: () => true,
  modeIconAll: () => "✦",
}));
mock.module("../broadcast", () => ({
  isBroadcasting: () => broadcasting,
  toggleBroadcast: () => {
    broadcasting = !broadcasting;
    toggles.push(broadcasting);
    return broadcasting;
  },
}));
mock.module("../diagnostics", () => ({ copyDiagnostics: async () => {} }));
mock.module("../modes", () => ({
  customs: () => [],
  DEFAULT_MODE: "opencode",
  defaultMode: () => "opencode",
  sessionModes: () => [],
}));
mock.module("../open-directory", () => ({ openDirectory: async () => {} }));
mock.module("../palette", () => ({ openPaletteWith: () => {} }));
mock.module("../search", () => ({ openSearch: () => {} }));
mock.module("../sessions", () => ({
  activeSessionEntry: () => undefined,
  addPanelWithMode: () => {},
  cycleTab: () => {},
  isFullscreen: () => false,
  isPaneMaximized: () => false,
  movePaneFocus: () => {},
  reopenLastClosedSession: () => true,
  shortLabel: (value: string) => value,
  toggleFullscreen: () => {},
  togglePaneMaximize: () => {},
}));
mock.module("../settings", () => ({
  getSettings: () => ({
    keybinds: { broadcastToggle: "Ctrl+Shift+B", reopenSession: "Ctrl+Shift+Z" },
    promptSnippets: [],
  }),
}));
mock.module("../settings-ui", () => ({
  openSettings: () => {},
  toggleSettings: () => {},
}));
mock.module("../sidebar", () => ({
  renameWorkspacePrompt: async () => {},
  switchToWorkspace: () => {},
}));
mock.module("../snippets", () => ({ snippetPickerItems: () => [] }));
mock.module("../state", () => ({
  getApi: () => ({ panels: [], activePanel: undefined }),
  isPanelActive: () => false,
  panelToSession: new Map(),
  sessions: new Map(),
}));
mock.module("../titles", () => ({ renamePanel: async () => {} }));
mock.module("../windows", () => ({ openNewWindow: () => {} }));
mock.module("../workspace", () => ({
  getCurrentSlot: () => 1,
  getWorkspaceSlots: () => [],
}));

const { buildPaletteItems } = await import("../palette-items");

describe("broadcast palette action", () => {
  test("offers a toggle in the Actions group with the broadcast shortcut", () => {
    broadcasting = false;
    const item = buildPaletteItems().find(
      (entry) => entry.label === "Broadcast input to all panes",
    );
    expect(item).toBeDefined();
    expect(item?.group).toBe("Actions");
    expect(item?.detail).toBe("Ctrl+Shift+B");
    expect(item?.icon).toBe("⤳");
  });

  test("running the action toggles broadcast", () => {
    broadcasting = false;
    toggles.length = 0;
    const item = buildPaletteItems().find(
      (entry) => entry.label === "Broadcast input to all panes",
    );
    item?.run();
    expect(toggles).toEqual([true]);
  });

  test("shows a stop label while broadcasting", () => {
    broadcasting = true;
    const item = buildPaletteItems().find((entry) => entry.label === "Stop broadcasting input");
    expect(item).toBeDefined();
    expect(item?.run).toBeFunction();
    broadcasting = false;
  });
});

describe("reopen session palette action", () => {
  test("offers reopening the last closed session with its shortcut", () => {
    const item = buildPaletteItems().find((entry) => entry.label === "Reopen last closed session");
    expect(item).toBeDefined();
    expect(item?.group).toBe("Actions");
    expect(item?.detail).toBe("Ctrl+Shift+Z");
    expect(item?.icon).toBe("↺");
  });
});
