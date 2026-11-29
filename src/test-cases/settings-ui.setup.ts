/**
 * Tests for the settings modal (settings-ui.ts): tab navigation, live
 * settings controls, the snippets/custom-agent editors, keybind recording,
 * and the updates tab wired to the updater client.
 */

import { beforeEach, mock } from "bun:test";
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
  "HTMLTextAreaElement",
  "Node",
  "Event",
  "KeyboardEvent",
  "MouseEvent",
  "CustomEvent",
  "getComputedStyle",
]) {
  g[key] = (win as unknown as Record<string, unknown>)[key];
}

export const invoked: Array<{ cmd: string; args: unknown }> = [];
export const testState: { failingCommand?: string; updateInfo: typeof baseUpdateInfo | null } = {
  failingCommand: undefined,
  updateInfo: null as never,
};
mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: unknown) => {
    invoked.push({ cmd, args });
    if (cmd === testState.failingCommand) throw new Error(`${cmd} failed`);
    if (cmd === "list_system_fonts") return ["Maple Mono", "JetBrains Mono"];
    return undefined;
  },
}));
mock.module("@tauri-apps/api/event", () => ({
  listen: async () => () => {},
}));

const baseUpdateInfo = {
  source: "stable",
  currentVersion: "1.0.0",
  latestVersion: "1.2.0",
  publishedAt: "",
  changelog: "New things",
  htmlUrl: "",
  assetName: "app.tar.gz",
  assetUrl: "",
  assetSize: 100,
  installDir: "/opt/hivefield",
  updateAvailable: true,
};
testState.updateInfo = { ...baseUpdateInfo };
mock.module("../updater", () => ({
  checkForUpdates: async () => testState.updateInfo,
  installUpdate: async () => {
    // Simulate the backend landing the new version: the follow-up check
    // reports the running app as current.
    testState.updateInfo = {
      ...baseUpdateInfo,
      currentVersion: "1.2.0",
      updateAvailable: false,
    };
    return { version: "1.2.0", path: "/opt/hivefield" };
  },
  onUpdateProgress: async () => () => {},
  onUpdateDone: async () => () => {},
}));

export const settingsUi = await import("../settings-ui");
export const settings = await import("../settings");

export const overlay = (): HTMLElement | null => document.querySelector(".settings-backdrop");
export const rows = (): HTMLElement[] => Array.from(document.querySelectorAll(".settings-row"));

export function rowByLabel(label: string): HTMLElement {
  const row = rows().find((r) => r.querySelector(".settings-label")?.textContent?.trim() === label);
  if (!row) throw new Error(`no settings row labelled ${label}`);
  return row;
}

export function tab(id: string): HTMLButtonElement {
  return document.querySelector<HTMLButtonElement>(`.settings-tab[data-tab="${id}"]`)!;
}

export function press(key: string, init: Record<string, unknown> = {}): KeyboardEvent {
  const event = new KeyboardEvent("keydown", {
    key,
    bubbles: true,
    cancelable: true,
    ...init,
  });
  document.dispatchEvent(event);
  return event as unknown as KeyboardEvent;
}

export const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(async () => {
  await settings.updateSettings({ ...settings.DEFAULT_SETTINGS });
  testState.updateInfo = { ...baseUpdateInfo };
  testState.failingCommand = undefined;
  // The overlay is built once and detached while closed; keep it mounted so
  // per-test transient UI state (the keybind filter) can be reset.
  settingsUi.openSettings();
  const search = document.querySelector<HTMLInputElement>(".settings-keybind-search");
  if (search?.value) {
    search.value = "";
    search.dispatchEvent(new Event("input", { bubbles: true }));
  }
});
