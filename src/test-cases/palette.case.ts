/**
 * Tests for the command palette (palette.ts): item grouping/ranking, fuzzy
 * highlighting, keyboard and mouse navigation, transient sub-pickers, and
 * the open/close guards.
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
g.requestAnimationFrame = (cb: (t: number) => void) => {
  cb(0);
  return 0;
};

const palette = await import("../palette");

type Item = import("../palette").PaletteItem;

function item(id: string, label: string, group: string, run: () => void = () => {}): Item {
  return { id, label, group, run };
}

const defaultItems: Item[] = [
  item("zsh", "zsh", "Panes"),
  item("editor", "Editor", "Panes"),
  item("find", "Find in terminal", "Actions"),
  item("settings", "Settings", "Actions"),
];

let items: Item[] = defaultItems;
let closes = 0;

palette.initPalette({
  getItems: () => items,
  onClose: () => {
    closes++;
  },
});

const input = (): HTMLInputElement => document.querySelector<HTMLInputElement>(".palette-input")!;
const rows = (): HTMLElement[] => Array.from(document.querySelectorAll(".palette-item"));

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
  palette.closePalette();
  items = defaultItems;
  closes = 0;
  document.querySelector(".settings-backdrop")?.remove();
});

describe("opening and rendering", () => {
  test("openPalette renders every item grouped by header", () => {
    palette.openPalette();
    expect(palette.isPaletteOpen()).toBe(true);
    expect(document.querySelector(".palette-backdrop")?.hasAttribute("hidden")).toBe(false);
    expect(
      Array.from(document.querySelectorAll(".palette-group")).map((el) => el.textContent),
    ).toEqual(["Panes", "Actions"]);
    expect(rows()).toHaveLength(4);
    expect(rows()[0].querySelector(".palette-item-label")?.textContent).toBe("zsh");
    expect(rows()[0].classList.contains("active")).toBe(true);
  });

  test("the input is cleared and focused on each open", () => {
    palette.openPalette();
    type("sh");
    palette.closePalette();
    palette.openPalette();
    expect(input().value).toBe("");
    expect(document.activeElement).toBe(input());
  });

  test("it refuses to open over the settings modal", () => {
    const settings = document.createElement("div");
    settings.className = "settings-backdrop";
    document.body.appendChild(settings);
    palette.openPalette();
    expect(palette.isPaletteOpen()).toBe(false);
  });

  test("togglePalette opens then closes", () => {
    palette.togglePalette();
    expect(palette.isPaletteOpen()).toBe(true);
    palette.togglePalette();
    expect(palette.isPaletteOpen()).toBe(false);
  });

  test("Ctrl+Shift+P toggles from the window capture handler", () => {
    const event = new KeyboardEvent("keydown", {
      key: "P",
      ctrlKey: true,
      shiftKey: true,
      bubbles: true,
      cancelable: true,
    });
    win.dispatchEvent(event);
    expect(palette.isPaletteOpen()).toBe(true);
    expect(event.defaultPrevented).toBe(true);
    win.dispatchEvent(event);
    expect(palette.isPaletteOpen()).toBe(false);
  });
});

describe("filtering", () => {
  test("typing filters to fuzzy matches and highlights hit characters", () => {
    palette.openPalette();
    type("fnd");
    expect(rows()).toHaveLength(1);
    expect(rows()[0].querySelector(".palette-item-label")?.textContent).toBe("Find in terminal");
    expect(rows()[0].querySelectorAll("mark")).toHaveLength(3);
  });

  test("no match shows the empty state and disables Enter", () => {
    let ran = false;
    items = [item("a", "Alpha", "G", () => (ran = true))];
    palette.openPalette();
    type("zzzz");
    expect(rows()).toHaveLength(0);
    expect(document.querySelector(".palette-empty")?.textContent).toBe("No matches");
    press("Enter");
    expect(ran).toBe(false);
    expect(palette.isPaletteOpen()).toBe(true);
  });

  test("clearing the query restores the full list", () => {
    palette.openPalette();
    type("set");
    expect(rows()).toHaveLength(1);
    type("");
    expect(rows()).toHaveLength(4);
  });
});

describe("navigation and activation", () => {
  test("down/up wrap around and set the active row", () => {
    palette.openPalette();
    press("ArrowDown");
    expect(rows()[1].classList.contains("active")).toBe(true);
    press("ArrowUp");
    expect(rows()[0].classList.contains("active")).toBe(true);
    press("ArrowUp");
    expect(rows()[3].classList.contains("active")).toBe(true);
    press("ArrowDown");
    expect(rows()[0].classList.contains("active")).toBe(true);
  });

  test("Ctrl+N/Ctrl+P and Home/End move the selection", () => {
    palette.openPalette();
    press("n", { ctrlKey: true });
    expect(rows()[1].classList.contains("active")).toBe(true);
    press("p", { ctrlKey: true });
    expect(rows()[0].classList.contains("active")).toBe(true);
    press("End");
    expect(rows()[3].classList.contains("active")).toBe(true);
    press("Home");
    expect(rows()[0].classList.contains("active")).toBe(true);
  });

  test("Enter runs the active item after closing the palette", () => {
    const order: string[] = [];
    items = [
      item("one", "One", "G", () => order.push(palette.isPaletteOpen() ? "open" : "closed")),
    ];
    palette.openPalette();
    press("Enter");
    expect(order).toEqual(["closed"]);
    expect(palette.isPaletteOpen()).toBe(false);
    expect(closes).toBe(1);
  });

  test("Escape closes without running anything", () => {
    let ran = false;
    items = [item("one", "One", "G", () => (ran = true))];
    palette.openPalette();
    const event = press("Escape");
    expect(event.defaultPrevented).toBe(true);
    expect(ran).toBe(false);
    expect(palette.isPaletteOpen()).toBe(false);
  });

  test("mousedown on a row activates it", () => {
    const ran: string[] = [];
    items = [
      item("one", "One", "G", () => ran.push("one")),
      item("two", "Two", "G", () => ran.push("two")),
    ];
    palette.openPalette();
    rows()[1].dispatchEvent(
      new MouseEvent("mousedown", { bubbles: true, cancelable: true }) as unknown as Event,
    );
    expect(ran).toEqual(["two"]);
    expect(palette.isPaletteOpen()).toBe(false);
  });

  test("mousedown on the backdrop closes, on the panel does not", () => {
    palette.openPalette();
    const panel = document.querySelector(".palette")!;
    panel.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(palette.isPaletteOpen()).toBe(true);
    document
      .querySelector(".palette-backdrop")!
      .dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(palette.isPaletteOpen()).toBe(false);
  });
});

describe("transient sub-pickers", () => {
  test("openPaletteWith uses the scoped items and placeholder, then resets", () => {
    palette.openPaletteWith(
      () => [item("snip", "Explain this code", "Snippets")],
      "Pick a prompt…",
    );
    expect(input().placeholder).toBe("Pick a prompt…");
    expect(rows()).toHaveLength(1);
    expect(rows()[0].textContent).toContain("Explain this code");

    palette.closePalette();
    palette.openPalette();
    expect(input().placeholder).toContain("Search panes and commands");
    expect(rows()).toHaveLength(4);
  });
});
