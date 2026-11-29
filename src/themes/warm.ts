import { themeDark } from "dockview";

import { type HiveTheme, makeDockview, makeTerminal } from "./types";

export const oneDark: HiveTheme = {
  id: "one-dark",
  name: "One Dark",
  colorScheme: "dark",
  dockview: makeDockview(themeDark),
  terminal: makeTerminal(
    "#282c34",
    "#abb2bf",
    "#528bff",
    "#282c34",
    "#e06c75",
    "#98c379",
    "#e5c07b",
    "#61afef",
    "#c678dd",
    "#56b6c2",
    "#abb2bf",
    "#5c6370",
    "#e06c75",
    "#98c379",
    "#e5c07b",
    "#61afef",
    "#c678dd",
    "#56b6c2",
    "#ffffff",
  ),
  ui: {
    base: "#282c34",
    mantle: "#21252b",
    crust: "#1b1e23",
    surface0: "#2f343d",
    surface1: "#353b45",
    surface2: "#3e4451",
    text: "#abb2bf",
    subtext1: "#abb2bf",
    subtext0: "#9da5b4",
    overlay0: "#5c6370",
    accent: "#61afef",
    accentFg: "#1b1e23",
    green: "#98c379",
    red: "#e06c75",
    yellow: "#e5c07b",
    teal: "#56b6c2",
  },
};

/* ---------------------------------------------------------------------------
 * Gruvbox Dark
 * ------------------------------------------------------------------------- */

export const gruvboxDark: HiveTheme = {
  id: "gruvbox-dark",
  name: "Gruvbox Dark",
  colorScheme: "dark",
  dockview: makeDockview(themeDark),
  terminal: makeTerminal(
    "#282828",
    "#ebdbb2",
    "#ebdbb2",
    "#282828",
    "#cc241d",
    "#98971a",
    "#d79921",
    "#458588",
    "#b16286",
    "#689d6a",
    "#a89984",
    "#928374",
    "#fb4934",
    "#b8bb26",
    "#fabd2f",
    "#83a598",
    "#d3869b",
    "#8ec07c",
    "#ebdbb2",
  ),
  ui: {
    base: "#282828",
    mantle: "#1d2021",
    crust: "#141617",
    surface0: "#3c3836",
    surface1: "#504945",
    surface2: "#665c54",
    text: "#ebdbb2",
    subtext1: "#ebdbb2",
    subtext0: "#d5c4a1",
    overlay0: "#928374",
    accent: "#83a598",
    accentFg: "#1d2021",
    green: "#b8bb26",
    red: "#fb4934",
    yellow: "#fabd2f",
    teal: "#8ec07c",
  },
};

/* ---------------------------------------------------------------------------
 * Solarized Light
 * ------------------------------------------------------------------------- */
