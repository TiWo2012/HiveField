/**
 * Tests for the startup update prompt (update-prompt.ts): it checks once,
 * stays silent when there is no update or the check fails, shows the wide
 * modal for a newer release, and installs inline with progress reporting.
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
  "location",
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

interface Info {
  source: "stable" | "dev";
  currentVersion: string;
  latestVersion: string;
  publishedAt: string;
  changelog: string;
  htmlUrl: string;
  assetName: string;
  assetUrl: string;
  assetSize: number;
  installDir: string;
  updateAvailable: boolean;
}

const baseInfo: Info = {
  source: "stable",
  currentVersion: "1.0.0",
  latestVersion: "1.1.0",
  publishedAt: "2026-11-28T00:00:00Z",
  changelog: "## Changes\n- Faster startup\n",
  htmlUrl: "https://github.com/TiWo2012/HiveField/releases/tag/v1.1.0",
  assetName: "hivefield-linux-x86_64.tar.gz",
  assetUrl: "https://example.test/hivefield.tar.gz",
  assetSize: 1024,
  installDir: "/home/me/.local/bin",
  updateAvailable: true,
};

let checkResult: Info | undefined;
let checkError: string | undefined;
let devBuild = false;
let checks = 0;
let installs = 0;
let progressHandler: ((progress: { percent: number; total: number }) => void) | undefined;
let doneHandler: ((done: { version: string; path: string }) => void) | undefined;

mock.module("../updater", () => ({
  isDevBuild: async () => devBuild,
  checkForUpdates: async () => {
    checks++;
    if (checkError) throw checkError;
    return checkResult;
  },
  installUpdate: async () => {
    installs++;
    progressHandler?.({ percent: 50, total: 100 });
    doneHandler?.({ version: "1.1.0", path: "/home/me/.local/bin/hivefield" });
    return { version: "1.1.0", path: "/home/me/.local/bin/hivefield" };
  },
  onUpdateProgress: async (handler: (progress: { percent: number; total: number }) => void) => {
    progressHandler = handler;
    return () => {
      progressHandler = undefined;
    };
  },
  onUpdateDone: async (handler: (done: { version: string; path: string }) => void) => {
    doneHandler = handler;
    return () => {
      doneHandler = undefined;
    };
  },
}));

const { checkForUpdatesOnStartup, showUpdatePrompt } = await import("../update-prompt");

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  document.body.replaceChildren();
  checkResult = { ...baseInfo };
  checkError = undefined;
  devBuild = false;
  checks = 0;
  installs = 0;
  progressHandler = undefined;
  doneHandler = undefined;
});

describe("startup update check", () => {
  test("shows the prompt when a newer release exists", async () => {
    await checkForUpdatesOnStartup();
    const modal = document.querySelector(".update-prompt");
    expect(modal).not.toBeNull();
    expect(modal?.textContent).toContain("Update available");
    expect(modal?.querySelector(".update-prompt-version")?.textContent).toBe("v1.1.0");
    expect(modal?.querySelector(".update-prompt-running")?.textContent).toContain("v1.0.0");
    expect(modal?.querySelector(".update-prompt-notes")?.textContent).toContain("Faster startup");
  });

  test("does not check or prompt in a dev build", async () => {
    devBuild = true;
    await checkForUpdatesOnStartup();
    expect(checks).toBe(0);
    expect(document.querySelector(".update-prompt")).toBeNull();
  });

  test("stays silent when already up to date", async () => {
    checkResult = { ...baseInfo, updateAvailable: false };
    await checkForUpdatesOnStartup();
    expect(document.querySelector(".update-prompt")).toBeNull();
  });

  test("swallows a failed check", async () => {
    checkError = "network down";
    await checkForUpdatesOnStartup();
    expect(document.querySelector(".update-prompt")).toBeNull();
  });

  test("does not stack a second prompt", async () => {
    await checkForUpdatesOnStartup();
    showUpdatePrompt({ ...baseInfo });
    expect(document.querySelectorAll(".update-prompt")).toHaveLength(1);
  });
});

describe("update prompt actions", () => {
  test("Download & install reports progress and the installed version", async () => {
    showUpdatePrompt({ ...baseInfo });
    const install = document.querySelector<HTMLButtonElement>(".update-prompt .settings-done");
    install?.click();
    for (let i = 0; i < 5; i++) await flush();

    expect(installs).toBe(1);
    expect(document.querySelector(".settings-update-progress-label")?.textContent).toBe("50%");
    expect(document.querySelector(".update-prompt-status")?.textContent).toContain(
      "Installed v1.1.0",
    );
    expect(install?.textContent).toBe("Restart to finish");
  });

  test("Later dismisses the prompt without installing", () => {
    showUpdatePrompt({ ...baseInfo });
    const later = document.querySelector<HTMLButtonElement>(".update-prompt .settings-reset");
    later?.click();
    expect(document.querySelector(".update-prompt")).toBeNull();
    expect(installs).toBe(0);
  });

  test("does not stack on top of an existing modal", () => {
    const backdrop = document.createElement("div");
    backdrop.className = "settings-backdrop";
    document.body.appendChild(backdrop);
    showUpdatePrompt({ ...baseInfo });
    expect(document.querySelector(".update-prompt")).toBeNull();
  });
});
