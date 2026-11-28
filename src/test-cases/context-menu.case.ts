/**
 * Tests for the generic context menu (context-menu.ts): DOM rendering,
 * nested submenus, keyboard navigation (including skipping disabled rows),
 * activation, and the dismissal paths.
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

const { closeContextMenu, isContextMenuOpen, showContextMenu } = await import("../context-menu");

function press(key: string): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true });
  win.dispatchEvent(event);
  return event as unknown as KeyboardEvent;
}

function clickAt(target: EventTarget): void {
  target.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));
}

beforeEach(() => {
  closeContextMenu();
});

describe("rendering", () => {
  test("builds rows, separators, icons, shortcuts and submenu arrows", () => {
    showContextMenu(
      [
        { label: "Copy", icon: "⧉", shortcut: "Ctrl+C" },
        { separator: true },
        { label: "Delete", danger: true, disabled: true },
        { label: "More", submenu: [{ label: "Child" }] },
      ],
      20,
      30,
    );

    expect(isContextMenuOpen()).toBe(true);
    const menu = document.querySelector(".ctx-menu");
    expect(menu).not.toBeNull();
    expect(menu?.getAttribute("role")).toBe("menu");
    expect(document.querySelectorAll(".ctx-menu-item")).toHaveLength(3);
    // The separator is rendered but is not a focusable row.
    expect(document.querySelectorAll(".ctx-menu-separator")).toHaveLength(1);
    expect(document.querySelector(".ctx-menu-icon")?.textContent).toBe("⧉");
    expect(document.querySelector(".ctx-menu-shortcut")?.textContent).toBe("Ctrl+C");
    expect(document.querySelector(".ctx-menu-arrow")?.textContent).toBe("›");

    const rows = document.querySelectorAll(".ctx-menu-item");
    expect(rows[1].classList.contains("danger")).toBe(true);
    expect(rows[1].classList.contains("disabled")).toBe(true);
  });

  test("clamps the menu inside the viewport with an edge margin", () => {
    showContextMenu([{ label: "One" }], 5000, 5000);
    const menu = document.querySelector<HTMLElement>(".ctx-menu")!;
    expect(menu.style.left).toBe(`${win.innerWidth - menu.offsetWidth - 8}px`);
    expect(menu.style.top).toBe(`${win.innerHeight - menu.offsetHeight - 8}px`);
  });

  test("showing a second menu replaces the first", () => {
    showContextMenu([{ label: "First" }], 1, 1);
    showContextMenu([{ label: "Second" }], 1, 1);
    expect(document.querySelectorAll(".ctx-menu")).toHaveLength(1);
    expect(document.querySelector(".ctx-menu-label")?.textContent).toBe("Second");
  });
});

describe("keyboard navigation", () => {
  test("arrows move the highlight and skip disabled rows, wrapping around", () => {
    showContextMenu([{ label: "A" }, { label: "B", disabled: true }, { label: "C" }], 1, 1);
    const rows = document.querySelectorAll(".ctx-menu-item");
    press("ArrowDown");
    expect(rows[0].classList.contains("active")).toBe(true);
    press("ArrowDown");
    expect(rows[2].classList.contains("active")).toBe(true);
    press("ArrowUp");
    expect(rows[0].classList.contains("active")).toBe(true);
  });

  test("Enter runs the highlighted item and closes the menu", () => {
    const ran: string[] = [];
    showContextMenu(
      [
        { label: "One", run: () => ran.push("one") },
        { label: "Two", run: () => ran.push("two") },
      ],
      1,
      1,
    );
    press("ArrowDown");
    press("ArrowDown");
    const event = press("Enter");
    expect(event.defaultPrevented).toBe(true);
    expect(ran).toEqual(["two"]);
    expect(isContextMenuOpen()).toBe(false);
  });

  test("ArrowRight opens a submenu and ArrowLeft closes just that level", () => {
    showContextMenu(
      [
        {
          label: "Send",
          submenu: [{ label: "Alpha" }, { label: "Beta", submenu: [{ label: "Deep" }] }],
        },
      ],
      1,
      1,
    );
    press("ArrowDown");
    press("ArrowRight");
    expect(document.querySelectorAll(".ctx-menu")).toHaveLength(2);
    // Walk into the nested submenu, then back out twice to close everything.
    press("ArrowDown");
    press("ArrowDown");
    press("ArrowRight");
    expect(document.querySelectorAll(".ctx-menu")).toHaveLength(3);
    press("ArrowLeft");
    expect(document.querySelectorAll(".ctx-menu")).toHaveLength(2);
    press("ArrowLeft");
    expect(document.querySelectorAll(".ctx-menu")).toHaveLength(1);
    expect(isContextMenuOpen()).toBe(true);
  });

  test("Escape closes the menu", () => {
    showContextMenu([{ label: "One" }], 1, 1);
    press("Escape");
    expect(isContextMenuOpen()).toBe(false);
    expect(document.querySelectorAll(".ctx-menu")).toHaveLength(0);
  });

  test("a non-navigation key dismisses the menu and falls through", () => {
    showContextMenu([{ label: "One" }], 1, 1);
    const event = press("x");
    expect(event.defaultPrevented).toBe(false);
    expect(isContextMenuOpen()).toBe(false);
  });
});

describe("dismissal", () => {
  test("mousedown outside the menu closes it, inside does not", () => {
    showContextMenu([{ label: "One" }], 1, 1);
    clickAt(document.querySelector(".ctx-menu")!);
    expect(isContextMenuOpen()).toBe(true);
    clickAt(document.body);
    expect(isContextMenuOpen()).toBe(false);
  });

  test("a click on a leaf item runs it only once", () => {
    let runs = 0;
    showContextMenu([{ label: "Run", run: () => runs++ }], 1, 1);
    document
      .querySelector(".ctx-menu-item")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(runs).toBe(1);
    expect(isContextMenuOpen()).toBe(false);
  });
});
