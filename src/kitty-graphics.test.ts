import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import type { Terminal } from "@xterm/xterm";
import { Window as HappyWindow } from "happy-dom";
import {
  type KittyCommand,
  KittyGraphics,
  type KittySegment,
  KittyStreamParser,
} from "./kitty-graphics";

function b64(bytes: number[]): string {
  return Buffer.from(bytes).toString("base64");
}

function apc(control: string, payload = ""): string {
  return `\x1b_G${control};${payload}\x1b\\`;
}

function firstCommand(segments: KittySegment[]): KittyCommand {
  const command = segments.find((segment) => typeof segment !== "string");
  if (!command || typeof command === "string") throw new Error("no command parsed");
  return command;
}

describe("KittyStreamParser", () => {
  test("passes ordinary output through unchanged", () => {
    const parser = new KittyStreamParser();
    expect(parser.push("hello\r\nworld")).toEqual(["hello\r\nworld"]);
  });

  test("parses a direct RGB transmit + display", () => {
    const parser = new KittyStreamParser();
    const pixels = b64([255, 0, 0, 0, 255, 0]);
    const segments = parser.push(`before${apc("a=T,f=24,s=2,v=1,i=7,q=1", pixels)}after`);

    expect(segments[0]).toBe("before");
    expect(segments[2]).toBe("after");
    const command = firstCommand(segments);
    expect(command.kind).toBe("transmit");
    if (command.kind !== "transmit") return;
    expect(command.display).toBe(true);
    expect(command.quiet).toBe(1);
    expect(command.image).toMatchObject({
      id: 7,
      format: 24,
      width: 2,
      height: 1,
      medium: "d",
      payload: pixels,
    });
  });

  test("buffers a sequence split across chunks", () => {
    const parser = new KittyStreamParser();
    expect(parser.push("text\x1b")).toEqual(["text"]);
    expect(parser.push("_G")).toEqual([]);
    expect(parser.push("a=t,f=32,s=1,v=1,i=3;AAAA")).toEqual([]);
    const segments = parser.push(`\x1b\\tail`);
    expect(segments[1]).toBe("tail");
    const command = firstCommand(segments);
    expect(command.kind).toBe("transmit");
    if (command.kind === "transmit") expect(command.image.id).toBe(3);
  });

  test("does not emit a command until the last chunked transmit chunk", () => {
    const parser = new KittyStreamParser();
    expect(parser.push(apc("a=t,f=32,s=1,v=1,i=4,m=1", "AAA"))).toEqual([]);
    expect(parser.push(apc("m=1", "BBB"))).toEqual([]);
    const segments = parser.push(apc("m=0", "CCC"));
    const command = firstCommand(segments);
    expect(command.kind).toBe("transmit");
    if (command.kind === "transmit") {
      expect(command.image).toMatchObject({ id: 4, width: 1, height: 1 });
      expect(command.image.payload).toBe("AAABBBCCC");
    }
  });

  test("parses placement control keys", () => {
    const parser = new KittyStreamParser();
    const command = firstCommand(parser.push(apc("a=p,i=9,p=5,c=10,r=4,x=2,y=3,X=1,Y=2,z=-1,C=1")));
    expect(command.kind).toBe("place");
    if (command.kind !== "place") return;
    expect(command.imageId).toBe(9);
    expect(command.placement).toMatchObject({
      placementId: 5,
      columns: 10,
      rows: 4,
      pixelX: 2,
      pixelY: 3,
      cellX: 1,
      cellY: 2,
      z: -1,
      noCursorMove: true,
    });
  });

  test("parses delete and ignores BEL-terminated sequences", () => {
    const parser = new KittyStreamParser();
    const command = firstCommand(parser.push(`\x1b_Ga=d,d=i,i=12\x07`));
    expect(command).toMatchObject({ kind: "delete", target: "i", imageId: 12 });
  });

  test("does not leak an unterminated sequence", () => {
    const parser = new KittyStreamParser();
    expect(parser.push(`ok\x1b_Ga=t,f=32;s`)).toEqual(["ok"]);
    expect(parser.push(`\x1b\\`)).toHaveLength(1);
  });
});

interface FakeTerminal {
  cols: number;
  rows: number;
  element: HTMLElement | undefined;
  buffer: { active: { cursorX: number; cursorY: number; baseY: number; viewportY: number } };
  registerMarker: (offset?: number) => { line: number; isDisposed: boolean; dispose: () => void };
  onScroll?: unknown;
  onResize?: unknown;
}

function fakeTerminal(cursorX = 0, cursorY = 0): FakeTerminal {
  return {
    cols: 80,
    rows: 24,
    element: undefined,
    buffer: { active: { cursorX, cursorY, baseY: 10, viewportY: 5 } },
    registerMarker: () => ({ line: 10 + cursorY, isDisposed: false, dispose() {} }),
  };
}

