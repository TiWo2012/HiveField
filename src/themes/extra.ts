/**
 * Additional bundled themes: modern developer favourites beyond the
 * Catppuccin/Nord/Dracula core set. Each one follows the same contract as the
 * other theme modules — a complete 16-color terminal palette, matching UI
 * chrome colors, and a base dockview theme for the color scheme.
 */

import { themeDark, themeLight } from "dockview";

import { type HiveTheme, makeDockview, makeTerminal } from "./types";

/* ---------------------------------------------------------------------------
 * Tokyo Night
 * ------------------------------------------------------------------------- */

export const tokyoNight: HiveTheme = {
  id: "tokyo-night",
  name: "Tokyo Night",
  colorScheme: "dark",
  dockview: makeDockview(themeDark),
  terminal: makeTerminal(
    "#1a1b26",
    "#c0caf5",
    "#c0caf5",
    "#15161e",
    "#f7768e",
    "#9ece6a",
    "#e0af68",
    "#7aa2f7",
    "#bb9af7",
    "#7dcfff",
    "#a9b1d6",
    "#414868",
    "#f7768e",
    "#9ece6a",
    "#e0af68",
    "#7aa2f7",
    "#bb9af7",
    "#7dcfff",
    "#c0caf5",
  ),
  ui: {
    base: "#1a1b26",
    mantle: "#16161e",
    crust: "#13131a",
    surface0: "#24283b",
    surface1: "#292e42",
    surface2: "#3b4261",
    text: "#c0caf5",
    subtext1: "#a9b1d6",
    subtext0: "#9aa5ce",
    overlay0: "#565f89",
    accent: "#7aa2f7",
    accentFg: "#1a1b26",
    green: "#9ece6a",
    red: "#f7768e",
    yellow: "#e0af68",
    teal: "#7dcfff",
  },
};

/* ---------------------------------------------------------------------------
 * Rosé Pine (dark)
 * ------------------------------------------------------------------------- */

export const rosePine: HiveTheme = {
  id: "rose-pine",
  name: "Rosé Pine",
  colorScheme: "dark",
  dockview: makeDockview(themeDark),
  terminal: makeTerminal(
    "#191724",
    "#e0def4",
    "#e0def4",
    "#26233a",
    "#eb6f92",
    "#31748f",
    "#f6c177",
    "#9ccfd8",
    "#c4a7e7",
    "#ebbcba",
    "#e0def4",
    "#6e6a86",
    "#eb6f92",
    "#31748f",
    "#f6c177",
    "#9ccfd8",
    "#c4a7e7",
    "#ebbcba",
    "#e0def4",
  ),
  ui: {
    base: "#191724",
    mantle: "#1f1d2e",
    crust: "#16141f",
    surface0: "#26233a",
    surface1: "#403d52",
    surface2: "#524f67",
    text: "#e0def4",
    subtext1: "#908caa",
    subtext0: "#6e6a86",
    overlay0: "#6e6a86",
    accent: "#c4a7e7",
    accentFg: "#191724",
    green: "#31748f",
    red: "#eb6f92",
    yellow: "#f6c177",
    teal: "#9ccfd8",
  },
};

/* ---------------------------------------------------------------------------
 * Rosé Pine Dawn (light)
 * ------------------------------------------------------------------------- */

export const rosePineDawn: HiveTheme = {
  id: "rose-pine-dawn",
  name: "Rosé Pine Dawn",
  colorScheme: "light",
  dockview: makeDockview(themeLight),
  terminal: makeTerminal(
    "#faf4ed",
    "#575279",
    "#575279",
    "#f2e9e1",
    "#b4637a",
    "#56949f",
    "#ea9d34",
    "#286983",
    "#907aa9",
    "#d7827e",
    "#575279",
    "#9893a5",
    "#b4637a",
    "#56949f",
    "#ea9d34",
    "#286983",
    "#907aa9",
    "#d7827e",
    "#575279",
  ),
  ui: {
    base: "#faf4ed",
    mantle: "#fffaf3",
    crust: "#f2e9e1",
    surface0: "#f4ede8",
    surface1: "#dfdad9",
    surface2: "#cecacd",
    text: "#575279",
    subtext1: "#797593",
    subtext0: "#9893a5",
    overlay0: "#9893a5",
    accent: "#907aa9",
    accentFg: "#fffaf3",
    green: "#56949f",
    red: "#b4637a",
    yellow: "#ea9d34",
    teal: "#d7827e",
  },
};

