/**
 * Tests for the floating terminal search bar (search.ts): live incremental
 * searching, match navigation/count, case toggling, decoration cleanup, and
 * the keyboard/overlay guards.
 */

import { beforeEach, describe, expect, test } from "bun:test";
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

interface FakeAddon {
  calls: Array<{ query: string; options: Record<string, unknown> }>;
  previousCalls: Array<{ query: string; options: Record<string, unknown> }>;
  cleared: number;
  resultListener?: (e: { resultIndex: number; resultCount: number }) => void;
  onDidChangeResults: (cb: (e: { resultIndex: number; resultCount: number }) => void) => void;
  findNext: (query: string, options: Record<string, unknown>) => void;
  findPrevious: (query: string, options: Record<string, unknown>) => void;
  clearDecorations: () => void;
}

function makeAddon(): FakeAddon {
  return {
    calls: [],
    previousCalls: [],
    cleared: 0,
    onDidChangeResults(cb) {
      this.resultListener = cb;
    },
    findNext(query, options) {
      this.calls.push({ query, options });
    },
    findPrevious(query, options) {
      this.previousCalls.push({ query, options });
    },
    clearDecorations() {
      this.cleared++;
    },
  };
}

const container = document.createElement("div");
document.body.appendChild(container);

let addon = makeAddon();
let focused = 0;
let toggleKey = "Ctrl+Shift+F";
const terminal = {
  focus: () => {
    focused++;
  },
};

const search = await import("../search");
search.initSearch({
  container: container as unknown as HTMLElement,
  getActive: () => ({ terminal: terminal as never, searchAddon: addon as never }),
  toggleKeybind: () => toggleKey,
});

const input = (): HTMLInputElement =>
  document.querySelector<HTMLInputElement>(".search-bar-input")!;
const count = (): HTMLElement => document.querySelector<HTMLElement>(".search-bar-count")!;
const bar = (): HTMLElement => document.querySelector<HTMLElement>("#search-bar")!;

function type(value: string): void {
  input().value = value;
  input().dispatchEvent(new Event("input", { bubbles: true }) as unknown as Event);
}

function press(key: string, init: Record<string, unknown> = {}): KeyboardEvent {
  const event = new KeyboardEvent("keydown", {
    key,
    bubbles: true,
    cancelable: true,
    ...init,
  });
  input().dispatchEvent(event);
  return event as unknown as KeyboardEvent;
}

beforeEach(() => {
  search.closeSearch();
  addon = makeAddon();
  focused = 0;
  toggleKey = "Ctrl+Shift+F";
  input().value = "";
  // Toggles persist at module scope; make every test start from "off".
  for (const selector of [".search-bar-case", ".search-bar-regex", ".search-bar-whole-word"]) {
    const btn = document.querySelector<HTMLButtonElement>(selector);
    if (btn?.classList.contains("active")) btn.click();
  }
  document.querySelector(".settings-backdrop")?.remove();
  const palette = document.querySelector<HTMLElement>(".palette-backdrop");
  if (palette) palette.hidden = true;
});

describe("bar lifecycle", () => {
  test("initSearch mounts a hidden search bar", () => {
    expect(bar()).not.toBeNull();
    expect(bar().hidden).toBe(true);
    expect(bar().getAttribute("role")).toBe("search");
    expect(document.querySelector(".search-bar-close")).not.toBeNull();
  });

  test("openSearch shows and focuses the bar", () => {
    search.openSearch();
    expect(search.isSearchOpen()).toBe(true);
    expect(bar().hidden).toBe(false);
    expect(document.activeElement).toBe(input());
  });

  test("closeSearch hides the bar, clears matches and restores terminal focus", () => {
    search.openSearch();
    type("needle");
    addon.cleared = 0;
    search.closeSearch();
    expect(search.isSearchOpen()).toBe(false);
    expect(bar().hidden).toBe(true);
    expect(count().textContent).toBe("");
    expect(addon.cleared).toBe(1);
    expect(focused).toBe(1);
  });

  test("it refuses to open over settings or an open palette", () => {
    const settings = document.createElement("div");
    settings.className = "settings-backdrop";
    document.body.appendChild(settings);
    search.openSearch();
    expect(search.isSearchOpen()).toBe(false);
    settings.remove();

    const palette = document.createElement("div");
    palette.className = "palette-backdrop";
    document.body.appendChild(palette);
    search.openSearch();
    expect(search.isSearchOpen()).toBe(false);
    palette.remove();
  });
});