describe("KittyGraphics", () => {
  test("reports support for a query", () => {
    const replies: string[] = [];
    const graphics = new KittyGraphics(fakeTerminal() as unknown as Terminal);
    graphics.setResponder((data) => replies.push(data));
    const parser = new KittyStreamParser();
    const command = firstCommand(parser.push(apc("a=q,i=1")));
    expect(graphics.handle(command)).toBe(0);
    expect(replies).toEqual(["\x1b_Gi=1;OK\x1b\\"]);
  });

  test("advances the cursor by the placed image height", () => {
    const graphics = new KittyGraphics(fakeTerminal(3, 1) as unknown as Terminal);
    const parser = new KittyStreamParser();
    // s=8 v=32 -> 2 rows at the fallback 8x16 cell size.
    const command = firstCommand(parser.push(apc("a=T,f=100,s=8,v=32,i=2;AAAA")));
    expect(graphics.handle(command)).toBe(2);
  });

  test("honours C=1 (do not move the cursor)", () => {
    const graphics = new KittyGraphics(fakeTerminal() as unknown as Terminal);
    const parser = new KittyStreamParser();
    const command = firstCommand(parser.push(apc("a=T,f=100,s=8,v=16,i=2,C=1;AAAA")));
    expect(graphics.handle(command)).toBe(0);
  });

  test("rejects file transmission instead of reading local files", () => {
    const replies: string[] = [];
    const graphics = new KittyGraphics(fakeTerminal() as unknown as Terminal);
    graphics.setResponder((data) => replies.push(data));
    const parser = new KittyStreamParser();
    const command = firstCommand(parser.push(apc("a=T,f=100,t=f,i=2;/etc/passwd")));
    expect(graphics.handle(command)).toBe(0);
    expect(replies.at(-1)).toContain("ENOTSUP");
  });

  test("rejects raw images without dimensions or with an unknown format", () => {
    const replies: string[] = [];
    const graphics = new KittyGraphics(fakeTerminal() as unknown as Terminal);
    graphics.setResponder((data) => replies.push(data));
    const parser = new KittyStreamParser();
    graphics.handle(firstCommand(parser.push(apc("a=t,f=32,i=1;AAAA"))));
    graphics.handle(firstCommand(parser.push(apc("a=t,f=99,s=1,v=1,i=1;AAAA"))));
    expect(replies.join("")).toContain("EINVAL:missing-dimensions");
    expect(replies.join("")).toContain("EINVAL:format");
  });
});

describe("KittyGraphics DOM rendering", () => {
  const saved: Record<string, unknown> = {};
  const keys = ["document", "HTMLElement", "HTMLImageElement", "requestAnimationFrame"];
  let win: HappyWindow;
  let root: HTMLElement;
  let scrollHandler: (() => void) | undefined;

  beforeAll(() => {
    win = new HappyWindow({ url: "http://localhost/" });
    const g = globalThis as Record<string, unknown>;
    for (const key of keys) saved[key] = g[key];
    g.document = win.document;
    g.HTMLElement = (win as unknown as Record<string, unknown>).HTMLElement;
    g.HTMLImageElement = (win as unknown as Record<string, unknown>).HTMLImageElement;
    g.requestAnimationFrame = undefined;

    root = win.document.createElement("div") as unknown as HTMLElement;
    const screen = win.document.createElement("div") as unknown as HTMLElement;
    screen.className = "xterm-screen";
    root.appendChild(screen);
    Object.defineProperty(screen, "getBoundingClientRect", {
      value: () => ({ left: 0, top: 0, width: 800, height: 384 }),
    });
    Object.defineProperty(root, "getBoundingClientRect", {
      value: () => ({ left: 0, top: 0, width: 800, height: 384 }),
    });
    Object.defineProperty(root, "clientHeight", { value: 384 });
  });

  afterAll(() => {
    const g = globalThis as Record<string, unknown>;
    for (const key of keys) {
      if (saved[key] === undefined) delete g[key];
      else g[key] = saved[key];
    }
  });

  function domTerminal(): FakeTerminal & { element: HTMLElement } {
    const base = fakeTerminal();
    return {
      ...base,
      element: root,
      onScroll: (handler: () => void) => {
        scrollHandler = handler;
        return { dispose() {} };
      },
      onResize: () => ({ dispose() {} }),
    };
  }

  test("creates an overlay node, scrolls with the viewport and deletes it", async () => {
    const graphics = new KittyGraphics(domTerminal() as unknown as Terminal);
    const parser = new KittyStreamParser();
    const command = firstCommand(parser.push(apc("a=T,f=100,s=8,v=32,i=5,z=2;AAAA")));
    expect(graphics.handle(command)).toBe(2);
    await new Promise((resolve) => setTimeout(resolve, 20));

    const layer = root.querySelector(".kitty-image-layer") as HTMLElement;
    expect(layer).toBeTruthy();
    const image = layer.querySelector(".kitty-image") as HTMLElement;
    expect(image.style.width).toBe("10px");
    expect(image.style.height).toBe("32px");
    expect(image.style.zIndex).toBe("2");

    // Scrolling re-renders through the hooked viewport event.
    scrollHandler?.();

    const del = firstCommand(parser.push(apc("a=d,d=i,i=5")));
    graphics.handle(del);
    expect(layer.querySelector(".kitty-image")).toBeNull();

    // A fresh placement, then dispose clears the layer.
    graphics.handle(firstCommand(parser.push(apc("a=T,f=100,s=8,v=16,i=6,p=1;AAAA"))));
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(layer.querySelector(".kitty-image")).toBeTruthy();
    graphics.dispose();
    expect(root.querySelector(".kitty-image-layer")).toBeNull();
  });
});
