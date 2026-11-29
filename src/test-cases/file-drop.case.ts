/**
 * Tests for OS file drag & drop (file-drop.ts): quoting, the hover
 * highlight/hint, per-pane session targeting, fallback to the active session,
 * and ignoring non-file drops.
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
  "HTMLDivElement",
  "Node",
  "Event",
  "MouseEvent",
  "CustomEvent",
  "getComputedStyle",
]) {
  g[key] = (win as unknown as Record<string, unknown>)[key];
}
Object.defineProperty(win, "devicePixelRatio", { configurable: true, value: 2 });

interface DragPayload {
  type: "enter" | "over" | "leave" | "drop";
  paths?: string[];
  position: { x: number; y: number };
}

let handler: ((event: { payload: DragPayload }) => void) | undefined;
let unlisteners = 0;
mock.module("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (cb: (event: { payload: DragPayload }) => void) => {
      handler = cb;
      return () => {
        unlisteners++;
      };
    },
  }),
}));

const invoked: Array<{ cmd: string; args: unknown }> = [];
let failWrite = false;
mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: unknown) => {
    invoked.push({ cmd, args });
    if (failWrite) throw new Error("pty gone");
    return undefined;
  },
}));

const fileDrop = await import("../file-drop");

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

let root: HTMLElement;
let other: HTMLElement;

beforeEach(() => {
  document.body.replaceChildren();
  root = document.createElement("div");
  root.className = "terminal-panel";
  root.getBoundingClientRect = () => ({ left: 100, top: 50, width: 400, height: 300 }) as DOMRect;
  other = document.createElement("div");
  other.id = "sidebar";
  document.body.append(root, other);
  document.elementFromPoint = ((x: number) =>
    x >= 0 ? root : null) as typeof document.elementFromPoint;
  handler = undefined;
  unlisteners = 0;
  invoked.length = 0;
  failWrite = false;
});

async function setup(getSessionId?: () => number | undefined, fallback?: () => number | undefined) {
  if (getSessionId) fileDrop.registerTerminalRoot(root, getSessionId);
  const unlisten = await fileDrop.initFileDrop(fallback ?? (() => 7));
  return unlisten;
}

function emit(payload: DragPayload): void {
  handler?.({ payload });
}

describe("initFileDrop hover feedback", () => {
  test("registers with the webview and returns its unlisten function", async () => {
    const unlisten = await setup();
    expect(handler).toBeDefined();
    unlisten();
    expect(unlisteners).toBe(1);
  });

  test("highlights the pane under the pointer and shows a hint", async () => {
    await setup(() => 1);
    if (!handler) throw new Error("handler not registered");
    handler({
      payload: {
        type: "over",
        position: { x: 300, y: 200 },
      },
    });

    expect(root.classList.contains("file-drop-target")).toBe(true);
    const hint = document.querySelector<HTMLElement>(".file-drop-hint")!;
    expect(hint.textContent).toBe("Release to insert path");
    // Position is CSS pixels (device position / DPR).
    expect(hint.style.left).toBe("300px");
    expect(hint.style.top).toBe("66px");
  });

  test("moves the highlight as the drag crosses panes and clears on leave", async () => {
    await setup(() => 1);
    emit({ type: "enter", position: { x: 300, y: 200 } });
    expect(root.classList.contains("file-drop-target")).toBe(true);

    // Outside every terminal pane: the previous highlight is cleared.
    document.elementFromPoint = (() => other) as typeof document.elementFromPoint;
    emit({ type: "over", position: { x: 300, y: 200 } });
    expect(root.classList.contains("file-drop-target")).toBe(false);
    expect(document.querySelector(".file-drop-hint")).toBeNull();

    document.elementFromPoint = ((x: number) =>
      x >= 0 ? root : null) as typeof document.elementFromPoint;
    emit({ type: "enter", position: { x: 300, y: 200 } });
    expect(document.querySelector(".file-drop-hint")).not.toBeNull();
    emit({ type: "leave", position: { x: -1, y: -1 } });
    expect(root.classList.contains("file-drop-target")).toBe(false);
    expect(document.querySelector(".file-drop-hint")).toBeNull();
  });
});

describe("initFileDrop writes", () => {
  test("writes quoted paths to the pane under the pointer", async () => {
    await setup(() => 42);
    emit({
      type: "drop",
      paths: ["/home/me/plain.txt", "/home/me/my file.txt", "it's here.txt"],
      position: { x: 300, y: 200 },
    });
    await flush();
    expect(invoked).toEqual([
      {
        cmd: "pty_write",
        args: {
          sessionId: 42,
          data: "/home/me/plain.txt '/home/me/my file.txt' 'it'\\''s here.txt'",
        },
      },
    ]);
    expect(document.querySelector(".file-drop-hint")).toBeNull();
  });

  test("falls back to the active session outside a pane", async () => {
    let fallbacks = 0;
    await setup(
      () => 1,
      () => {
        fallbacks++;
        return 7;
      },
    );
    document.elementFromPoint = (() => other) as typeof document.elementFromPoint;
    emit({ type: "drop", paths: ["a.txt"], position: { x: 20, y: 20 } });
    await flush();
    expect(fallbacks).toBe(1);
    expect(invoked).toEqual([{ cmd: "pty_write", args: { sessionId: 7, data: "a.txt" } }]);
  });

  test("falls back when a registered pane has no session yet", async () => {
    await setup(
      () => undefined,
      () => 8,
    );
    emit({ type: "drop", paths: ["a.txt"], position: { x: 300, y: 200 } });
    await flush();
    expect(invoked).toEqual([{ cmd: "pty_write", args: { sessionId: 8, data: "a.txt" } }]);
  });

  test("converts device pixels to CSS pixels before hit-testing", async () => {
    const points: Array<{ x: number; y: number }> = [];
    document.elementFromPoint = ((x: number, y: number) => {
      points.push({ x, y });
      return root;
    }) as typeof document.elementFromPoint;
    await setup(() => 3);
    emit({ type: "drop", paths: ["/tmp/x"], position: { x: 400, y: 200 } });
    await flush();
    expect(points.at(-1)).toEqual({ x: 200, y: 100 });
  });

  test("does nothing without a session or with no file paths", async () => {
    await setup(
      () => undefined,
      () => undefined,
    );
    emit({ type: "drop", paths: ["a.txt"], position: { x: 300, y: 200 } });
    await flush();
    expect(invoked).toHaveLength(0);

    emit({ type: "drop", paths: [], position: { x: 300, y: 200 } });
    await flush();
    expect(invoked).toHaveLength(0);

    emit({ type: "drop", paths: ["", ""], position: { x: 300, y: 200 } });
    await flush();
    expect(invoked).toHaveLength(0);
  });

  test("logs pty write failures without throwing", async () => {
    await setup(() => 1);
    failWrite = true;
    const errors: unknown[] = [];
    const original = console.error;
    console.error = (...args: unknown[]) => errors.push(args);
    try {
      emit({ type: "drop", paths: ["a.txt"], position: { x: 300, y: 200 } });
      await flush();
    } finally {
      console.error = original;
    }
    expect(errors).toHaveLength(1);
  });
});
