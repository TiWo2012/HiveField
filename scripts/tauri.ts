#!/usr/bin/env bun
/**
 * Wrapper for the Tauri CLI used by `bun run tauri ...`.
 *
 * `tauri dev` normally watches the source tree and serves the frontend from a
 * built-in hot-reload dev server. That makes the running app rebuild/restart
 * whenever files change (for example when another branch is merged), which is
 * disruptive during development. Always disable both for `dev`; other Tauri
 * subcommands are forwarded unchanged.
 */
import { spawnSync } from "node:child_process";

const args = process.argv.slice(2);

if (args[0] === "dev") {
  for (const flag of ["--no-watch", "--no-dev-server"]) {
    if (!args.includes(flag)) args.push(flag);
  }
}

const result = spawnSync("tauri", args, {
  stdio: "inherit",
  shell: process.platform === "win32",
});

if (result.error) {
  console.error(`tauri: ${result.error.message}`);
  process.exit(1);
}
process.exit(result.status ?? 1);
