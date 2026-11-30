/**
 * Tests for the welcome screen (splash.ts): resume/skip/quick-start wiring,
 * recent-project rendering (including missing directories), forget + refresh,
 * and drag-drop dismissal.
 */

import { beforeEach, describe, expect, mock, test } from "bun:test";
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

interface Project {
  cwd: string;
  lastOpened: number;
  exists: boolean;
}

let projects: Project[] = [];
let projectCalls = 0;
const invokes: Array<{ cmd: string; args: unknown }> = [];
mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: unknown) => {
    invokes.push({ cmd, args });
    if (cmd === "projects_list") {
      projectCalls++;
      return projects;
    }
    return undefined;
  },
}));

let dropHandler: ((event: { payload: unknown }) => void) | undefined;
let unlistened = 0;
mock.module("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (handler: (event: { payload: unknown }) => void) => {
      dropHandler = handler;
      return () => {
        unlistened++;
      };
    },
  }),
}));

const { mountSplash } = await import("../splash");

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

const callbacks = {
  onContinue: 0,
  onOpenProject: [] as string[],
  onDropPath: [] as string[],
  onNewSession: [] as string[],
  onSkip: 0,
  onForgetProject: [] as string[],
  onBootstrap: 0,
};

const quickAgents = [
  { mode: "opencode", label: "opencode", icon: "✦" },
  { mode: "codex", label: "Codex", icon: "◈" },
];

function mount(overrides: Record<string, unknown> = {}) {
  const container = document.createElement("div");
  document.body.appendChild(container);
  return mountSplash(container as unknown as HTMLElement, {
    cwd: "/home/me/project",
    hasSavedWorkspace: true,
    hasDefaultSession: true,
    quickAgents,
    onContinue: () => callbacks.onContinue++,
    onOpenProject: (cwd) => callbacks.onOpenProject.push(cwd),
    onDropPath: (path) => callbacks.onDropPath.push(path),
    onNewSession: (mode) => callbacks.onNewSession.push(mode),
    onSkip: () => callbacks.onSkip++,
    onForgetProject: async (cwd) => {
      callbacks.onForgetProject.push(cwd);
    },
    onBootstrap: () => callbacks.onBootstrap++,
    ...overrides,
  });
}

beforeEach(() => {
  document.body.replaceChildren();
  projects = [];
  projectCalls = 0;
  invokes.length = 0;
  dropHandler = undefined;
  unlistened = 0;
  callbacks.onContinue = 0;
  callbacks.onOpenProject = [];
  callbacks.onDropPath = [];
  callbacks.onNewSession = [];
  callbacks.onSkip = 0;
  callbacks.onForgetProject = [];
  callbacks.onBootstrap = 0;
});

describe("layout", () => {
  test("renders the brand, current directory and resume label", async () => {
    mount();
    await flush();
    expect(document.getElementById("splash")).not.toBeNull();
    expect(document.querySelector(".splash-brand h1")?.textContent).toBe("hiveField");
    expect(document.querySelector(".splash-cwd .project-name")?.textContent).toBe("project");
    expect(document.querySelector(".splash-cwd .project-path")?.textContent).toBe(
      "/home/me/project",
    );
    expect(document.querySelector(".splash-resume .resume-label")?.textContent).toBe(
      "Continue latest session",
    );
    expect(document.querySelector(".splash-resume-hint")?.textContent).toContain(
      "Resumes the last layout",
    );
    expect(document.querySelector(".splash-resume")?.getAttribute?.("type") ?? "button").toBe(
      "button",
    );
    expect(document.activeElement).toBe(document.querySelector(".splash-resume"));
  });

  test("labels the resume action for fresh and empty starts", async () => {
    const first = mount({ hasSavedWorkspace: false, hasDefaultSession: true });
    await flush();
    expect(document.querySelector(".splash-resume .resume-label")?.textContent).toBe(
      "Start a session here",
    );
    expect(document.querySelector(".splash-skip")?.textContent).toContain("fresh session");
    first.hide();

    const second = mount({ hasSavedWorkspace: false, hasDefaultSession: false });
    await flush();
    expect(document.querySelector(".splash-resume .resume-label")?.textContent).toBe(
      "Start with an empty workspace",
    );
    expect(document.querySelector(".splash-skip")?.textContent).toContain("empty workspace");
    second.hide();
  });

  test("renders one quick-start button per agent, the first primary", async () => {
    mount();
    await flush();
    const buttons = Array.from(document.querySelectorAll<HTMLButtonElement>(".splash-action"));
    expect(buttons.map((b) => b.textContent)).toEqual(["✦ opencode", "◈ Codex"]);
    expect(buttons[0].classList.contains("primary")).toBe(true);
    buttons[1].dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(callbacks.onNewSession).toEqual(["codex"]);
  });

  test("offers bootstrapping for a blank directory as the primary action", async () => {
    mount({ cwdIsEmpty: true });
    await flush();
    const buttons = Array.from(document.querySelectorAll<HTMLButtonElement>(".splash-action"));
    expect(buttons.map((b) => b.textContent)).toEqual([
      "✦ Bootstrap project",
      "✦ opencode",
      "◈ Codex",
    ]);
    expect(buttons[0].classList.contains("primary")).toBe(true);
    buttons[0].dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(callbacks.onBootstrap).toBe(1);
    expect(document.querySelector("#splash")).toBeNull();
  });
});

