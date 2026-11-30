/**
 * Tests for project bootstrapping (bootstrap.ts): the empty-folder offer, the
 * dialog defaults, and the payload sent to the backend.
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
  "HTMLSelectElement",
  "Node",
  "Event",
  "KeyboardEvent",
  "MouseEvent",
  "CustomEvent",
  "getComputedStyle",
]) {
  g[key] = (win as unknown as Record<string, unknown>)[key];
}

const calls: {
  invoke: [string, Record<string, unknown> | undefined][];
  refresh: number;
} = { invoke: [], refresh: 0 };
let empty = true;
let bootstrapError: string | undefined;
let emptyCheckError: string | undefined;

mock.module("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: Record<string, unknown>) => {
    calls.invoke.push([cmd, args]);
    if (cmd === "project_is_empty") {
      if (emptyCheckError) throw emptyCheckError;
      return empty;
    }
    if (cmd === "project_bootstrap") {
      if (bootstrapError) throw bootstrapError;
      return {
        created: ["AGENTS.md", "README.md"],
        skipped: [],
        gitInitialized: true,
        committed: true,
        warning: null,
      };
    }
    return undefined;
  },
}));
mock.module("../right-sidebar", () => ({
  refreshRightSidebar: () => calls.refresh++,
}));

const { offerBootstrapIfEmpty, openBootstrapModal } = await import("../bootstrap");

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  document.body.replaceChildren();
  calls.invoke.length = 0;
  calls.refresh = 0;
  empty = true;
  bootstrapError = undefined;
  emptyCheckError = undefined;
});

describe("offerBootstrapIfEmpty", () => {
  test("shows the dialog for a blank project", async () => {
    await offerBootstrapIfEmpty("/projects/blank");

    expect(calls.invoke[0][0]).toBe("project_is_empty");
    expect(document.querySelector(".bootstrap-modal")).not.toBeNull();
  });

  test("does nothing for a non-empty project", async () => {
    empty = false;
    await offerBootstrapIfEmpty("/projects/full");

    expect(document.querySelector(".bootstrap-modal")).toBeNull();
  });

  test("ignores backend failures", async () => {
    emptyCheckError = "backend unavailable";
    await offerBootstrapIfEmpty("/projects/x");
    expect(document.querySelector(".bootstrap-modal")).toBeNull();
  });
});

describe("openBootstrapModal", () => {
  test("defaults to a starter set with the folder name", async () => {
    void openBootstrapModal("/home/me/cool-project");
    await flush();

    const name = document.querySelector<HTMLInputElement>(".bootstrap-modal input[type=text]");
    expect(name?.value).toBe("cool-project");
    const checks = Array.from(
      document.querySelectorAll<HTMLInputElement>(".bootstrap-check input[type=checkbox]"),
    );
    expect(checks.map((input) => input.checked)).toEqual([true, true, true, true]);
    expect(document.querySelector<HTMLSelectElement>(".bootstrap-license select")?.value).toBe("");
  });

  test("sends the selected options and reports the result", async () => {
    const closed = openBootstrapModal("/home/me/demo");
    await flush();

    const name = document.querySelector<HTMLInputElement>(".bootstrap-modal input[type=text]")!;
    name.value = "Demo App";
    const checks = document.querySelectorAll<HTMLInputElement>(
      ".bootstrap-check input[type=checkbox]",
    );
    checks[2].checked = false; // .gitignore off
    checks[3].checked = false; // git off
    const license = document.querySelector<HTMLSelectElement>(".bootstrap-license select")!;
    license.value = "mit";
    document.querySelector<HTMLButtonElement>(".settings-done")!.click();
    await closed;

    const call = calls.invoke.find(([cmd]) => cmd === "project_bootstrap");
    expect(call?.[1]).toEqual({
      options: {
        name: "Demo App",
        agents: true,
        readme: true,
        gitignore: false,
        license: "mit",
        git: false,
      },
    });
    expect(document.querySelector(".bootstrap-modal")).toBeNull();
    expect(document.querySelector(".bootstrap-toast")?.textContent).toContain("2 files created");
    expect(calls.refresh).toBe(1);
  });

  test("cancel closes without invoking the backend", async () => {
    const closed = openBootstrapModal("/home/me/demo");
    await flush();
    document.querySelector<HTMLButtonElement>(".settings-reset")!.click();
    await closed;

    expect(calls.invoke.some(([cmd]) => cmd === "project_bootstrap")).toBe(false);
    expect(document.querySelector(".bootstrap-modal")).toBeNull();
  });

  test("keeps the dialog open and shows the error when bootstrapping fails", async () => {
    bootstrapError = "disk is full";
    const closed = openBootstrapModal("/home/me/demo");
    await flush();
    document.querySelector<HTMLButtonElement>(".settings-done")!.click();
    await flush();
    await flush();

    expect(document.querySelector(".bootstrap-modal")).not.toBeNull();
    expect(document.querySelector(".bootstrap-status")?.textContent).toContain("disk is full");
    document.querySelector<HTMLButtonElement>(".settings-reset")!.click();
    await closed;
  });
});
