#!/usr/bin/env bun
/**
 * Installs the repository's Git hooks without adding a dependency like husky.
 *
 * Git is pointed at `.githooks/` through `core.hooksPath`, so every checkout
 * (including linked worktrees) uses the hooks that ship with the source tree.
 *
 * Usage:
 *   bun run setup
 */

import { spawnSync } from "node:child_process";
import { chmodSync, readdirSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const HOOKS_DIR = ".githooks";

function git(args: string[]): string {
  const result = spawnSync("git", args, { cwd: ROOT, encoding: "utf8" });
  if (result.status !== 0) {
    process.stderr.write(result.stderr || `git ${args.join(" ")} failed\n`);
    process.exit(1);
  }
  return result.stdout.trim();
}

function fail(message: string): never {
  console.error(`setup: ${message}`);
  process.exit(1);
}

// Fail clearly when run from a source tarball rather than a Git checkout.
try {
  git(["rev-parse", "--git-dir"]);
} catch {
  fail("not inside a Git repository");
}

try {
  statSync(join(ROOT, HOOKS_DIR));
} catch {
  fail(`missing ${HOOKS_DIR}/ directory`);
}

git(["config", "core.hooksPath", HOOKS_DIR]);

// Executable bits normally survive Git, but enforce them here so a checkout
// with a relaxed `core.fileMode` still gets runnable hooks.
for (const name of readdirSync(join(ROOT, HOOKS_DIR))) {
  const path = join(ROOT, HOOKS_DIR, name);
  if (statSync(path).isFile()) chmodSync(path, 0o755);
}

console.log(`setup: Git hooks enabled (core.hooksPath -> ${HOOKS_DIR})`);
console.log("setup: pre-commit runs the build/typecheck/Rust tests for changed code");
console.log("setup: bypass with `git commit --no-verify` or `HF_SKIP_PRECOMMIT=1`");
