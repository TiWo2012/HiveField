/**
 * Tests for clipboard.ts: the Tauri plugin is preferred, the webview
 * Clipboard API is the second attempt, and the legacy execCommand/paste-event
 * path is the final fallback. Every layer is best-effort, so failures must
 * fall through instead of rejecting early.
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
  "HTMLTextAreaElement",
  "HTMLInputElement",
  "Node",
  "Event",
  "KeyboardEvent",
  "MouseEvent",
  "CustomEvent",
]) {
  g[key] = (win as unknown as Record<string, unknown>)[key];
}

type TextFn = (text: string) => Promise<void>;
let pluginWrite: TextFn = async () => {};
let pluginRead: () => Promise<string> = async () => "";
mock.module("@tauri-apps/plugin-clipboard-manager", () => ({
  writeText: (text: string) => pluginWrite(text),
  readText: () => pluginRead(),
}));

const clipboard = await import("../clipboard");

function setWebClipboard(options: { write?: TextFn; read?: () => Promise<string> }): void {
  Object.defineProperty(g.navigator, "clipboard", {
    configurable: true,
    value:
      options.write || options.read
        ? {
            ...(options.write ? { writeText: (text: string) => options.write!(text) } : {}),
            ...(options.read ? { readText: () => options.read!() } : {}),
          }
        : undefined,
  });
}

function setExecCommand(result: boolean | (() => boolean)): string[] {
  const calls: string[] = [];
  document.execCommand = ((command: string) => {
    calls.push(command);
    return typeof result === "function" ? result() : result;
  }) as typeof document.execCommand;
  return calls;
}

beforeEach(() => {
  pluginWrite = async () => {};
  pluginRead = async () => "";
  setWebClipboard({});
  setExecCommand(true);
});

describe("copyText", () => {
  test("uses the Tauri clipboard plugin first", async () => {
    const writes: string[] = [];
    pluginWrite = async (text) => {
      writes.push(text);
    };
    setExecCommand(true);
    await clipboard.copyText("hello");
    expect(writes).toEqual(["hello"]);
    // The fallbacks must not run when the plugin succeeds.
    expect(document.querySelector("textarea")).toBeNull();
  });

  test("falls back to navigator.clipboard when the plugin rejects", async () => {
    pluginWrite = async () => {
      throw new Error("plugin unavailable");
    };
    const writes: string[] = [];
    setWebClipboard({
      write: async (text) => {
        writes.push(text);
      },
    });
    await clipboard.copyText("via web api");
    expect(writes).toEqual(["via web api"]);
  });

  test("uses a hidden textarea + execCommand when the async APIs fail", async () => {
    pluginWrite = async () => {
      throw new Error("no plugin");
    };
    setWebClipboard({
      write: async () => {
        throw new Error("web api blocked");
      },
    });
    const commands = setExecCommand(true);
    await clipboard.copyText("legacy");
    expect(commands).toEqual(["copy"]);
    expect(document.querySelector("textarea")).toBeNull();
  });

  test("rejects when every path fails", async () => {
    pluginWrite = async () => {
      throw new Error("no plugin");
    };
    setWebClipboard({
      write: async () => {
        throw new Error("web api blocked");
      },
    });
    setExecCommand(false);
    await expect(clipboard.copyText("nope")).rejects.toThrow("clipboard write unavailable");
    expect(document.querySelector("textarea")).toBeNull();
  });

  test("rejects when execCommand throws", async () => {
    pluginWrite = async () => {
      throw new Error("no plugin");
    };
    setWebClipboard({});
    setExecCommand(() => {
      throw new Error("denied");
    });
    await expect(clipboard.copyText("nope")).rejects.toThrow("clipboard write unavailable");
    expect(document.querySelector("textarea")).toBeNull();
  });
});

describe("readClipboardText", () => {
  test("uses the Tauri plugin first", async () => {
    pluginRead = async () => "from plugin";
    setWebClipboard({
      read: async () => {
        throw new Error("must not be called");
      },
    });
    expect(await clipboard.readClipboardText()).toBe("from plugin");
  });

  test("falls back to navigator.clipboard when the plugin rejects", async () => {
    pluginRead = async () => {
      throw new Error("no plugin");
    };
    setWebClipboard({ read: async () => "from web api" });
    expect(await clipboard.readClipboardText()).toBe("from web api");
  });

  test("falls back to a paste event when both async APIs fail", async () => {
    pluginRead = async () => {
      throw new Error("no plugin");
    };
    setWebClipboard({
      read: async () => {
        throw new Error("web api blocked");
      },
    });
    const commands = setExecCommand(true);

    const promise = clipboard.readClipboardText();
    await new Promise((resolve) => setTimeout(resolve, 0));
    const ta = document.querySelector<HTMLTextAreaElement>("textarea")!;
    expect(ta).not.toBeNull();
    const event = new Event("paste") as Event & { clipboardData?: DataTransfer };
    Object.defineProperty(event, "clipboardData", {
      value: { getData: (type: string) => (type === "text" ? "pasted text" : "") },
    });
    ta.dispatchEvent(event);

    expect(await promise).toBe("pasted text");
    expect(commands).toEqual(["paste"]);
    expect(document.querySelector("textarea")).toBeNull();
  });

  test("resolves an empty string when the paste event carries no text", async () => {
    pluginRead = async () => {
      throw new Error("no plugin");
    };
    setWebClipboard({});

    const promise = clipboard.readClipboardText();
    await new Promise((resolve) => setTimeout(resolve, 0));
    document.querySelector("textarea")!.dispatchEvent(new Event("paste"));
    expect(await promise).toBe("");
  });

  test("resolves an empty string when programmatic paste is blocked", async () => {
    pluginRead = async () => {
      throw new Error("no plugin");
    };
    setWebClipboard({});
    setExecCommand(() => {
      throw new Error("paste blocked");
    });

    const started = Date.now();
    expect(await clipboard.readClipboardText()).toBe("");
    // The legacy path waits briefly for a real paste that may still arrive.
    expect(Date.now() - started).toBeGreaterThanOrEqual(200);
    expect(document.querySelector("textarea")).toBeNull();
  });
});
