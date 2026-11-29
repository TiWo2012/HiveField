/**
 * Cross-platform contract test for release-asset names.
 *
 * `install-assets.json` at the repo root is the single source of truth for how
 * release assets are named. Three consumers must agree with it:
 *
 *   - src-tauri/src/updater.rs  (embeds the JSON via include_str!)
 *   - install.sh                (builds names in asset_candidates)
 *   - install.ps1               (builds $asset for Windows)
 *
 * This suite parses the two installers as text and checks the Rust side embeds
 * the manifest; the Rust unit tests assert the embedded values render back to
 * the same names. Nothing here shells out, so it also runs on Windows where
 * bash is unavailable, and it never touches the network.
 */

import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");

interface AssetContract {
  repo: string;
  binary: string;
  windowsBinarySuffix: string;
  checksums: string;
  platforms: { os: string[]; arch: string[] };
  templates: {
    unixArchive: string;
    unixBinary: string;
    windowsBinary: string;
    fallbackBinary: string;
  };
}

const read = (rel: string) => readFileSync(join(ROOT, rel), "utf8");
const contract: AssetContract = JSON.parse(read("install-assets.json"));
const installSh = read("install.sh");
const installPs1 = read("install.ps1");
const updaterRs = read(join("src-tauri", "src", "updater", "asset.rs"));

/** Render a template the way install.sh would, using its shell variables. */
function shellRender(template: string): string {
  return template
    .replaceAll("{os}", "$os_key")
    .replaceAll("{arch}", "$arch")
    .replaceAll("{bin}", "$BIN_NAME");
}

/** Render a template the way install.ps1 would, using its `$arch`. */
function psRender(template: string): string {
  return template.replaceAll("{arch}", "$arch").replaceAll("{os}", "windows");
}

/** The body of a shell function, from its declaration to the closing brace. */
function shellFunction(source: string, name: string): string {
  const start = source.indexOf(`${name}() {`);
  expect(start).toBeGreaterThanOrEqual(0);
  const end = source.indexOf("\n}", start);
  expect(end).toBeGreaterThan(start);
  return source.slice(start, end);
}

/** Base64 body of the PNG install.sh embeds for the Linux .desktop entry. */
function embeddedIconBlob(): string {
  const body = shellFunction(installSh, "install_bundled_icon");
  const match = body.match(
    /<<'HIVEIELD_ICON_PNG'\n([A-Za-z0-9+/=\n]+)\nHIVEIELD_ICON_PNG/,
  );
  expect(match).not.toBeNull();
  return match?.[1].replaceAll("\n", "") ?? "";
}

describe("install asset contract", () => {
  test("the manifest covers the supported os/arch keys", () => {
    expect(contract.platforms.os).toContain("linux");
    expect(contract.platforms.os).toContain("macos");
    expect(contract.platforms.os).toContain("windows");
    expect(contract.platforms.arch).toContain("x86_64");
    expect(contract.platforms.arch).toContain("aarch64");
    expect(contract.binary).toBe("hivefield");
    expect(contract.templates.fallbackBinary).toBe(contract.binary);
    expect(contract.checksums).toBe("checksums.txt");
  });

  test("the updater asset module embeds the manifest instead of hard-coding names", () => {
    expect(updaterRs).toContain('include_str!("../../../install-assets.json")');
    // The consts shared with the shell installers are still asserted from
    // Rust by embedded_contract_matches_the_public_constants.
    expect(updaterRs).toContain('pub const REPO: &str = "TiWo2012/HiveField";');
    expect(updaterRs).toContain('pub const CHECKSUMS_NAME: &str = "checksums.txt";');
    expect(updaterRs).toContain('pub const BIN_NAME: &str = "hivefield";');
  });

  test("install.sh agrees on the repo, binary, and checksum names", () => {
    expect(installSh).toContain(`REPO="${contract.repo}"`);
    expect(installSh).toContain(`BIN_NAME="${contract.binary}"`);
    expect(installSh).toContain(contract.checksums);
  });

  test("install.sh builds the same candidate names", () => {
    const body = shellFunction(installSh, "asset_candidates");
    expect(body).toContain(`"${shellRender(contract.templates.unixArchive)}"`);
    expect(body).toContain(`"${shellRender(contract.templates.unixBinary)}"`);
    expect(body).toContain(`"${shellRender(contract.templates.windowsBinary)}"`);
    // The plain-binary fallback is emitted via the BIN_NAME variable.
    expect(body).toContain(`"$BIN_NAME"`);
  });

  test("install.ps1 agrees on the repo, binary, and checksum names", () => {
    expect(installPs1).toContain(`'${contract.repo}'`);
    expect(installPs1).toContain(
      `$binName = '${contract.binary}${contract.windowsBinarySuffix}'`,
    );
    expect(installPs1).toContain(contract.checksums);
  });

  test("install.ps1 downloads the same Windows asset name", () => {
    expect(installPs1).toContain(
      `$asset = "${psRender(contract.templates.windowsBinary)}"`,
    );
  });

  test("install.sh embeds the current app icon", () => {
    // The Linux .desktop entry falls back to this blob when a release ships
    // no hivefield.png, so it must track src-tauri/icons/128x128.png.
    const png = readFileSync(join(ROOT, "src-tauri", "icons", "128x128.png"));
    expect(embeddedIconBlob()).toBe(png.toString("base64"));
  });

  test("every rendered asset name is unique and platform-shaped", () => {
    const names = new Set<string>();
    for (const os of contract.platforms.os) {
      for (const arch of contract.platforms.arch) {
        const template =
          os === "windows"
            ? contract.templates.windowsBinary
            : contract.templates.unixArchive;
        const name = template
          .replaceAll("{os}", os)
          .replaceAll("{arch}", arch);
        expect(names.has(name)).toBe(false);
        names.add(name);
        expect(name).toContain(`-${arch}`);
        expect(name.startsWith(`${contract.binary}-`)).toBe(true);
        expect(name.endsWith(os === "windows" ? ".exe" : ".tar.gz")).toBe(true);
      }
    }
  });
});
