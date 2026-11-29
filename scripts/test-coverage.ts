#!/usr/bin/env bun
/**
 * Run every frontend test in one coverage session, then enforce the gate.
 *
 * The DOM/Tauri-mocking suites live in `src/test-cases/*.case.ts` and need
 * `--isolate` because they replace modules with `mock.module()`. They are not
 * part of Bun's default discovery glob, and the plain `bun test` wrapper in
 * `src/frontend-cases.test.ts` spawns them in a *child* process — coverage
 * collected by that child never reaches the parent's lcov report.
 *
 * This runner drives the real files directly under a single `--isolate` run,
 * so both kinds of suite contribute to one accurate report. The wrapper is
 * skipped here (the case files it would spawn are already in the file list)
 * to avoid running them twice.
 */

import { rm } from "node:fs/promises";
import { join } from "node:path";

const root = join(import.meta.dir, "..");
const COVERAGE_DIR = "coverage";

/** Test files are discovered from source, not a hand-maintained list. */
const PATTERNS = ["src/**/*.test.ts", "scripts/**/*.test.ts", "src/test-cases/**/*.case.ts"];

/** The plain-test wrapper; its child suites are passed to this run directly. */
const EXCLUDED = new Set(["src/frontend-cases.test.ts"]);

const files: string[] = [];
for (const pattern of PATTERNS) {
  for await (const file of new Bun.Glob(pattern).scan({ cwd: root, onlyFiles: true })) {
    const relative = file.replaceAll("\\", "/");
    if (!EXCLUDED.has(relative)) files.push(`./${relative}`);
  }
}
files.sort();

await rm(join(root, COVERAGE_DIR), { recursive: true, force: true });

const result = Bun.spawnSync({
  cmd: [process.execPath, "test", "--isolate", "--coverage", ...files],
  cwd: root,
  stdout: "inherit",
  stderr: "inherit",
  env: { ...process.env, NO_COLOR: "1" },
});

if (result.exitCode !== 0) process.exit(result.exitCode ?? 1);

const gate = Bun.spawnSync({
  cmd: [process.execPath, "scripts/coverage-gate.ts", `${COVERAGE_DIR}/lcov.info`],
  cwd: root,
  stdout: "inherit",
  stderr: "inherit",
  env: { ...process.env, NO_COLOR: "1" },
});

process.exit(gate.exitCode ?? 1);
