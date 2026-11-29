import { themeCatppuccinMocha, themeLight } from "dockview";

import { type HiveTheme, makeDockview, makeTerminal } from "./types";

/* ---------------------------------------------------------------------------
 * Catppuccin Mocha (default)
 * ------------------------------------------------------------------------- */

export const catppuccinMocha: HiveTheme = {
  id: "catppuccin-mocha",
  name: "Catppuccin Mocha",
  colorScheme: "dark",
  dockview: makeDockview(themeCatppuccinMocha),
  terminal: makeTerminal(
    "#1e1e2e",
    "#cdd6f4",
    "#f5e0dc",
    "#45475a",
    "#f38ba8",
    "#a6e3a1",
    "#f9e2af",
    "#89b4fa",
    "#cba6f7",
    "#94e2d5",
    "#bac2de",
    "#585b70",
    "#f38ba8",
    "#a6e3a1",
    "#f9e2af",
    "#89b4fa",
    "#cba6f7",
    "#94e2d5",
    "#a6adc8",
  ),
  ui: {
    base: "#1e1e2e",
    mantle: "#181825",
    crust: "#11111b",
    surface0: "#313244",
    surface1: "#45475a",
    surface2: "#45475a",
    text: "#cdd6f4",
    subtext1: "#bac2de",
    subtext0: "#a6adc8",
    overlay0: "#6c7086",
    accent: "#89b4fa",
    accentFg: "#11111b",
    green: "#a6e3a1",
    red: "#f38ba8",
    yellow: "#f9e2af",
    teal: "#94e2d5",
  },
};

/* ---------------------------------------------------------------------------
 * Catppuccin Latte (light)
 * ------------------------------------------------------------------------- */

export const catppuccinLatte: HiveTheme = {
  id: "catppuccin-latte",
  name: "Catppuccin Latte",
  colorScheme: "light",
  dockview: makeDockview(themeLight),
  terminal: makeTerminal(
    "#eff1f5",
    "#4c4f69",
    "#dc8a78",
    "#5c5f77",
    "#d20f39",
    "#40a02b",
    "#df8e1d",
    "#1e66f5",
    "#ea76cb",
    "#179299",
    "#acb0be",
    "#6c6f85",
    "#d20f39",
    "#40a02b",
    "#df8e1d",
    "#1e66f5",
    "#ea76cb",
    "#179299",
    "#bcc0cc",
  ),
  ui: {
    base: "#eff1f5",
    mantle: "#e6e9ef",
    crust: "#dce0e8",
    surface0: "#ccd0da",
    surface1: "#bcc0cc",
    surface2: "#bcc0cc",
    text: "#4c4f69",
    subtext1: "#5c5f77",
    subtext0: "#6c6f85",
    overlay0: "#8c8fa1",
    accent: "#1e66f5",
    accentFg: "#eff1f5",
    green: "#40a02b",
    red: "#d20f39",
    yellow: "#df8e1d",
    teal: "#179299",
  },
};

/* ---------------------------------------------------------------------------
 * Nord
 * ------------------------------------------------------------------------- */