/* ---------------------------------------------------------------------------
 * Kanagawa Wave
 * ------------------------------------------------------------------------- */

export const kanagawa: HiveTheme = {
  id: "kanagawa-wave",
  name: "Kanagawa Wave",
  colorScheme: "dark",
  dockview: makeDockview(themeDark),
  terminal: makeTerminal(
    "#1f1f28",
    "#dcd7ba",
    "#c8c093",
    "#16161d",
    "#c34043",
    "#76946a",
    "#c0a36e",
    "#7e9cd8",
    "#957fb8",
    "#6a9589",
    "#c8c093",
    "#727169",
    "#e82424",
    "#98bb6c",
    "#e6c384",
    "#7fb4ca",
    "#938aa9",
    "#7aa89f",
    "#dcd7ba",
  ),
  ui: {
    base: "#1f1f28",
    mantle: "#181820",
    crust: "#16161d",
    surface0: "#2a2a37",
    surface1: "#363646",
    surface2: "#54546d",
    text: "#dcd7ba",
    subtext1: "#c8c093",
    subtext0: "#a6a69c",
    overlay0: "#727169",
    accent: "#7e9cd8",
    accentFg: "#16161d",
    green: "#98bb6c",
    red: "#e82424",
    yellow: "#e6c384",
    teal: "#7aa89f",
  },
};

/* ---------------------------------------------------------------------------
 * Everforest Dark
 * ------------------------------------------------------------------------- */

export const everforestDark: HiveTheme = {
  id: "everforest-dark",
  name: "Everforest Dark",
  colorScheme: "dark",
  dockview: makeDockview(themeDark),
  terminal: makeTerminal(
    "#2d353b",
    "#d3c6aa",
    "#d3c6aa",
    "#475258",
    "#e67e80",
    "#a7c080",
    "#dbbc7f",
    "#7fbbb3",
    "#d699b6",
    "#83c092",
    "#d3c6aa",
    "#7a8478",
    "#e67e80",
    "#a7c080",
    "#dbbc7f",
    "#7fbbb3",
    "#d699b6",
    "#83c092",
    "#f2efdf",
  ),
  ui: {
    base: "#2d353b",
    mantle: "#272e33",
    crust: "#232a2e",
    surface0: "#343f44",
    surface1: "#3d484d",
    surface2: "#475258",
    text: "#d3c6aa",
    subtext1: "#b8c0a8",
    subtext0: "#9da9a0",
    overlay0: "#7a8478",
    accent: "#a7c080",
    accentFg: "#232a2e",
    green: "#a7c080",
    red: "#e67e80",
    yellow: "#dbbc7f",
    teal: "#83c092",
  },
};

/* ---------------------------------------------------------------------------
 * Solarized Dark
 * ------------------------------------------------------------------------- */

export const solarizedDark: HiveTheme = {
  id: "solarized-dark",
  name: "Solarized Dark",
  colorScheme: "dark",
  dockview: makeDockview(themeDark),
  terminal: makeTerminal(
    "#002b36",
    "#839496",
    "#93a1a1",
    "#073642",
    "#dc322f",
    "#859900",
    "#b58900",
    "#268bd2",
    "#d33682",
    "#2aa198",
    "#eee8d5",
    "#586e75",
    "#cb4b16",
    "#586e75",
    "#657b83",
    "#839496",
    "#6c71c4",
    "#93a1a1",
    "#fdf6e3",
  ),
  ui: {
    base: "#002b36",
    mantle: "#00252e",
    crust: "#00202a",
    surface0: "#073642",
    surface1: "#0a4350",
    surface2: "#586e75",
    text: "#93a1a1",
    subtext1: "#839496",
    subtext0: "#657b83",
    overlay0: "#586e75",
    accent: "#268bd2",
    accentFg: "#002b36",
    green: "#859900",
    red: "#dc322f",
    yellow: "#b58900",
    teal: "#2aa198",
  },
};
