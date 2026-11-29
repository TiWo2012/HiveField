import type { ITheme } from "@xterm/xterm";
import type { DockviewTheme } from "dockview";

export type ColorScheme = "light" | "dark";

/** UI chrome colors (sidebar, tabs, modals, search bar, badges). */
export interface HiveThemeColors {
  /** Window / app background (also dockview group view). */
  base: string;
  /** Sidebar and tab-strip background. */
  mantle: string;
  /** Deepest background (inactive-group tabs, modals). */
  crust: string;
  /** Card / active-tab background. */
  surface0: string;
  /** Hover background. */
  surface1: string;
  /** Borders / separators. */
  surface2: string;
  /** Primary text. */
  text: string;
  /** Secondary text. */
  subtext1: string;
  /** Tertiary text. */
  subtext0: string;
  /** Muted text (section titles, placeholders, icons). */
  overlay0: string;
  /** Accent color (focus borders, active highlights). */
  accent: string;
  /** Foreground color that reads on top of the accent. */
  accentFg: string;
  green: string;
  red: string;
  yellow: string;
  teal: string;
}

export interface HiveTheme {
  id: string;
  name: string;
  colorScheme: ColorScheme;
  /** Base dockview theme providing the structural chrome; colors are overridden. */
  dockview: DockviewTheme;
  /** The 16-color terminal palette + cursor/background. */
  terminal: ITheme;
  ui: HiveThemeColors;
}

export function makeTerminal(
  background: string,
  foreground: string,
  cursor: string,
  black: string,
  red: string,
  green: string,
  yellow: string,
  blue: string,
  magenta: string,
  cyan: string,
  white: string,
  brightBlack: string,
  brightRed: string,
  brightGreen: string,
  brightYellow: string,
  brightBlue: string,
  brightMagenta: string,
  brightCyan: string,
  brightWhite: string,
  selectionBackground?: string,
): ITheme {
  return {
    background,
    foreground,
    cursor,
    cursorAccent: background,
    selectionBackground: selectionBackground ?? `${foreground}33`,
    black,
    red,
    green,
    yellow,
    blue,
    magenta,
    cyan,
    white,
    brightBlack,
    brightRed,
    brightGreen,
    brightYellow,
    brightBlue,
    brightMagenta,
    brightCyan,
    brightWhite,
  };
}

/** Compose a dockview theme that inherits a base theme's chrome + our overrides. */
export function makeDockview(base: DockviewTheme): DockviewTheme {
  return {
    ...base,
    name: `hivefield-${base.name}`,
    className: `${base.className} dockview-theme-hivefield`,
  };
}