describe("searching", () => {
  test("typing runs an incremental next search with theme decorations", () => {
    search.openSearch();
    type("err");
    expect(addon.calls).toHaveLength(1);
    expect(addon.calls[0].query).toBe("err");
    expect(addon.calls[0].options).toMatchObject({ caseSensitive: false, incremental: true });
    expect(addon.calls[0].options.decorations).toBeDefined();
  });

  test("the result listener updates the match counter", () => {
    search.openSearch();
    type("err");
    addon.resultListener?.({ resultIndex: 1, resultCount: 4 });
    expect(count().textContent).toBe("2/4");
    expect(count().classList.contains("no-match")).toBe(false);

    addon.resultListener?.({ resultIndex: -1, resultCount: 420 });
    expect(count().textContent).toBe("420+");

    addon.resultListener?.({ resultIndex: 0, resultCount: 0 });
    expect(count().textContent).toBe("0/0");
    expect(count().classList.contains("no-match")).toBe(true);
  });

  test("Enter goes to the next match, Shift+Enter to the previous", () => {
    search.openSearch();
    type("err");
    press("Enter");
    expect(addon.calls).toHaveLength(2);
    expect(addon.calls.at(-1)?.options.incremental).toBe(true);

    press("Enter", { shiftKey: true });
    expect(addon.previousCalls).toHaveLength(1);
    expect(addon.previousCalls[0].options.incremental).toBe(false);
  });

  test("the arrow buttons navigate matches", () => {
    search.openSearch();
    type("err");
    document
      .querySelectorAll<HTMLButtonElement>(".search-bar-btn")[1]
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(addon.calls).toHaveLength(2);
    document
      .querySelectorAll<HTMLButtonElement>(".search-bar-btn")[0]
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(addon.previousCalls).toHaveLength(1);
  });

  test("Alt+C toggles case sensitivity and re-runs the search", () => {
    search.openSearch();
    type("Err");
    press("c", { altKey: true });
    expect(addon.calls).toHaveLength(2);
    expect(addon.calls.at(-1)?.options.caseSensitive).toBe(true);
    expect(document.querySelector(".search-bar-case")?.classList.contains("active")).toBe(true);
    press("c", { altKey: true });
    expect(addon.calls.at(-1)?.options.caseSensitive).toBe(false);
  });

  test("Alt+R toggles regex mode and re-runs the search", () => {
    search.openSearch();
    type("foo\\d+");
    press("r", { altKey: true });
    expect(addon.calls.at(-1)?.options.regex).toBe(true);
    expect(addon.calls.at(-1)?.options.wholeWord).toBe(false);
    expect(document.querySelector(".search-bar-regex")?.classList.contains("active")).toBe(true);
    expect(input().placeholder).toBe("Find regex…");
    press("r", { altKey: true });
    expect(addon.calls.at(-1)?.options.regex).toBe(false);
    expect(input().placeholder).toBe("Find…");
  });

  test("Alt+W toggles whole-word matching", () => {
    search.openSearch();
    type("foo");
    press("w", { altKey: true });
    expect(addon.calls.at(-1)?.options.wholeWord).toBe(true);
    expect(document.querySelector(".search-bar-whole-word")?.classList.contains("active")).toBe(
      true,
    );
    press("w", { altKey: true });
    expect(addon.calls.at(-1)?.options.wholeWord).toBe(false);
  });

  test("regex and whole-word compose", () => {
    search.openSearch();
    type("foo\\d+");
    press("r", { altKey: true });
    press("w", { altKey: true });
    expect(addon.calls.at(-1)?.options).toMatchObject({ regex: true, wholeWord: true });
  });

  test("an invalid regex shows a red counter instead of searching", () => {
    search.openSearch();
    type("foo(");
    press("r", { altKey: true });
    expect(addon.calls).toHaveLength(1);
    expect(count().textContent).toBe("0/0");
    expect(count().classList.contains("no-match")).toBe(true);
    expect(input().classList.contains("no-match")).toBe(true);
    expect(input().getAttribute("aria-invalid")).toBe("true");

    // Completing the pattern recovers.
    type("foo(bar)");
    expect(addon.calls.at(-1)?.query).toBe("foo(bar)");
    expect(addon.calls.at(-1)?.options.regex).toBe(true);
    expect(input().classList.contains("no-match")).toBe(false);

    // Turning regex off accepts the same text literally.
    press("r", { altKey: true });
    type("foo(");
    expect(addon.calls.at(-1)?.options.regex).toBe(false);
    expect(input().classList.contains("no-match")).toBe(false);
  });

  test("an addon that rejects a pattern is treated as no matches", () => {
    addon.findNext = () => {
      throw new SyntaxError("bad pattern");
    };
    search.openSearch();
    type("x");
    expect(() => type("y")).not.toThrow();
    expect(count().textContent).toBe("0/0");
    expect(count().classList.contains("no-match")).toBe(true);
  });

  test("clearing the query clears highlights and the counter", () => {
    search.openSearch();
    type("needle");
    addon.cleared = 0;
    type("");
    expect(addon.cleared).toBe(1);
    expect(count().textContent).toBe("");
    expect(addon.calls).toHaveLength(1);
  });

  test("switching terminals clears the previous terminal's decorations", () => {
    search.openSearch();
    type("needle");
    const next = makeAddon();
    const previous = addon;
    addon = next;
    // Re-import-free: the context closure reads the mutable addon variable.
    search.rerunSearch();
    expect(previous.cleared).toBe(1);
    expect(next.calls).toHaveLength(1);
  });
});

describe("keyboard shortcuts", () => {
  test("the configured find binding opens the bar and refocuses it when open", () => {
    const open = new KeyboardEvent("keydown", {
      key: "F",
      ctrlKey: true,
      shiftKey: true,
      bubbles: true,
      cancelable: true,
    });
    win.dispatchEvent(open);
    expect(search.isSearchOpen()).toBe(true);
    input().value = "kept";
    win.dispatchEvent(open);
    expect(search.isSearchOpen()).toBe(true);
    expect(document.activeElement).toBe(input());
    search.closeSearch();
    expect(search.isSearchOpen()).toBe(false);
  });

  test("Escape closes an open bar", () => {
    search.openSearch();
    const event = new KeyboardEvent("keydown", {
      key: "Escape",
      bubbles: true,
      cancelable: true,
    });
    win.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    expect(search.isSearchOpen()).toBe(false);
  });

  test("Escape inside the input also closes it", () => {
    search.openSearch();
    press("Escape");
    expect(search.isSearchOpen()).toBe(false);
  });
});
