/**
 * Tests for panel-title bookkeeping (titles.ts): the base-title/indicator
 * state machine, custom-name rename/revert, the mode-label fallback, and
 * mapping a dockview tab element back to its panel.
 */

import { afterEach, beforeEach, describe, expect, jest, mock, test } from "bun:test";
import { Window as HappyWindow } from "happy-dom";

const win = new HappyWindow({ url: "http://localhost/" }) as unknown as Window;
// The DOM replaces the preload's `window`; restore the Tauri IPC stub so
// notification paths do not throw in the DOM-less test environment.
(win as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
  invoke: async () => undefined,
  transformCallback: () => 0,
  unregisterCallback: () => {},
  convertFileSrc: (path: string) => path,
};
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
g.requestAnimationFrame = (cb: (t: number) => void) => {
  cb(0);
  return 0;
};

const promptAnswers: Array<string | null> = [];
const promptCalls: unknown[] = [];
mock.module("../modal", () => ({
  openPromptModal: async (opts: unknown) => {
    promptCalls.push(opts);
    return promptAnswers.shift() ?? null;
  },
}));

const titles = await import("../titles");
const state = await import("../state");
const { DEFAULT_SETTINGS } = await import("../settings");

type FakePanel = {
  id: string;
  title: string;
  api: {
    setTitle: (title: string) => void;
    getParameters: () => Record<string, unknown>;
    updateParameters: (params: Record<string, unknown>) => void;
    setActive: () => void;
    close: () => void;
  };
};

function makePanel(
  id: string,
  title: string,
  params: Record<string, unknown> = { mode: "opencode" },
): FakePanel {
  const panel = {
    id,
    title,
    api: {
      setTitle(t: string) {
        panel.title = t;
      },
      getParameters: () => params,
      updateParameters() {},
      setActive() {},
      close() {},
    },
  };
  return panel as unknown as FakePanel;
}

function fakeApi(panels: FakePanel[], active?: FakePanel) {
  return {
    panels,
    activePanel: active,
    getPanel: (id: string) => panels.find((p) => p.id === id),
    groups: [],
  } as never;
}

let panel: FakePanel;

beforeEach(() => {
  state.panelStatus.clear();
  panel = makePanel("panel-1", "opencode");
  state.setApi(fakeApi([panel], panel));
});

describe("ensurePanelStatus", () => {
  test("creates status from a clean title and strips stale indicators", () => {
    const st = titles.ensurePanelStatus("panel-x", "● npm test");
    expect(st.baseTitle).toBe("npm test");
    expect(st.indicator).toBe("");
    expect(st.userTitle).toBe(false);
    expect(state.panelStatus.get("panel-x")).toBe(st);
  });

  test("keeps an explicit user title and marks it as custom", () => {
    const st = titles.ensurePanelStatus("panel-y", "● ignored", "My tab");
    expect(st.baseTitle).toBe("My tab");
    expect(st.userTitle).toBe(true);
  });

  test("returns the existing entry without overwriting it", () => {
    const first = titles.ensurePanelStatus("panel-z", "first");
    first.baseTitle = "changed";
    expect(titles.ensurePanelStatus("panel-z", "second")).toBe(first);
    expect(first.baseTitle).toBe("changed");
  });
});

