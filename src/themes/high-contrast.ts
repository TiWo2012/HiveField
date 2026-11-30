import { themeGithubDark, themeGithubLight } from "dockview";

import { type HiveTheme, makeDockview, makeTerminal } from "./types";

/* ---------------------------------------------------------------------------
 * High Contrast (dark)
 *
 * Accessibility themes: every UI text/background pair and terminal color is
 * chosen to clear WCAG AAA (7:1) against the black terminal/UI background
 * wherever the color carries text. Borders are pure white so pane and control
 * boundaries stay visible for low-vision users.
 * ------------------------------------------------------------------------- */

export const highContrastDark: HiveTheme = {
  id: "high-contrast-dark",
  name: "High Contrast (Dark)",
  colorScheme: "dark",
  dockview: makeDockview(themeGithubDark),
  terminal: makeTerminal(
    "#000000",
    "#ffffff",
    "#ffff00",
    "#000000",
    "#ff6b6b",
    "#66ff66",
    "#ffff66",
    "#66b3ff",
    "#ff85ff",
    "#66ffff",
    "#ffffff",
    "#b3b3b3",
    "#ff9e9e",
    "#99ff99",
    "#ffffb3",
    "#99ccff",
    "#ffb3ff",
    "#b3ffff",
    "#ffffff",
    "#444444",
  ),
  ui: {
    base: "#000000",
    mantle: "#000000",
    crust: "#000000",
    surface0: "#111111",
    surface1: "#1f1f1f",
    surface2: "#ffffff",
    text: "#ffffff",
    subtext1: "#ffffff",
    subtext0: "#e6e6e6",
    overlay0: "#c0c0c0",
    accent: "#ffff00",
    accentFg: "#000000",
    green: "#00ff00",
    red: "#ff4d4d",
    yellow: "#ffff00",
    teal: "#00ffff",
  },
};

/* ---------------------------------------------------------------------------
 * High Contrast (light)
 * ------------------------------------------------------------------------- */

export const highContrastLight: HiveTheme = {
  id: "high-contrast-light",
  name: "High Contrast (Light)",
  colorScheme: "light",
  dockview: makeDockview(themeGithubLight),
  terminal: makeTerminal(
    "#ffffff",
    "#000000",
    "#000000",
    "#000000",
    "#b00020",
    "#006400",
    "#5c4400",
    "#0000b3",
    "#6b006b",
    "#005a5a",
    "#1a1a1a",
    "#4d4d4d",
    "#8b0000",
    "#004d00",
    "#3d2e00",
    "#000080",
    "#5c005c",
    "#003d3d",
    "#000000",
    "#b3d9ff",
  ),
  ui: {
    base: "#ffffff",
    mantle: "#f2f2f2",
    crust: "#e6e6e6",
    surface0: "#ffffff",
    surface1: "#e6e6e6",
    surface2: "#000000",
    text: "#000000",
    subtext1: "#000000",
    subtext0: "#1a1a1a",
    overlay0: "#404040",
    accent: "#0000b3",
    accentFg: "#ffffff",
    green: "#006400",
    red: "#b00020",
    yellow: "#5c4400",
    teal: "#005a5a",
  },
};
