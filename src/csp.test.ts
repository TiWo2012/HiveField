/**
 * Regression guard for the webview Content-Security-Policy.
 *
 * xterm.js's DOM renderer injects a <style> element with the active theme's
 * palette rules and sets inline `style` attributes on every colored cell.
 * Tauri's asset-CSP modification appends a nonce/hash to `style-src` whenever
 * the built HTML contains a <style> element (index.html does), and per the
 * CSP spec a nonce or hash makes browsers ignore `'unsafe-inline'`. That
 * silently blocked xterm's dynamic styles, so every terminal glyph painted
 * black on the theme background.
 *
 * Keep `'unsafe-inline'` for styles and opt `style-src` out of Tauri's CSP
 * rewriting so those runtime styles stay allowed.
 */

import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dir, "..");
const config = JSON.parse(readFileSync(join(root, "src-tauri/tauri.conf.json"), "utf8"));
const security = config.app?.security ?? {};

describe("webview CSP allows xterm's runtime styles", () => {
  test("style-src keeps 'self' and 'unsafe-inline'", () => {
    const csp: string = security.csp ?? "";
    const styleSrc = csp
      .split(";")
      .map((directive) => directive.trim())
      .find((directive) => directive.startsWith("style-src "));
    expect(styleSrc).toBeDefined();
    expect(styleSrc).toContain("'self'");
    expect(styleSrc).toContain("'unsafe-inline'");
  });

  test("Tauri does not rewrite style-src with nonces/hashes", () => {
    const disabled = security.dangerousDisableAssetCspModification;
    expect(Array.isArray(disabled)).toBe(true);
    expect(disabled).toContain("style-src");
  });
});
