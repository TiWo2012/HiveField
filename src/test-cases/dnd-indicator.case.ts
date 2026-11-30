/**
 * Tests for the "drop to open in a new window" overlay (dnd/indicator.ts):
 * it is created once, accepts drops only for hiveField drags, opens the
 * dragged session in a new window, and hides on dragleave/when asked.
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
  "Node",
  "Event",
  "MouseEvent",
  "CustomEvent",
]) {
  g[key] = (win as unknown as Record<string, unknown>)[key];
}

let drag: { mode: string; cwd?: string } | undefined;
let hiveFieldDrag = true;
mock.module("../dnd/payload", () => ({
  isHiveFieldDrag: () => hiveFieldDrag,
  resolveDragPayload: () => drag,
}));

const openedWindows: string[] = [];
mock.module("../windows", () => ({
  openNewWindow: (mode: string) => openedWindows.push(mode),
}));

const indicator = await import("../dnd/indicator");
const { dndState } = await import("../dnd/state");

function event(type: string, dataTransfer?: unknown, relatedTarget?: unknown): Event {
  const ev = new (g.Event as typeof Event)(type);
  Object.defineProperty(ev, "dataTransfer", { value: dataTransfer });
  Object.defineProperty(ev, "relatedTarget", { value: relatedTarget });
  return ev;
}

function overlay(): HTMLElement | null {
  return document.querySelector(".new-window-drop");
}

beforeEach(() => {
  document.body.replaceChildren();
  dndState.newWindowIndicatorVisible = false;
  dndState.newWindowDropEl = null;
  dndState.dragSawDrop = false;
  dndState.dragOpenedSession = false;
  drag = undefined;
  hiveFieldDrag = true;
  openedWindows.length = 0;
});

describe("setNewWindowIndicator", () => {
  test("creates the overlay once and reuses it while visible", () => {
    indicator.setNewWindowIndicator(true);
    const el = overlay();
    expect(el).not.toBeNull();
    expect(el?.textContent).toContain("Drop to open in a new window");
    expect(dndState.newWindowIndicatorVisible).toBe(true);
    expect(dndState.newWindowDropEl).toBe(el);

    indicator.setNewWindowIndicator(true);
    expect(document.querySelectorAll(".new-window-drop")).toHaveLength(1);
  });

  test("removes the overlay when hidden", () => {
    indicator.setNewWindowIndicator(true);
    indicator.setNewWindowIndicator(false);
    expect(overlay()).toBeNull();
    expect(dndState.newWindowIndicatorVisible).toBe(false);
    expect(dndState.newWindowDropEl).toBeNull();
  });
});

describe("overlay drag handling", () => {
  test("dragover accepts hiveField drags and refreshes the grace window", () => {
    indicator.setNewWindowIndicator(true);
    const ev = event("dragover", { dropEffect: "none" });
    let prevented = false;
    ev.preventDefault = () => {
      prevented = true;
    };
    overlay()!.dispatchEvent(ev);
    expect(prevented).toBe(true);
    expect(dndState.pendingSessionExpiresAt).toBeGreaterThan(0);
  });

  test("dragover ignores foreign drags", () => {
    hiveFieldDrag = false;
    indicator.setNewWindowIndicator(true);
    const ev = event("dragover", { dropEffect: "none" });
    let prevented = false;
    ev.preventDefault = () => {
      prevented = true;
    };
    overlay()!.dispatchEvent(ev);
    expect(prevented).toBe(false);
  });

  test("dropping a session opens it in a new window and hides the overlay", () => {
    drag = { mode: "codex", cwd: "/tmp/project" };
    indicator.setNewWindowIndicator(true);
    const ev = event("drop", {});
    let prevented = false;
    ev.preventDefault = () => {
      prevented = true;
    };
    overlay()!.dispatchEvent(ev);
    expect(prevented).toBe(true);
    expect(openedWindows).toEqual(["codex"]);
    expect(dndState.dragSawDrop).toBe(true);
    expect(dndState.dragOpenedSession).toBe(true);
    expect(overlay()).toBeNull();
  });

  test("dropping without a payload does nothing", () => {
    drag = undefined;
    indicator.setNewWindowIndicator(true);
    overlay()!.dispatchEvent(event("drop", {}));
    expect(openedWindows).toEqual([]);
    expect(overlay()).not.toBeNull();
  });

  test("dragleave hides the overlay only when the pointer really left", () => {
    indicator.setNewWindowIndicator(true);
    const el = overlay()!;
    el.dispatchEvent(event("dragleave", undefined, el));
    expect(overlay()).not.toBeNull();

    el.dispatchEvent(event("dragleave", undefined, null));
    expect(overlay()).toBeNull();
  });
});
