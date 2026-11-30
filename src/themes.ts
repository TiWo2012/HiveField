/**
 * Color themes: terminal palettes (xterm ITheme) + UI colors (sidebar, tabs,
 * modals, search bar) + a dockview base theme per color scheme.
 *
 * The UI colors are exposed as CSS custom properties (`--hf-*`) on `:root`
 * (set from JS when the active theme changes) and the dockview chrome reads
 * them through the shared `.dockview-theme-hivefield` override class. The
 * terminal palette is pushed into each xterm's `options.theme` so every
 * session updates live when the theme setting changes.
 *
 * Theme definitions live in `./themes/*`; this module is the registry.
 */

import { abyss } from "./themes/abyss";
import { catppuccinLatte, catppuccinMocha } from "./themes/catppuccin";
import { dracula, monokai, nord } from "./themes/dark";
import {
  everforestDark,
  kanagawa,
  rosePine,
  rosePineDawn,
  solarizedDark,
  tokyoNight,
} from "./themes/extra";
import { highContrastDark, highContrastLight } from "./themes/high-contrast";
import { githubDark, githubLight, solarizedLight } from "./themes/light-github";
import type { HiveTheme } from "./themes/types";
import { gruvboxDark, oneDark } from "./themes/warm";

export type { ColorScheme, HiveTheme, HiveThemeColors } from "./themes/types";

/** All built-in themes, in display order. */
export const THEMES: readonly HiveTheme[] = [
  catppuccinMocha,
  catppuccinLatte,
  nord,
  dracula,
  monokai,
  oneDark,
  gruvboxDark,
  solarizedLight,
  githubDark,
  githubLight,
  tokyoNight,
  rosePine,
  rosePineDawn,
  kanagawa,
  everforestDark,
  solarizedDark,
  abyss,
  highContrastDark,
  highContrastLight,
];

const themeById = new Map<string, HiveTheme>(THEMES.map((t) => [t.id, t]));

/** Resolve a theme id to a theme, falling back to Catppuccin Mocha. */
export function getTheme(id: string | undefined | null): HiveTheme {
  return themeById.get(id ?? "") ?? catppuccinMocha;
}

export const DEFAULT_THEME_ID = catppuccinMocha.id;
