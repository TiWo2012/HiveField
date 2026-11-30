/**
 * Runs the DOM/Tauri-mocking module tests in an isolated Bun process.
 *
 * Those suites use `mock.module()` to replace app modules (sessions, settings,
 * the Tauri APIs, …). Bun's module mocks are process-global, so in a shared
 * run they would leak into the other test files (and vice versa). `bun test
 * --isolate` gives each file its own module registry, which is exactly what
 * these tests need. Keeping the cases out of the default discovery glob
 * (`*.case.ts`) and driving them from here means a plain `bun test` stays
 * green without every other suite having to opt into isolation.
 */

import { expect, test } from "bun:test";
import { join } from "node:path";

const CASES = [
  "bell",
  "bootstrap",
  "clipboard",
  "context-menu",
  "diagnostics",
  "file-drop",
  "keyboard",
  "main",
  "menus",
  "open-directory",
  "palette",
  "palette-items",
  "right-sidebar",
  "search",
  "settings-ui",
  "settings-ui-general",
  "sidebar",
  "splash",
  "status-bar",
  "task-dispatch",
  "terminal",
  "titles",
  "todotxt",
  "update-prompt",
  "updater",
  "web-dashboard",
  "windows",
  "workspace",
];

const root = join(import.meta.dir, "..");

test(
  "isolated frontend module suites pass",
  () => {
    const files = CASES.map((name) => `./src/test-cases/${name}.case.ts`);
    const result = Bun.spawnSync({
      cmd: [process.execPath, "test", "--isolate", ...files],
      cwd: root,
      stdout: "pipe",
      stderr: "pipe",
      env: { ...process.env, NO_COLOR: "1" },
    });
    const output = `${result.stdout.toString()}\n${result.stderr.toString()}`.trim();
    expect(result.exitCode, output).toBe(0);
  },
  { timeout: 30_000 },
);
