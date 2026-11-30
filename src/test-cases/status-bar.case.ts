/**
 * Tests for the broadcast status bar (status-bar.ts): the toggle button,
 * active-session mode icon/title, keybind hint, and the visible/active
 * classes driven by the broadcast state.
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

mock.module("@tauri-apps/api/core", () => ({
  invoke: async () => undefined,
}));

const statusBar = await import("../status-bar");
const broadcast = await import("../broadcast");
const state = await import("../state");
const { DEFAULT_SETTINGS, updateSettings } = await import("../settings");

function makePanel(id: string, title: string, mode = "opencode") {
  return {
    id,
    title,
    api: { getParameters: () => ({ mode }) },
  };
}

function resetDom(): HTMLElement {
  document.body.replaceChildren();
  const bar = document.createElement("div");
  bar.id = "status-bar";
  document.body.appendChild(bar);
  return bar;
}

beforeEach(async () => {
  if (broadcast.isBroadcasting()) broadcast.toggleBroadcast();
  resetDom();
  state.panelStatus.clear();
  state.setApi({ panels: [], activePanel: undefined } as never);
  await updateSettings({ ...DEFAULT_SETTINGS });
});

describe("initStatusBar", () => {
  test("throws when the DOM has no status-bar element", () => {
    document.getElementById("status-bar")?.remove();
    expect(() => statusBar.initStatusBar()).toThrow("status-bar element not found");
  });

  test("builds the toggle, session area and keybind hint", () => {
    const bar = statusBar.initStatusBar();
    expect(bar.id).toBe("status-bar");
    const toggle = bar.querySelector<HTMLButtonElement>(".status-bar-toggle")!;
    expect(toggle.textContent).toBe("⤳All panes");
    expect(bar.querySelector(".status-bar-separator")).not.toBeNull();
    expect(bar.querySelector(".status-bar-session-icon")).not.toBeNull();
    expect(bar.querySelector(".status-bar-session-title")?.textContent).toBe("no session");
    expect(bar.querySelector(".status-bar-hint kbd")?.textContent).toBe("Ctrl+Shift+B");
    expect(bar.classList.contains("visible")).toBe(false);
  });

  test("shows the active session's mode icon and clean title", () => {
    const panel = makePanel("panel-1", "● build", "codex");
    state.setApi({ panels: [panel], activePanel: panel } as never);
    state.panelStatus.set("panel-1", {
      baseTitle: "● run tests",
      indicator: "",
      userTitle: false,
      preRenameTitle: undefined,
      notified: false,
    });
    const bar = statusBar.initStatusBar();
    expect(bar.querySelector(".status-bar-session-icon")?.textContent).toBe(
      // The Codex icon from the agent registry.
      "◈",
    );
    expect(bar.querySelector(".status-bar-session-title")?.textContent).toBe("run tests");
  });

  test("falls back to the panel title when no status exists", () => {
    const panel = makePanel("panel-1", "shell", "raw");
    state.setApi({ panels: [panel], activePanel: panel } as never);
    const bar = statusBar.initStatusBar();
    expect(bar.querySelector(".status-bar-session-title")?.textContent).toBe("shell");
  });

  test("clicking the toggle flips broadcast and shows/hides the bar", () => {
    const bar = statusBar.initStatusBar();
    const toggle = bar.querySelector<HTMLButtonElement>(".status-bar-toggle")!;
    toggle.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(broadcast.isBroadcasting()).toBe(true);
    expect(toggle.classList.contains("active")).toBe(true);
    expect(bar.classList.contains("visible")).toBe(true);

    toggle.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(broadcast.isBroadcasting()).toBe(false);
    expect(toggle.classList.contains("active")).toBe(false);
    expect(bar.classList.contains("visible")).toBe(false);
  });

  test("an external broadcast change updates the toggle and visibility", () => {
    const bar = statusBar.initStatusBar();
    broadcast.toggleBroadcast();
    expect(bar.classList.contains("visible")).toBe(true);
    expect(bar.querySelector(".status-bar-toggle")?.classList.contains("active")).toBe(true);
  });
});

describe("refreshStatusBar", () => {
  test("re-renders the active session after the panel changes", () => {
    const bar = statusBar.initStatusBar();
    const panel = makePanel("panel-2", "vim", "raw");
    state.setApi({ panels: [panel], activePanel: panel } as never);
    statusBar.refreshStatusBar();
    expect(bar.querySelector(".status-bar-session-title")?.textContent).toBe("vim");
    expect(bar.querySelector(".status-bar-session-icon")?.textContent).toBe("$");
  });

  test("switching back to no active panel shows the placeholder", () => {
    const panel = makePanel("panel-2", "vim", "raw");
    state.setApi({ panels: [panel], activePanel: panel } as never);
    const bar = statusBar.initStatusBar();
    state.setApi({ panels: [], activePanel: undefined } as never);
    statusBar.refreshStatusBar();
    expect(bar.querySelector(".status-bar-session-title")?.textContent).toBe("no session");
    expect(bar.querySelector(".status-bar-session-icon")?.textContent).toBe("");
  });

  test("the hint follows a rebound broadcast shortcut", async () => {
    const bar = statusBar.initStatusBar();
    const settings = await import("../settings");
    await updateSettings({
      keybinds: { ...settings.getSettings().keybinds, broadcastToggle: "Ctrl+Alt+B" },
    });
    statusBar.refreshStatusBar();
    expect(bar.querySelector(".status-bar-hint kbd")?.textContent).toBe("Ctrl+Alt+B");
  });

  test("refreshes that change nothing reuse the toggle and hint nodes", () => {
    const bar = statusBar.initStatusBar();
    const toggle = bar.querySelector<HTMLButtonElement>(".status-bar-toggle")!;
    const icon = toggle.querySelector(".status-bar-toggle-icon");
    const kbd = bar.querySelector(".status-bar-hint kbd");

    statusBar.refreshStatusBar();
    statusBar.refreshStatusBar();

    expect(toggle.querySelector(".status-bar-toggle-icon")).toBe(icon);
    expect(bar.querySelector(".status-bar-hint kbd")).toBe(kbd);
  });
});
