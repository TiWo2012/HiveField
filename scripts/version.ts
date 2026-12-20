#!/usr/bin/env bun
/**
 * Single source of truth for the app version.
 *
 * The version is stored in files that must always agree:
 *   - package.json                       ("version")
 *   - Cargo.toml                         ([workspace.package] version)
 *   - Cargo.lock                         (every workspace crate)
 *
 * Usage:
 *   bun scripts/version.ts show                 # print the current version
 *   bun scripts/version.ts check                # verify all files agree
 *   bun scripts/version.ts bump patch           # bump (major|minor|patch)
 *   bun scripts/version.ts bump 0.3.0           # set an exact version
 *   bun scripts/version.ts verify-tag v0.2.0    # tag must match the version
 *
 * Build-style tags (`v0.2.0-build.42`) and dev prerelease tags
 * (`v0.2.0-dev.42`) are accepted by `verify-tag`: the trailing CI suffix is
 * stripped before comparing, because it is minted by CI and is not part of
 * the checked-in version.
 */

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const PACKAGE_JSON = join(ROOT, "package.json");
const CARGO_TOML = join(ROOT, "Cargo.toml");
const CARGO_LOCK = join(ROOT, "Cargo.lock");

/** Crates in the root workspace whose Cargo.lock entries track the app version. */
const WORKSPACE_CRATES = [
  "hivefield-app",
  "hivefield-gfx",
  "hivefield-gfx-vk",
  "hivefield-render",
  "hivefield-term",
];

const SEMVER =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$/;

type BumpKind = "major" | "minor" | "patch";

function fail(message: string): never {
  console.error(`version: ${message}`);
  process.exit(1);
}

function readText(path: string): string {
  return readFileSync(path, "utf8");
}

function packageVersion(): string {
  return JSON.parse(readText(PACKAGE_JSON)).version;
}

function workspaceCargoVersion(): string {
  const text = readText(CARGO_TOML);
  const workspace = text.match(/^\[workspace\.package\]\s*$([\s\S]*?)(?=^\[|\Z)/m);
  const section = workspace ? workspace[1] : text;
  const match = section.match(/^version\s*=\s*"([^"]+)"/m);
  if (!match) fail(`could not find [workspace.package].version in ${CARGO_TOML}`);
  return match[1];
}

function lockPackageVersion(name: string): string | null {
  if (!existsSync(CARGO_LOCK)) return null;
  const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = readText(CARGO_LOCK).match(
    new RegExp(`^name = "${escaped}"\\nversion = "([^"]+)"`, "m"),
  );
  return match ? match[1] : null;
}

function lockVersions(): Record<string, string | null> {
  const out: Record<string, string | null> = {};
  for (const name of WORKSPACE_CRATES) {
    out[`Cargo.lock (${name})`] = lockPackageVersion(name);
  }
  return out;
}

function versions(): Record<string, string | null> {
  return {
    "package.json": packageVersion(),
    "Cargo.toml": workspaceCargoVersion(),
    ...lockVersions(),
  };
}

/** Compare every file and exit non-zero (with a table) when they differ. */
function check(): string {
  const found = versions();
  const entries = Object.entries(found).filter(
    (entry): entry is [string, string] => entry[1] !== null,
  );
  const unique = new Set(entries.map(([, version]) => version));

  if (unique.size !== 1) {
    console.error("version: files disagree:");
    for (const [file, version] of entries) {
      console.error(`  ${file.padEnd(34)} ${version ?? "(missing)"}`);
    }
    console.error(
      "version: run `bun run version:bump <major|minor|patch|x.y.z>` to align them",
    );
    process.exit(1);
  }

  const [version] = [...unique];
  if (!SEMVER.test(version)) {
    fail(`"${version}" is not a valid semver version`);
  }
  return version;
}

function nextVersion(current: string, kind: BumpKind): string {
  const match = current.match(/^(\d+)\.(\d+)\.(\d+)(?:[-+].*)?$/);
  if (!match) fail(`cannot bump invalid version "${current}"`);
  let [, major, minor, patch] = match.map(Number);
  if (kind === "major") {
    major += 1;
    minor = 0;
    patch = 0;
  } else if (kind === "minor") {
    minor += 1;
    patch = 0;
  } else {
    patch += 1;
  }
  return `${major}.${minor}.${patch}`;
}

function replaceFirst(text: string, pattern: RegExp, next: string): string {
  if (!pattern.test(text)) return text;
  return text.replace(pattern, (_all, prefix: string, suffix: string) =>
    `${prefix}${next}${suffix}`,
  );
}

function bump(target: string): void {
  const current = check();
  let next: string;

  if (target === "major" || target === "minor" || target === "patch") {
    next = nextVersion(current, target);
  } else {
    next = target.replace(/^v/, "");
    if (!SEMVER.test(next)) fail(`"${target}" is not a valid semver version`);
  }

  if (next === current) {
    console.log(`version: already at ${current}; nothing to do`);
    return;
  }

  writeFileSync(
    PACKAGE_JSON,
    replaceFirst(readText(PACKAGE_JSON), /("version"\s*:\s*")[^"]+(")/, next),
  );

  // Bump only the [workspace.package] version, leaving other sections alone.
  const cargoToml = readText(CARGO_TOML).replace(
    /^(\[workspace\.package\]\s*$[\s\S]*?^version\s*=\s*")[^"]+(")/m,
    `$1${next}$2`,
  );
  writeFileSync(CARGO_TOML, cargoToml);

  if (existsSync(CARGO_LOCK)) {
    let lock = readText(CARGO_LOCK);
    for (const name of WORKSPACE_CRATES) {
      const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
      lock = lock.replace(
        new RegExp(`(^name = "${escaped}"\\nversion = ")[^"]+(")`, "m"),
        `$1${next}$2`,
      );
    }
    writeFileSync(CARGO_LOCK, lock);
  }

  const verified = check();
  console.log(`version: ${current} -> ${verified}`);
  console.log("version: updated package.json, Cargo.toml, Cargo.lock");
}

/** Validate that a release tag refers to the checked-in version. */
function verifyTag(tag: string): void {
  const current = check();
  const normalized = tag
    .trim()
    .replace(/^v/, "")
    .replace(/-(build|dev)\.\d+$/, "");
  if (normalized !== current) {
    fail(
      `tag "${tag}" does not match the checked-in version "${current}" ` +
        `(expected v${current}, optionally with -build.<n> or -dev.<n>)`,
    );
  }
  console.log(`version: tag ${tag} matches ${current}`);
}

function main(argv: string[]): void {
  const [command, argument] = argv;

  switch (command) {
    case "show":
      console.log(check());
      break;
    case "check":
      console.log(`version: ${check()} (all files agree)`);
      break;
    case "bump":
      if (!argument) fail("usage: bun scripts/version.ts bump <major|minor|patch|x.y.z>");
      bump(argument);
      break;
    case "verify-tag":
      if (!argument) fail("usage: bun scripts/version.ts verify-tag <tag>");
      verifyTag(argument);
      break;
    default:
      console.error(
        "usage: bun scripts/version.ts <show|check|bump|verify-tag> [argument]",
      );
      process.exit(1);
  }
}

main(process.argv.slice(2));
