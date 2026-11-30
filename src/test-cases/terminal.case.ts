/**
 * DOM-free-ish tests for the terminal plumbing that terminal.test.ts does not
 * cover: font loading, option/theme application, link handling, terminal
 * construction, resize gating, and cursor-focus reconciliation.
 *
 * xterm itself is replaced with a stub so the tests stay fast and don't need
 * a real canvas/DOM renderer.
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

class FakeTerminal {
  options: Record<string, unknown> = {};
  unicode = { activeVersion: "6" };
  element: HTMLElement | undefined;
  buffer = { active: { viewportY: 0, baseY: 0 } };
  cols = 80;
  rows = 24;
  addons: unknown[] = [];
  written: string[] = [];
  scrolls = 0;
  focuses = 0;
  blurs = 0;
  disposed = false;
  onBellHandler: (() => void) | undefined;

  loadAddon(addon: unknown): void {
    this.addons.push(addon);
  }
  onBell(handler: () => void): void {
    this.onBellHandler = handler;
  }
  write(data: string, callback?: () => void): void {
    this.written.push(data);
    callback?.();
  }
  scrollToBottom(): void {
    this.scrolls++;
  }
  focus(): void {
    this.focuses++;
  }
  blur(): void {
    this.blurs++;
  }
  dispose(): void {
    this.disposed = true;
  }
}

class FakeFitAddon {
  fits = 0;
  onFit: (() => void) | undefined;
  fit(): void {
    this.fits++;
    this.onFit?.();
  }
}
class FakeSearchAddon {
  constructor(public options: unknown) {}
}
class FakeUnicodeAddon {}

mock.module("@xterm/xterm", () => ({ Terminal: FakeTerminal }));
mock.module("@xterm/addon-fit", () => ({ FitAddon: FakeFitAddon }));
mock.module("@xterm/addon-search", () => ({ SearchAddon: FakeSearchAddon }));
mock.module("@xterm/addon-unicode11", () => ({ Unicode11Addon: FakeUnicodeAddon }));

const invoked: Array<{ cmd: string; args: unknown }> = [];
mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: unknown) => {
    invoked.push({ cmd, args });
    return undefined;
  },
}));

const bells: Array<{ terminal: unknown }> = [];
mock.module("../bell", () => ({
  handleBell: (terminal: unknown) => {
    bells.push({ terminal });
  },
}));

interface TestSettings {
  theme: string;
  backgroundOpacity: number;
  fontFamily: string;
  fontSize: number;
  lineHeight: number;
  letterSpacing: number;
  fontWeight: string;
  fontWeightBold: string;
  minimumContrastRatio: number;
  cursorBlink: boolean;
  unicodeVersion: string;
  fontLigatures: boolean;
  reduceMotion: boolean;
  alwaysShowFocus: boolean;
  reduceTransparency: boolean;
}

let settings: TestSettings;
mock.module("../settings", () => ({
  getSettings: () => settings,
}));

let api: Record<string, unknown> | undefined;
const panelToSession = new Map<string, number>();
const sessions = new Map<number, { terminal: FakeTerminal }>();
mock.module("../state", () => ({
  getApi: () => api,
  panelToSession,
  sessions,
}));

const terminal = await import("../terminal");

function freshSettings(overrides: Partial<TestSettings> = {}): TestSettings {
  return {
    theme: "catppuccin-mocha",
    backgroundOpacity: 1,
    fontFamily: "Test Mono",
    fontSize: 14,
    lineHeight: 1.2,
    letterSpacing: 0,
    fontWeight: "normal",
    fontWeightBold: "bold",
    minimumContrastRatio: 1,
    cursorBlink: true,
    unicodeVersion: "11",
    fontLigatures: true,
    reduceMotion: false,
    alwaysShowFocus: false,
    reduceTransparency: false,
    ...overrides,
  };
}

beforeEach(() => {
  settings = freshSettings();
  api = undefined;
  panelToSession.clear();
  sessions.clear();
  invoked.length = 0;
  bells.length = 0;
  document.body.replaceChildren();
});

describe("font loading", () => {
  test("marks a font ready when the FontFace API loads it", async () => {
    const loads: string[] = [];
    let ready = 0;
    Object.defineProperty(document, "fonts", {
      configurable: true,
      value: {
        load: async (font: string) => {
          loads.push(font);
          return [];
        },
        get ready() {
          ready++;
          return Promise.resolve();
        },
      },
    });
    settings = freshSettings({ fontFamily: "Loadable Mono", fontSize: 15 });

    await terminal.ensureTerminalFont();
    expect(loads).toEqual(['15px "Loadable Mono"']);
    expect(ready).toBeGreaterThan(0);
    expect(terminal.terminalFontReady()).toBe(true);

    // Second call is a cache hit and does not touch the font API again.
    await terminal.ensureTerminalFont();
    expect(loads).toHaveLength(1);
  });

  test("marks a font ready when no FontFace API exists", async () => {
    Object.defineProperty(document, "fonts", { configurable: true, value: undefined });
    settings = freshSettings({ fontFamily: "No API Mono" });
    await terminal.ensureTerminalFont();
    expect(terminal.terminalFontReady()).toBe(true);
  });

  test("does not mark a font ready when loading fails", async () => {
    Object.defineProperty(document, "fonts", {
      configurable: true,
      value: {
        load: async () => {
          throw new Error("font missing");
        },
        ready: Promise.resolve(),
      },
    });
    settings = freshSettings({ fontFamily: "Missing Mono" });
    await terminal.ensureTerminalFont();
    expect(terminal.terminalFontReady()).toBe(false);
  });

  test("reports not-ready for a setting that was never loaded", () => {
    settings = freshSettings({ fontFamily: "Unknown Mono", fontSize: 33 });
    expect(terminal.terminalFontReady()).toBe(false);
  });
});

describe("applyTerminalSettings", () => {
  test("pushes every visual setting into xterm", () => {
    settings = freshSettings({
      theme: "catppuccin-mocha",
      backgroundOpacity: 1,
      fontFamily: "Maple Mono",
      fontSize: 17,
      lineHeight: 1.4,
      letterSpacing: 0.5,
      fontWeight: "bold",
      fontWeightBold: "normal",
      minimumContrastRatio: 4.5,
      cursorBlink: false,
      unicodeVersion: "6",
    });
    const term = new FakeTerminal();
    terminal.applyTerminalSettings(term as never, settings as never);

    expect(term.options).toMatchObject({
      fontFamily: "Maple Mono",
      fontSize: 17,
      lineHeight: 1.4,
      letterSpacing: 0.5,
      fontWeight: "bold",
      fontWeightBold: "normal",
      minimumContrastRatio: 4.5,
      cursorBlink: false,
    });
    expect(term.unicode.activeVersion).toBe("6");
    // Fully opaque: the theme's hex background is used verbatim.
    expect((term.options.theme as { background: string }).background).toMatch(/^#[0-9a-f]{6}$/i);
  });

  test("bakes transparency into the terminal background", () => {
    settings = freshSettings({ backgroundOpacity: 0.5 });
    const term = new FakeTerminal();
    terminal.applyTerminalSettings(term as never, settings as never);
    expect((term.options.theme as { background: string }).background).toMatch(
      /^rgba\(\d+, \d+, \d+, 0\.5\)$/,
    );
  });

  test("reduce transparency keeps the terminal background opaque", () => {
    settings = freshSettings({ backgroundOpacity: 0.5, reduceTransparency: true });
    const term = new FakeTerminal();
    terminal.applyTerminalSettings(term as never, settings as never);
    expect((term.options.theme as { background: string }).background).toMatch(/^#[0-9a-f]{6}$/i);
  });

  test("sets ligature features only once the terminal is attached", () => {
    const term = new FakeTerminal();
    terminal.applyFontLigatures(term as never, true);
    expect(term.element?.style.fontFeatureSettings).toBeUndefined();

    term.element = document.createElement("div");
    terminal.applyFontLigatures(term as never, true);
    expect(term.element.style.fontFeatureSettings).toBe('"calt" 1, "liga" 1, "clig" 1');
    terminal.applyFontLigatures(term as never, false);
    expect(term.element.style.fontFeatureSettings).toBe("normal");
  });
});

describe("applyUiTheme", () => {
  test("sets the chrome variables and dockview theme", () => {
    const updates: unknown[] = [];
    api = { updateOptions: (options: unknown) => updates.push(options) };
    settings = freshSettings({ theme: "catppuccin-mocha", backgroundOpacity: 0.8 });

    terminal.applyUiTheme(settings as never);
    const root = document.documentElement;
    expect(root.style.getPropertyValue("--hf-base")).not.toBe("");
    expect(root.style.getPropertyValue("--hf-terminal-bg")).toMatch(/^rgba\(/);
    expect(root.dataset.transparent).toBe("true");
    expect(root.dataset.theme).toBe("catppuccin-mocha");
    expect(updates).toHaveLength(1);
  });

  test("clears transparency for an opaque background and tolerates no layout", () => {
    settings = freshSettings({ theme: "catppuccin-mocha", backgroundOpacity: 1 });
    terminal.applyUiTheme(settings as never);
    expect(document.documentElement.dataset.transparent).toBeUndefined();
    expect(document.documentElement.style.getPropertyValue("--hf-terminal-bg")).toMatch(
      /^#[0-9a-f]{6}$/i,
    );
  });

  test("exposes accessibility flags and reduce-transparency override", () => {
    const root = document.documentElement;
    settings = freshSettings({
      theme: "high-contrast-dark",
      backgroundOpacity: 0.5,
      reduceMotion: true,
      alwaysShowFocus: true,
      reduceTransparency: true,
    });
    terminal.applyUiTheme(settings as never);
    expect(root.dataset.reduceMotion).toBe("true");
    expect(root.dataset.alwaysShowFocus).toBe("true");
    expect(root.dataset.transparent).toBeUndefined();
    expect(root.style.getPropertyValue("--hf-terminal-bg")).toMatch(/^#[0-9a-f]{6}$/i);

    settings = freshSettings();
    terminal.applyUiTheme(settings as never);
    expect(root.dataset.reduceMotion).toBeUndefined();
    expect(root.dataset.alwaysShowFocus).toBeUndefined();
  });
});

describe("createTerminal", () => {
  test("loads addons, wires links and bell, and applies settings", async () => {
    Object.defineProperty(document, "fonts", { configurable: true, value: undefined });
    settings = freshSettings({ fontFamily: "Created Mono" });
    const { terminal: term, fitAddon, searchAddon } = terminal.createTerminal();
    const fake = term as unknown as FakeTerminal;

    expect(term).toBeInstanceOf(FakeTerminal);
    expect(fake.addons).toHaveLength(3);
    expect(fitAddon).toBeInstanceOf(FakeFitAddon);
    expect(searchAddon).toBeInstanceOf(FakeSearchAddon);
    expect((term.options.theme as { background: string }).background).toMatch(/^#/);
    expect(term.unicode.activeVersion).toBe("11");

    const link = term.options.linkHandler as unknown as {
      activate: (event: MouseEvent, text: string) => void;
      hover: (event: MouseEvent, text: string) => void;
      leave: () => void;
    };
    // Without Ctrl/Cmd the click is left to xterm.
    link.activate(new MouseEvent("click"), "https://example.com");
    await Promise.resolve();
    expect(invoked).toHaveLength(0);

    fake.element = document.createElement("div");
    const ctrlClick = new MouseEvent("click", { ctrlKey: true, cancelable: true });
    link.activate(ctrlClick, "https://example.com");
    expect(ctrlClick.defaultPrevented).toBe(true);
    await Promise.resolve();
    expect(invoked).toEqual([{ cmd: "open_url", args: { url: "https://example.com" } }]);

    link.hover(new MouseEvent("mousemove"), "https://example.com");
    expect(fake.element.querySelector(".xterm-hover")?.textContent).toBe("Ctrl+click to open");
    link.hover(new MouseEvent("mousemove"), "mailto:me@example.com");
    expect(fake.element.querySelectorAll(".xterm-hover")).toHaveLength(1);
    expect(fake.element.querySelector(".xterm-hover")?.textContent).toBe("Ctrl+click to compose");
    link.leave();
    expect(fake.element.querySelector(".xterm-hover")).toBeNull();

    fake.onBellHandler?.();
    expect(bells).toEqual([{ terminal: term }]);
  });

  test("hover is a no-op before the terminal is attached", () => {
    settings = freshSettings({ fontFamily: "Detached Mono" });
    const { terminal: term } = terminal.createTerminal();
    const link = term.options.linkHandler as unknown as {
      hover: (event: MouseEvent, text: string) => void;
    };
    expect(() => link.hover(new MouseEvent("mousemove"), "https://example.com")).not.toThrow();
  });
});

describe("syncSize", () => {
  async function markFontLoaded(): Promise<void> {
    Object.defineProperty(document, "fonts", { configurable: true, value: undefined });
    settings = freshSettings();
    await terminal.ensureTerminalFont();
  }

  test("refuses detached, zero-size, and not-yet-loaded terminals", async () => {
    const term = new FakeTerminal();
    const fit = new FakeFitAddon();
    expect(terminal.syncSize(1, fit as never, term as never)).toBe(false);

    term.element = document.createElement("div");
    term.element.getBoundingClientRect = () => ({ width: 0, height: 0 }) as DOMRect;
    expect(terminal.syncSize(1, fit as never, term as never)).toBe(false);

    settings = freshSettings({ fontFamily: "Not Loaded Mono", fontSize: 44 });
    term.element.getBoundingClientRect = () => ({ width: 800, height: 600 }) as DOMRect;
    expect(terminal.syncSize(1, fit as never, term as never)).toBe(false);
    expect(fit.fits).toBe(0);
  });

  test("fits, records the PTY size and follows the bottom", async () => {
    await markFontLoaded();
    const term = new FakeTerminal();
    term.element = document.createElement("div");
    term.element.getBoundingClientRect = () => ({ width: 800, height: 600 }) as DOMRect;
    term.buffer.active = { viewportY: 10, baseY: 10 };
    term.cols = 120;
    term.rows = 40;
    const fit = new FakeFitAddon();

    expect(terminal.syncSize(9, fit as never, term as never)).toBe(true);
    expect(fit.fits).toBe(1);
    expect(term.scrolls).toBe(1);
    expect(invoked).toEqual([{ cmd: "pty_resize", args: { sessionId: 9, cols: 120, rows: 40 } }]);
  });

  test("does not snap a user reading scrollback", async () => {
    await markFontLoaded();
    const term = new FakeTerminal();
    term.element = document.createElement("div");
    term.element.getBoundingClientRect = () => ({ width: 800, height: 600 }) as DOMRect;
    term.buffer.active = { viewportY: 2, baseY: 10 };
    terminal.setFollowing(term as never, false);
    const fit = new FakeFitAddon();

    expect(terminal.syncSize(1, fit as never, term as never)).toBe(true);
    expect(term.scrolls).toBe(0);
  });

  test("rejects a fit that collapses the grid", async () => {
    await markFontLoaded();
    const term = new FakeTerminal();
    term.element = document.createElement("div");
    term.element.getBoundingClientRect = () => ({ width: 800, height: 600 }) as DOMRect;
    const fit = new FakeFitAddon();
    fit.onFit = () => {
      term.cols = 2;
      term.rows = 1;
    };
    expect(terminal.syncSize(1, fit as never, term as never)).toBe(false);
    expect(invoked).toHaveLength(0);
  });

  test("returns false when xterm throws during the fit", async () => {
    await markFontLoaded();
    const term = new FakeTerminal();
    term.element = document.createElement("div");
    term.element.getBoundingClientRect = () => ({ width: 800, height: 600 }) as DOMRect;
    const fit = new FakeFitAddon();
    fit.fit = () => {
      throw new Error("renderer gone");
    };
    expect(terminal.syncSize(1, fit as never, term as never)).toBe(false);
  });
});

describe("syncTerminalCursorFocus", () => {
  test("initializes each terminal once and moves focus with the active panel", () => {
    const a = new FakeTerminal();
    const b = new FakeTerminal();
    const inactive = new FakeTerminal();
    panelToSession.set("panel-a", 1);
    panelToSession.set("panel-b", 2);
    panelToSession.set("panel-unmapped", 99);
    sessions.set(1, { terminal: a });
    sessions.set(2, { terminal: b });
    sessions.set(3, { terminal: inactive });

    let activeId = "panel-a";
    api = {
      get activePanel() {
        return { id: activeId };
      },
      panels: [
        { id: "panel-a" },
        { id: "panel-b" },
        { id: "panel-unmapped" },
        { id: "no-session" },
      ],
    };

    terminal.syncTerminalCursorFocus();
    // Initial focus+blur cycle happens for every mapped terminal.
    expect([a.focuses, a.blurs, b.focuses, b.blurs]).toEqual([2, 1, 1, 1]);

    // No change: nothing else is touched.
    terminal.syncTerminalCursorFocus();
    expect(a.focuses).toBe(2);
    expect(b.focuses).toBe(1);

    // Changing the active panel blurs the old one and focuses the new one.
    activeId = "panel-b";
    terminal.syncTerminalCursorFocus();
    expect(a.blurs).toBe(2);
    expect(b.focuses).toBe(2);
  });
});
