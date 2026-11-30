/**
 * Tests for the theme registry (themes.ts): every built-in theme must satisfy
 * the invariants the rest of the app relies on (unique ids, a complete
 * terminal palette, a valid color scheme, correctly-prefixed dockview theme),
 * and getTheme must resolve ids with a sane fallback.
 */

import { describe, expect, test } from "bun:test";
import { type ColorScheme, DEFAULT_THEME_ID, getTheme, THEMES } from "./themes";

const HEX_RE = /^#[0-9a-fA-F]{6}$/;
/** xterm's selectionBackground defaults to `${foreground}33` (alpha suffix). */
const HEX_OR_ALPHA_RE = /^#[0-9a-fA-F]{6}([0-9a-fA-F]{2})?$/;

/** Keys xterm's ITheme requires (16 colors + background/foreground/cursor). */
const TERMINAL_KEYS = [
  "background",
  "foreground",
  "cursor",
  "cursorAccent",
  "selectionBackground",
  "black",
  "red",
  "green",
  "yellow",
  "blue",
  "magenta",
  "cyan",
  "white",
  "brightBlack",
  "brightRed",
  "brightGreen",
  "brightYellow",
  "brightBlue",
  "brightMagenta",
  "brightCyan",
  "brightWhite",
] as const;

describe("theme registry invariants", () => {
  test("theme ids and names are unique and non-empty", () => {
    const ids = new Set<string>();
    const names = new Set<string>();
    for (const t of THEMES) {
      expect(t.id.length).toBeGreaterThan(0);
      expect(t.name.length).toBeGreaterThan(0);
      expect(ids.has(t.id)).toBe(false);
      expect(names.has(t.name)).toBe(false);
      ids.add(t.id);
      names.add(t.name);
    }
  });

  test("every theme declares a valid color scheme", () => {
    for (const t of THEMES) {
      expect(["light", "dark"]).toContain(t.colorScheme);
    }
  });

  test("every terminal palette is complete and hex", () => {
    for (const t of THEMES) {
      for (const key of TERMINAL_KEYS) {
        const value = (t.terminal as Record<string, unknown>)[key];
        expect(typeof value, `${t.id}.${key} missing`).toBe("string");
        const re = key === "selectionBackground" ? HEX_OR_ALPHA_RE : HEX_RE;
        expect(re.test(value as string), `${t.id}.${key}=${value}`).toBe(true);
      }
      // The cursor accent must match the background (so the cursor inverts).
      expect(t.terminal.cursorAccent).toBe(t.terminal.background);
    }
  });

  test("every UI palette is complete and hex", () => {
    for (const t of THEMES) {
      for (const [key, value] of Object.entries(t.ui)) {
        expect(HEX_RE.test(value), `${t.id}.ui.${key}=${value}`).toBe(true);
      }
    }
  });

  test("dockview themes are prefixed and share the hivefield override class", () => {
    for (const t of THEMES) {
      expect(t.dockview.name.startsWith("hivefield-")).toBe(true);
      expect(t.dockview.className).toContain("dockview-theme-hivefield");
    }
  });

  test("the default theme is the first entry and is Catppuccin Mocha", () => {
    expect(DEFAULT_THEME_ID).toBe("catppuccin-mocha");
    expect(THEMES[0].id).toBe(DEFAULT_THEME_ID);
    expect(THEMES[0].colorScheme).toBe("dark" satisfies ColorScheme);
  });
});

/** WCAG relative luminance of a #rrggbb color. */
function luminance(hex: string): number {
  const n = Number.parseInt(hex.slice(1), 16);
  const channels = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
}

/** WCAG contrast ratio between two colors (1–21). */
function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

describe("high contrast accessibility themes", () => {
  const highContrast = THEMES.filter((t) => t.id.startsWith("high-contrast"));

  test("there is a dark and a light high contrast theme", () => {
    expect(highContrast.map((t) => t.colorScheme).sort()).toEqual(["dark", "light"]);
  });

  test("UI text clears WCAG AAA on its own background", () => {
    for (const t of highContrast) {
      expect(contrast(t.ui.text, t.ui.base), `${t.id} text`).toBeGreaterThanOrEqual(7);
      expect(contrast(t.ui.subtext0, t.ui.base), `${t.id} subtext0`).toBeGreaterThanOrEqual(7);
      expect(contrast(t.ui.overlay0, t.ui.base), `${t.id} overlay0`).toBeGreaterThanOrEqual(4.5);
      expect(contrast(t.ui.accentFg, t.ui.accent), `${t.id} accent`).toBeGreaterThanOrEqual(4.5);
      // Borders must be visible against the surfaces they separate.
      expect(contrast(t.ui.surface2, t.ui.base), `${t.id} border`).toBeGreaterThanOrEqual(3);
    }
  });

  test("every terminal color stays readable on the terminal background", () => {
    const colorKeys = [
      "red",
      "green",
      "yellow",
      "blue",
      "magenta",
      "cyan",
      "white",
      "brightBlack",
      "brightRed",
      "brightGreen",
      "brightYellow",
      "brightBlue",
      "brightMagenta",
      "brightCyan",
      "brightWhite",
    ] as const;
    for (const t of highContrast) {
      const bg = t.terminal.background as string;
      expect(contrast(t.terminal.foreground as string, bg), `${t.id} fg`).toBeGreaterThanOrEqual(7);
      for (const key of colorKeys) {
        expect(contrast(t.terminal[key] as string, bg), `${t.id} ${key}`).toBeGreaterThanOrEqual(
          4.5,
        );
      }
    }
  });
});

describe("getTheme", () => {
  test("resolves every registered id to itself", () => {
    for (const t of THEMES) {
      expect(getTheme(t.id)).toBe(t);
    }
  });

  test("falls back to the default for unknown, null and undefined ids", () => {
    const fallback = getTheme(undefined);
    expect(fallback.id).toBe(DEFAULT_THEME_ID);
    expect(getTheme("no-such-theme")).toBe(fallback);
    expect(getTheme(null)).toBe(fallback);
    expect(getTheme("")).toBe(fallback);
  });
});
