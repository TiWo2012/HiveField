/**
 * Special-keys bar: a compact row of buttons for keys that are awkward to
 * reach (Esc, Tab, Ctrl+C/D/Z/L, arrows, Home/End, PgUp/PgDn) plus a few
 * shell punctuation keys. Clicking a button writes the key's byte sequence to
 * the active session's PTY, so a touchpad, a mobile-style layout, or a
 * keyboard without a real Escape key still has full terminal control.
 *
 * The bar is opt-out via Settings → Theme → "Special keys bar" (persisted as
 * `specialKeysBar`), and can be toggled with its keybind / the palette.
 */

import { invoke } from "@tauri-apps/api/core";
import { getSettings, updateSettings } from "./settings";
import { getApi, panelToSession } from "./state";

export interface SpecialKey {
  /** Stable id (tests / future customisation). */
  id: string;
  /** Button label. */
  label: string;
  /** Raw bytes written to the PTY. */
  data: string;
  /** Tooltip / accessibility label. */
  title: string;
}

/** The keys offered by the bar, in display order. */
export const SPECIAL_KEYS: readonly SpecialKey[] = [
  { id: "esc", label: "Esc", data: "\x1b", title: "Escape" },
  { id: "tab", label: "Tab", data: "\t", title: "Tab" },
  { id: "shift-tab", label: "⇧Tab", data: "\x1b[Z", title: "Shift+Tab (back-tab)" },
  { id: "ctrl-c", label: "C-c", data: "\x03", title: "Ctrl+C (SIGINT)" },
  { id: "ctrl-d", label: "C-d", data: "\x04", title: "Ctrl+D (EOF)" },
  { id: "ctrl-z", label: "C-z", data: "\x1a", title: "Ctrl+Z (suspend)" },
  { id: "ctrl-l", label: "C-l", data: "\x0c", title: "Ctrl+L (clear screen)" },
  { id: "left", label: "←", data: "\x1b[D", title: "Left arrow" },
  { id: "up", label: "↑", data: "\x1b[A", title: "Up arrow" },
  { id: "down", label: "↓", data: "\x1b[B", title: "Down arrow" },
  { id: "right", label: "→", data: "\x1b[C", title: "Right arrow" },
  { id: "home", label: "Home", data: "\x1b[H", title: "Home" },
  { id: "end", label: "End", data: "\x1b[F", title: "End" },
  { id: "pgup", label: "PgUp", data: "\x1b[5~", title: "Page up" },
  { id: "pgdn", label: "PgDn", data: "\x1b[6~", title: "Page down" },
  { id: "pipe", label: "|", data: "|", title: "Pipe" },
  { id: "dash", label: "-", data: "-", title: "Dash" },
  { id: "slash", label: "/", data: "/", title: "Slash" },
];

let barEl: HTMLElement | null = null;

/** Session id of the active pane's terminal, when there is one. */
function activeSessionId(): number | undefined {
  const panel = getApi().activePanel;
  return panel ? panelToSession.get(panel.id) : undefined;
}

/**
 * Write `data` to the active session. No-op when no pane is focused or the
 * backend rejects (e.g. the session just exited).
 */
export function sendSpecialKey(data: string): void {
  const sessionId = activeSessionId();
  if (sessionId === undefined) return;
  invoke("pty_write", { sessionId, data }).catch(() => {});
}

/** Whether the bar is enabled in settings. */
export function isSpecialKeysVisible(): boolean {
  return getSettings().specialKeysBar;
}

/** Toggle the bar on/off (persisted). Returns the new state. */
export function toggleSpecialKeys(): boolean {
  const next = !getSettings().specialKeysBar;
  void updateSettings({ specialKeysBar: next });
  return next;
}

/** Apply the persisted visibility to the mounted bar. */
export function applySpecialKeysSetting(): void {
  if (!barEl) return;
  barEl.classList.toggle("hidden", !getSettings().specialKeysBar);
}

/**
 * Build the bar and insert it above the status bar. Safe to call once during
 * init; a second call is a no-op. Buttons never take keyboard focus, so the
 * terminal keeps receiving typed input while the mouse is used on the bar.
 */
export function initSpecialKeys(container: HTMLElement): HTMLElement {
  if (barEl) return barEl;

  const bar = document.createElement("div");
  bar.id = "special-keys";
  bar.className = "special-keys";
  bar.setAttribute("role", "toolbar");
  bar.setAttribute("aria-label", "Special keys");

  for (const key of SPECIAL_KEYS) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "special-key";
    button.textContent = key.label;
    button.title = key.title;
    button.setAttribute("aria-label", key.title);
    // Keep the terminal focused: preventing the default on pointerdown stops
    // the button from stealing focus before the click fires.
    button.addEventListener("pointerdown", (event) => event.preventDefault());
    button.addEventListener("click", () => sendSpecialKey(key.data));
    bar.appendChild(button);
  }

  const statusBar = container.querySelector("#status-bar");
  container.insertBefore(bar, statusBar);
  barEl = bar;
  applySpecialKeysSetting();
  return bar;
}
