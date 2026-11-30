/**
 * Tests for the right sidebar (right-sidebar.ts): shell construction and the
 * class separation between the commit box's action row and the absolutely
 * positioned commit-graph history rows.
 */

import { describe, expect, mock, test } from "bun:test";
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
mock.module("@tauri-apps/api/core", () => ({
  // Imported transitively by @tauri-apps/api/webview (via file-drop).
  SERIALIZE_TO_IPC_FN: "__TAURI_TO_IPC_KEY__",
  transformCallback: () => 0,
  Resource: class {},
  Channel: class {},
  invoke: async (cmd: string) => {
    invokes.push(cmd);
    if (cmd === "git_status") return emptyStatus;
    if (cmd === "git_log") return [];
    if (cmd === "git_branches") return { current: "dev", local: [], remote: [] };
    if (cmd === "workspace_cwd") return "/home/me/project";
    if (cmd === "file_list") return [];
    return undefined;
  },
}));

const rightSidebar = await import("../right-sidebar");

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