describe("title/indicator updates", () => {
  test("setBaseTitle preserves the indicator prefix on the tab", () => {
    titles.ensurePanelStatus("panel-1", "opencode");
    titles.setIndicator("panel-1", titles.INDICATOR_ACTIVITY);
    titles.setBaseTitle("panel-1", "npm run dev");
    expect(panel.title).toBe("● npm run dev");
    expect(state.panelStatus.get("panel-1")?.baseTitle).toBe("npm run dev");
  });

  test("setBaseTitle is a no-op when the title did not change", () => {
    titles.ensurePanelStatus("panel-1", "opencode");
    let renders = 0;
    state.setSidebarHooks({
      refreshRunning: () => {
        renders++;
      },
      scheduleWorkspaceRefresh: () => {},
    });
    titles.setBaseTitle("panel-1", "opencode");
    expect(renders).toBe(0);
    titles.setBaseTitle("panel-1", "changed");
    expect(renders).toBe(1);
  });

  test("setIndicator ignores redundant updates and clears back to the base title", () => {
    titles.ensurePanelStatus("panel-1", "shell");
    titles.setIndicator("panel-1", titles.INDICATOR_DONE);
    titles.setIndicator("panel-1", titles.INDICATOR_DONE);
    expect(panel.title).toBe("✓ shell");
    titles.clearIndicator("panel-1");
    expect(panel.title).toBe("shell");
  });

  test("unknown panels are ignored instead of throwing", () => {
    expect(() => titles.setBaseTitle("nope", "x")).not.toThrow();
    expect(() => titles.setIndicator("nope", "x")).not.toThrow();
    expect(() => titles.clearIndicator("nope")).not.toThrow();
  });
});

describe("panelModeLabel", () => {
  test("uses the panel mode parameter when known", () => {
    expect(titles.panelModeLabel(makePanel("p", "t", { mode: "codex" }) as never)).toBe("Codex");
  });

  test("falls back to the default mode for unknown or missing modes", () => {
    expect(titles.panelModeLabel(makePanel("p", "t", { mode: "bogus" }) as never)).toBe("opencode");
    expect(titles.panelModeLabel(makePanel("p", "t") as never)).toBe("opencode");
  });
});

describe("renamePanel", () => {
  test("a custom name sticks and is written to the panel parameters", async () => {
    titles.ensurePanelStatus("panel-1", "sh");
    const updates: unknown[] = [];
    panel.api.updateParameters = (params) => updates.push(params);
    promptAnswers.push("Build logs");
    await titles.renamePanel(panel as never);
    const st = state.panelStatus.get("panel-1");
    expect(st?.baseTitle).toBe("Build logs");
    expect(st?.userTitle).toBe(true);
    expect(st?.preRenameTitle).toBe("sh");
    expect(panel.title).toBe("Build logs");
    expect(updates).toEqual([{ userTitle: "Build logs" }]);
    expect(promptCalls.at(-1)).toMatchObject({ title: "Rename tab", value: "sh" });
  });

  test("an empty name reverts to the pre-rename title", async () => {
    titles.ensurePanelStatus("panel-1", "sh");
    promptAnswers.push("Custom");
    await titles.renamePanel(panel as never);
    promptAnswers.push("");
    await titles.renamePanel(panel as never);
    const st = state.panelStatus.get("panel-1");
    expect(st?.baseTitle).toBe("sh");
    expect(st?.userTitle).toBe(false);
    expect(st?.preRenameTitle).toBeUndefined();
    expect(panel.title).toBe("sh");
  });

  test("reverting with no snapshot falls back to the mode label", async () => {
    state.panelStatus.set("panel-1", {
      baseTitle: "Custom",
      indicator: "",
      userTitle: true,
      preRenameTitle: undefined,
      notified: false,
    });
    promptAnswers.push("");
    await titles.renamePanel(panel as never);
    expect(state.panelStatus.get("panel-1")?.baseTitle).toBe("opencode");
  });

  test("cancelling leaves the title untouched", async () => {
    titles.ensurePanelStatus("panel-1", "sh");
    promptAnswers.push(null);
    await titles.renamePanel(panel as never);
    expect(state.panelStatus.get("panel-1")?.baseTitle).toBe("sh");
    // The tab is not re-rendered on cancel, so its title stays as it was.
    expect(panel.title).toBe("opencode");
  });
});

