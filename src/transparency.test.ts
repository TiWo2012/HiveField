/**
 * Headless checks for the transparent-window feature.
 *
 * Real visual verification needs a running app on each platform (see
 * `docs/TRANSPARENCY.md`), but the wiring that is easy to break is asserted
 * here: the Tauri window config, the matching Cargo feature that makes macOS
 * honour it, the CSS rules that let the desktop show through, and the
 * per-theme color conversion used at render time.
 */

import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { DEFAULT_SETTINGS, OPACITY_MAX, OPACITY_MIN } from "./settings";
import { hexToRgba } from "./terminal";
import { THEMES } from "./themes";

const root = join(import.meta.dir, "..");
const read = (path: string): string => readFileSync(join(root, path), "utf8");
/** All global stylesheets, split under src/styles/* (see src/styles.css). */
const readStyles = (): string =>
  [
    read("src/styles.css"),
    ...readdirSync(join(root, "src/styles"))
      .filter((file) => file.endsWith(".css"))
      .sort()
      .map((file) => read(`src/styles/${file}`)),
  ].join("\n");

const HEX_RE = /^#[0-9a-fA-F]{6}$/;
const RGBA_RE = /^rgba\(\d{1,3}, \d{1,3}, \d{1,3}, (?:0\.\d+|1)\)$/;

describe("Tauri window transparency config", () => {
  const config = JSON.parse(read("src-tauri/tauri.conf.json"));

  test("the main window is created with transparency enabled", () => {
    expect(config.app.windows.length).toBeGreaterThan(0);
    for (const window of config.app.windows) {
      expect(window.transparent).toBe(true);
    }
  });

  test("macOS private API is enabled (required for transparency there)", () => {
    // Tauri ignores `transparent` on macOS unless the feature is compiled in;
    // tauri-build also refuses to build when this flag and Cargo.toml drift.
    expect(config.app.macOSPrivateApi).toBe(true);
    const cargo = read("src-tauri/Cargo.toml");
    expect(cargo).toMatch(/tauri\s*=\s*\{[\s\S]*?features\s*=\s*\[[^\]]*"macos-private-api"/);
  });

  test("extra windows request transparency unconditionally", () => {
    const source = read("src-tauri/src/windows.rs");
    expect(source).toMatch(/builder\s*=\s*builder\.transparent\(true\)/);
    // Regression guard: the call used to be cfg-gated off on macOS, which made
    // "New Window" opaque even after the main window gained transparency.
    expect(source).not.toMatch(
      /#\[cfg\(not\(target_os = "macos"\)\)\]\s*\{?\s*builder\s*=\s*builder\.transparent/,
    );
  });
});

describe("transparency CSS", () => {
  const css = readStyles();

  test("the window root and body become transparent in transparent mode", () => {
    expect(css).toMatch(/:root\[data-transparent="true"\][\s\S]{0,160}?background:\s*transparent/);
  });

  test("the terminal panel drops its opaque fill and blurs the desktop", () => {
    expect(css).toMatch(
      /\[data-transparent="true"\] \.terminal-panel[\s\S]{0,200}?background:\s*transparent/,
    );
    expect(css).toMatch(/backdrop-filter:\s*blur\(/);
    expect(css).toMatch(/-webkit-backdrop-filter:\s*blur\(/);
  });

  test("the dockview chrome lets the desktop through behind terminals", () => {
    expect(css).toMatch(
      /\[data-transparent="true"\] \.dockview-theme-hivefield[\s\S]{0,160}?--dv-group-view-background-color:\s*transparent/,
    );
  });
});

describe("theme transparency treatment", () => {
  test("every theme defines fully opaque base colors (alpha is added at render time)", () => {
    for (const theme of THEMES) {
      expect(theme.terminal.background, `${theme.id} terminal.background`).toMatch(HEX_RE);
      expect(theme.ui.base, `${theme.id} ui.base`).toMatch(HEX_RE);
      expect(theme.ui.crust, `${theme.id} ui.crust`).toMatch(HEX_RE);
    }
  });

  test("every theme converts to a valid rgba at both opacity bounds", () => {
    for (const theme of THEMES) {
      for (const alpha of [OPACITY_MIN, 0.5, OPACITY_MAX]) {
        const rgba = hexToRgba(theme.terminal.background ?? "", alpha);
        expect(rgba, `${theme.id} @ ${alpha}`).toMatch(RGBA_RE);
      }
    }
  });

  test("transparency is opt-in: the default opacity is fully opaque", () => {
    expect(DEFAULT_SETTINGS.backgroundOpacity).toBe(OPACITY_MAX);
    expect(OPACITY_MIN).toBeGreaterThan(0);
    expect(OPACITY_MIN).toBeLessThan(OPACITY_MAX);
  });
});