describe("recent projects", () => {
  test("renders existing and missing projects, skipping the current cwd", async () => {
    projects = [
      { cwd: "/home/me/project", lastOpened: Date.now(), exists: true },
      { cwd: "/home/me/other", lastOpened: Date.now() - 2 * 60 * 60_000, exists: true },
      { cwd: "/home/me/gone", lastOpened: 0, exists: false },
    ];
    mount();
    await flush();
    const rows = Array.from(document.querySelectorAll<HTMLElement>(".splash-project"));
    expect(rows).toHaveLength(2);
    expect(rows[0].querySelector(".project-name")?.textContent).toBe("other");
    expect(rows[0].querySelector(".project-path")?.textContent).toContain("2h ago");
    expect(rows[1].classList.contains("missing")).toBe(true);
    expect(rows[1].getAttribute("aria-disabled")).toBe("true");
    expect(rows[1].querySelector(".project-path")?.textContent).toContain("missing");
    expect(document.querySelector<HTMLElement>(".splash-empty")?.style.display).toBe("none");
  });

  test("shows the empty state when there is nothing to list", async () => {
    mount();
    await flush();
    expect(document.querySelectorAll(".splash-project")).toHaveLength(0);
    expect(document.querySelector<HTMLElement>(".splash-empty")?.style.display).toBe("");
  });

  test("clicking an existing project opens it and dismisses the splash", async () => {
    projects = [{ cwd: "/home/me/other", lastOpened: Date.now(), exists: true }];
    mount();
    await flush();
    document
      .querySelector<HTMLElement>(".splash-project")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(callbacks.onOpenProject).toEqual(["/home/me/other"]);
    expect(document.getElementById("splash")).toBeNull();
  });

  test("Enter on a focused project row opens it", async () => {
    projects = [{ cwd: "/home/me/other", lastOpened: Date.now(), exists: true }];
    mount();
    await flush();
    const row = document.querySelector<HTMLElement>(".splash-project")!;
    const event = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true });
    row.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    expect(callbacks.onOpenProject).toEqual(["/home/me/other"]);
  });

  test("missing projects cannot be opened", async () => {
    projects = [{ cwd: "/home/me/gone", lastOpened: 0, exists: false }];
    mount();
    await flush();
    document
      .querySelector<HTMLElement>(".splash-project")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(callbacks.onOpenProject).toEqual([]);
  });

  test("forget removes the project and refreshes the list", async () => {
    projects = [{ cwd: "/home/me/other", lastOpened: Date.now(), exists: true }];
    mount();
    await flush();
    expect(projectCalls).toBe(1);
    // The next fetch reflects the forgotten project.
    queueMicrotask(() => {
      projects = [];
    });
    document
      .querySelector<HTMLButtonElement>(".project-forget")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await flush();
    await flush();
    expect(callbacks.onForgetProject).toEqual(["/home/me/other"]);
    expect(projectCalls).toBeGreaterThanOrEqual(2);
    expect(document.querySelectorAll(".splash-project")).toHaveLength(0);
  });
});

describe("actions and drag/drop", () => {
  test("Continue and Skip call their callbacks", async () => {
    const splash = mount();
    await flush();
    document
      .querySelector<HTMLButtonElement>(".splash-resume")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(callbacks.onContinue).toBe(1);
    expect(document.getElementById("splash")).toBeNull();

    const second = mount();
    await flush();
    document
      .querySelector<HTMLButtonElement>(".splash-skip")!
      .dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(callbacks.onSkip).toBe(1);
    // Skip delegates hiding to the caller (it may need to open a session).
    expect(document.getElementById("splash")).not.toBeNull();
    second.hide();
    splash.hide();
  });

  test("hide is idempotent and unlistens the drop handler", async () => {
    const splash = mount();
    await flush();
    splash.hide();
    splash.hide();
    expect(document.getElementById("splash")).toBeNull();
    expect(unlistened).toBe(1);
  });

  test("dragover shows a drop hint, leave clears it, drop opens the path", async () => {
    mount();
    await flush();
    dropHandler?.({ payload: { type: "enter" } });
    expect(document.getElementById("splash")?.classList.contains("dragover")).toBe(true);
    expect(document.querySelector(".splash-drop-hint")?.textContent).toBe("Drop to continue");

    dropHandler?.({ payload: { type: "leave" } });
    expect(document.querySelector(".splash-drop-hint")).toBeNull();

    dropHandler?.({ payload: { type: "drop", paths: ["/home/me/dropped"] } });
    expect(callbacks.onDropPath).toEqual(["/home/me/dropped"]);
    expect(document.getElementById("splash")).toBeNull();
  });

  test("dropping a non-file drag keeps the splash open", async () => {
    mount();
    await flush();
    dropHandler?.({ payload: { type: "drop", paths: [] } });
    expect(callbacks.onDropPath).toEqual([]);
    expect(document.getElementById("splash")).not.toBeNull();
  });
});