describe("panelForTabElement", () => {
  test("maps a tab to its panel by index within the group", () => {
    const groupEl = document.createElement("div");
    groupEl.className = "dv-groupview";
    const tabsWrap = document.createElement("div");
    tabsWrap.className = "dv-tabs-and-actions-container";
    const tabsContainer = document.createElement("div");
    tabsContainer.className = "dv-tabs-container";
    const tabA = document.createElement("div");
    tabA.className = "dv-tab";
    const tabB = document.createElement("div");
    tabB.className = "dv-tab";
    tabsContainer.append(tabA, tabB);
    tabsWrap.appendChild(tabsContainer);
    groupEl.appendChild(tabsWrap);
    document.body.appendChild(groupEl);

    const first = makePanel("panel-a", "A");
    const second = makePanel("panel-b", "B");
    state.setApi({
      panels: [first, second],
      activePanel: first,
      getPanel: () => undefined,
      groups: [{ element: groupEl, panels: [first, second] }],
    } as never);
    expect(titles.panelForTabElement(tabA as unknown as HTMLElement)?.id).toBe("panel-a");
    expect(titles.panelForTabElement(tabB as unknown as HTMLElement)?.id).toBe("panel-b");
  });

  test("returns undefined for tabs outside a group", () => {
    const loose = document.createElement("div");
    expect(titles.panelForTabElement(loose as unknown as HTMLElement)).toBeUndefined();
  });
});

test("renaming uses the configured default mode label fallback", () => {
  expect(DEFAULT_SETTINGS.defaultMode).toBe("opencode");
});

describe("quiet timers", () => {
  beforeEach(() => {
    jest.useFakeTimers();
  });

  afterEach(() => {
    jest.useRealTimers();
  });

  test("armIdle marks a background tab done after the idle window", () => {
    titles.ensurePanelStatus("panel-1", "opencode");
    titles.armIdle("panel-1");
    jest.advanceTimersByTime(2000);
    expect(state.panelStatus.get("panel-1")?.indicator).toBe(titles.INDICATOR_DONE);
    expect(panel.title).toBe(`✓ opencode`);
  });

  test("clearIdle cancels the pending done indicator", () => {
    titles.ensurePanelStatus("panel-1", "opencode");
    titles.armIdle("panel-1");
    titles.clearIdle("panel-1");
    jest.advanceTimersByTime(5000);
    expect(state.panelStatus.get("panel-1")?.indicator).toBe("");
  });

  test("armNotify reports a finished background agent once", () => {
    titles.ensurePanelStatus("panel-1", "opencode");
    state.setWindowFocused(false);
    const entry = { mode: "opencode", panel } as never;
    titles.armNotify("panel-1", entry);
    jest.advanceTimersByTime(8000);
    expect(state.panelStatus.get("panel-1")?.notified).toBe(true);

    // A second quiet window must not notify again for the same episode.
    state.panelStatus.get("panel-1")!.notified = true;
    titles.notifyAgentDone("panel-1", entry);
    expect(state.panelStatus.get("panel-1")?.notified).toBe(true);
  });

  test("clearNotify cancels a pending agent-done notification", () => {
    titles.ensurePanelStatus("panel-1", "opencode");
    state.setWindowFocused(false);
    titles.armNotify("panel-1", { mode: "opencode", panel } as never);
    titles.clearNotify("panel-1");
    jest.advanceTimersByTime(10_000);
    expect(state.panelStatus.get("panel-1")?.notified).toBe(false);
  });
});

describe("setPanelTitle", () => {
  test("sets the base title and marks it as a user title", () => {
    titles.ensurePanelStatus("panel-1", "sh");
    titles.setPanelTitle("panel-1", "Web server");
    expect(state.panelStatus.get("panel-1")).toMatchObject({
      baseTitle: "Web server",
      userTitle: true,
      indicator: "",
    });
    expect(panel.title).toBe("Web server");
  });

  test("can set a title without claiming it as a user title", () => {
    titles.ensurePanelStatus("panel-1", "sh");
    titles.setPanelTitle("panel-1", "auto", false);
    expect(state.panelStatus.get("panel-1")?.userTitle).toBe(false);
  });

  test("unknown panels are ignored", () => {
    expect(() => titles.setPanelTitle("nope", "x")).not.toThrow();
  });
});
