/**
 * Tests for the right sidebar (right-sidebar.ts): shell construction and the
 * class separation between the commit box's action row and the absolutely
 * positioned commit-graph history rows.
 */

import { afterEach, describe, expect, jest, mock, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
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
  "HTMLTextAreaElement",
  "Node",
  "Event",
  "KeyboardEvent",
  "MouseEvent",
  "CustomEvent",
  "getComputedStyle",
]) {
  g[key] = (win as unknown as Record<string, unknown>)[key];
}

const emptyStatus = {
  root: "/home/me/project",
  branch: "dev",
  detached: false,
  upstream: null,
  ahead: 0,
  behind: 0,
  staged: [],
  unstaged: [],
  untracked: [],
  conflicted: [],
};

const invokes: string[] = [];
/** Per-directory `file_list` results, so tests can model a small tree. */
let fileListResults: Record<string, unknown[]> = {};
mock.module("@tauri-apps/api/core", () => ({
  // Imported transitively by @tauri-apps/api/webview (via file-drop).
  SERIALIZE_TO_IPC_FN: "__TAURI_TO_IPC_KEY__",
  transformCallback: () => 0,
  Resource: class {},
  Channel: class {},
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    invokes.push(cmd);
    if (cmd === "git_status") return emptyStatus;
    if (cmd === "git_log") return [];
    if (cmd === "git_branches") return { current: "dev", local: [], remote: [] };
    if (cmd === "workspace_cwd") return "/home/me/project";
    if (cmd === "file_list") {
      // Real IPC is asynchronous; the explorer must re-render on completion
      // rather than during the same microtask turn.
      await new Promise((resolve) => setTimeout(resolve, 5));
      return fileListResults[String(args?.path)] ?? [];
    }
    return undefined;
  },
}));

const rightSidebar = await import("../right-sidebar");
const dom = await import("../right-sidebar/dom");
const rs = (await import("../right-sidebar/state")).rs;

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

function setupDom(): HTMLElement {
  document.body.replaceChildren();
  const aside = document.createElement("aside");
  aside.id = "right-sidebar";
  document.body.appendChild(aside);
  return aside as unknown as HTMLElement;
}

describe("right sidebar shell", () => {
  test("commit box controls use their own row class, not the history row class", () => {
    const aside = setupDom();
    rightSidebar.initRightSidebar();

    const commitBox = aside.querySelector(".rs-commit-box");
    expect(commitBox).not.toBeNull();
    expect(commitBox?.querySelector(".rs-commit-bar")).not.toBeNull();
    // History rows are position:absolute; if the commit box reused their
    // class its controls get pinned to the left edge of the window.
    expect(commitBox?.querySelector(".rs-commit-row")).toBeNull();
  });

  test("the commit bar rule stays in normal flow", () => {
    const stylesDir = new URL("../styles/", import.meta.url);
    const css = readdirSync(stylesDir)
      .filter((file) => file.endsWith(".css"))
      .sort()
      .map((file) => readFileSync(new URL(file, stylesDir), "utf8"))
      .join("\n");
    const match = /\.rs-commit-bar\s*\{([^}]*)\}/.exec(css);
    expect(match).not.toBeNull();
    expect(match?.[1]).not.toContain("position: absolute");
  });

  test("the hidden file tree is not loaded until the Files tab opens", async () => {
    invokes.length = 0;
    setupDom();
    rightSidebar.initRightSidebar();
    await flush();
    expect(invokes).toContain("git_status");
    expect(invokes).not.toContain("file_list");

    document
      .querySelector<HTMLButtonElement>('.rs-tab[data-tab="files"]')!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    expect(invokes).toContain("file_list");
  });

  test("expanding a folder renders its contents once the load finishes", async () => {
    const entry = (name: string, path: string, isDir: boolean) => ({
      name,
      path,
      isDir,
      isSymlink: false,
      hidden: false,
    });
    fileListResults = {
      "/home/me/project": [entry("src", "/home/me/project/src", true)],
      "/home/me/project/src": [entry("main.ts", "/home/me/project/src/main.ts", false)],
    };

    const settle = () => new Promise((resolve) => setTimeout(resolve, 25));
    setupDom();
    rightSidebar.initRightSidebar();
    rightSidebar.refreshRightSidebar();
    await settle();

    document
      .querySelector<HTMLButtonElement>('.rs-tab[data-tab="files"]')!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await settle();

    const dirRow = document.querySelector<HTMLElement>(
      '.rs-file-row[title="/home/me/project/src"]',
    );
    expect(dirRow).not.toBeNull();
    dirRow!.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    // The row is rendered before `file_list` resolves; the explorer must
    // re-render when the request completes instead of showing "Loading…".
    await settle();

    expect(
      document.querySelector('.rs-file-row[title="/home/me/project/src/main.ts"]'),
    ).not.toBeNull();
    expect(document.querySelector(".rs-files-tree")?.textContent).not.toContain("Loading");
    fileListResults = {};
  });

  test("an unchanged git poll reuses the rendered git DOM", async () => {
    setupDom();
    rightSidebar.initRightSidebar();
    await flush();

    const branchBefore = document.querySelector(".rs-git-head")?.firstElementChild;
    expect(branchBefore).not.toBeNull();
    // Re-selecting Git triggers another refresh with identical mock data.
    document
      .querySelector<HTMLButtonElement>('.rs-tab[data-tab="git"]')!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    expect(document.querySelector(".rs-git-head")?.firstElementChild).toBe(branchBefore);
  });
});

describe("right sidebar DOM helpers", () => {
  afterEach(() => {
    jest.useRealTimers();
    rs.messageEl = null;
    rs.messageTimer = undefined;
  });

  test("shortOutput keeps the last few meaningful lines", () => {
    expect(dom.shortOutput("  \nfirst\n\nsecond\nthird\nfourth\n")).toBe("second · third · fourth");
    expect(dom.shortOutput("   \n\n ")).toBe("Done");
  });

  test("relativeTime renders coarse ages", () => {
    const now = Date.now() / 1000;
    expect(dom.relativeTime(0)).toBe("unknown");
    expect(dom.relativeTime(now - 10)).toBe("just now");
    expect(dom.relativeTime(now - 90)).toBe("1m ago");
    expect(dom.relativeTime(now - 7200)).toBe("2h ago");
    expect(dom.relativeTime(now - 3 * 86400)).toBe("3d ago");
    expect(dom.relativeTime(now - 14 * 86400)).toBe("14d ago");
    expect(dom.relativeTime(now - 60 * 86400)).toBe("2mo ago");
  });

  test("setMessage shows a transient status and clears it after a while", () => {
    jest.useFakeTimers();
    const el = document.createElement("span");
    rs.messageEl = el as unknown as HTMLElement;
    dom.setMessage("Committed", "ok");
    expect(el.textContent).toBe("Committed");
    expect(el.className).toBe("rs-message ok");
    expect(el.hidden).toBe(false);

    jest.advanceTimersByTime(6000);
    expect(el.textContent).toBe("");
    expect(el.hidden).toBe(true);
  });

  test("busy messages stay until replaced and an absent element is a no-op", () => {
    const el = document.createElement("span");
    rs.messageEl = el as unknown as HTMLElement;
    dom.setMessage("Pulling…", "busy");
    expect(el.hidden).toBe(false);
    expect(rs.messageTimer).toBeUndefined();

    rs.messageEl = null;
    expect(() => dom.setMessage("Pushing…", "error")).not.toThrow();
  });
});
