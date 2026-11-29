import { themeDracula, themeMonokai, themeNord } from "dockview";

import { type HiveTheme, makeDockview, makeTerminal } from "./types";

export const nord: HiveTheme = {
  id: "nord",
  name: "Nord",
  colorScheme: "dark",
  dockview: makeDockview(themeNord),
  terminal: makeTerminal(
    "#2e3440",
    "#d8dee9",
    "#d8dee9",
    "#3b4252",
    "#bf616a",
    "#a3be8c",
    "#ebcb8b",
    "#81a1c1",
    "#b48ead",
    "#88c0d0",
    "#e5e9f0",
    "#4c566a",
    "#bf616a",
    "#a3be8c",
    "#ebcb8b",
    "#81a1c1",
    "#b48ead",
    "#8fbcbb",
    "#eceff4",
  ),
  ui: {
    base: "#2e3440",
    mantle: "#272c36",
    crust: "#1f232b",
    surface0: "#3b4252",
    surface1: "#434c5e",
    surface2: "#4c566a",
    text: "#d8dee9",
    subtext1: "#e5e9f0",
    subtext0: "#d8dee9",
    overlay0: "#616e88",
    accent: "#81a1c1",
    accentFg: "#2e3440",
    green: "#a3be8c",
    red: "#bf616a",
    yellow: "#ebcb8b",
    teal: "#88c0d0",
  },
};

/* ---------------------------------------------------------------------------
 * Dracula
 * ------------------------------------------------------------------------- */

export const dracula: HiveTheme = {
  id: "dracula",
  name: "Dracula",
  colorScheme: "dark",
  dockview: makeDockview(themeDracula),
  terminal: makeTerminal(
    "#282a36",
    "#f8f8f2",
    "#f8f8f2",
    "#21222c",
    "#ff5555",
    "#50fa7b",
    "#f1fa8c",
    "#bd93f9",
    "#ff79c6",
    "#8be9fd",
    "#f8f8f2",
    "#6272a4",
    "#ff6e6e",
    "#69ff94",
    "#ffffa5",
    "#d6acff",
    "#ff92df",
    "#a4ffff",
    "#ffffff",
  ),
  ui: {
    base: "#282a36",
    mantle: "#21222c",
    crust: "#191a21",
    surface0: "#343746",
    surface1: "#424450",
    surface2: "#44475a",
    text: "#f8f8f2",
    subtext1: "#f8f8f2",
    subtext0: "#bfbfbf",
    overlay0: "#6272a4",
    accent: "#bd93f9",
    accentFg: "#282a36",
    green: "#50fa7b",
    red: "#ff5555",
    yellow: "#f1fa8c",
    teal: "#8be9fd",
  },
};

/* ---------------------------------------------------------------------------
 * Monokai
 * ------------------------------------------------------------------------- */

export const monokai: HiveTheme = {
  id: "monokai",
  name: "Monokai",
  colorScheme: "dark",
  dockview: makeDockview(themeMonokai),
  terminal: makeTerminal(
    "#272822",
    "#f8f8f2",
    "#f8f8f2",
    "#272822",
    "#f92672",
    "#a6e22e",
    "#f4bf75",
    "#66d9ef",
    "#ae81ff",
    "#a1efe4",
    "#f8f8f2",
    "#75715e",
    "#f92672",
    "#a6e22e",
    "#f4bf75",
    "#66d9ef",
    "#ae81ff",
    "#a1efe4",
    "#f9f8f5",
  ),
  ui: {
    base: "#272822",
    mantle: "#1e1f1c",
    crust: "#171814",
    surface0: "#34352f",
    surface1: "#3e3d32",
    surface2: "#49483e",
    text: "#f8f8f2",
    subtext1: "#f8f8f2",
    subtext0: "#cfcfc2",
    overlay0: "#75715e",
    accent: "#66d9ef",
    accentFg: "#272822",
    green: "#a6e22e",
    red: "#f92672",
    yellow: "#f4bf75",
    teal: "#a1efe4",
  },
};

/* ---------------------------------------------------------------------------
 * One Dark
 * ------------------------------------------------------------------------- */
