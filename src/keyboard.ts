/**
 * Global keyboard shortcuts: app actions dispatch from the configured keybinds
 * (Settings → Keybinds), including vim-style pane movement, workspace
 * switching (1…10), font-size zoom, clipboard paste/copy, and the font zoom
 * helper.
 */

import { readText, writeText } from "@tauri-apps/plugin-clipboard-manager";
import { RAW_MODE } from "./agents";
import { jumpToAdjacentBlock, jumpToLastFailure, toggleBlocks } from "./blocks-ui";
import { toggleBroadcast } from "./broadcast";
import { isContextMenuOpen } from "./context-menu";
import { type KeybindAction, matchesKeybind } from "./keybinds";
import { defaultMode } from "./modes";
import { openDirectory } from "./open-directory";
import { isPaletteOpen } from "./palette";
import { toggleRightSidebar } from "./right-sidebar";
import { isSearchOpen } from "./search";
import {
  activeSessionEntry,
  addPanelWithMode,
  balanceWorkspace,
  cycleTab,
  movePaneFocus,
  reopenLastClosedSession,
  toggleFullscreen,
  togglePaneMaximize,
} from "./sessions";
import { FONT_SIZE_MAX, FONT_SIZE_MIN, getSettings, updateSettings } from "./settings";
import { toggleSettings } from "./settings-ui";
import { switchToWorkspace } from "./sidebar";
import { toggleSpecialKeys } from "./special-keys";
import { getApi } from "./state";
import { renamePanel } from "./titles";
import { openNewWindow } from "./windows";

/** Bump the global terminal font size by `delta` (persisted in settings). */
export function zoomBy(delta: number): void {
  const s = getSettings();
  const next = Math.max(FONT_SIZE_MIN, Math.min(FONT_SIZE_MAX, s.fontSize + delta));
  void updateSettings({ fontSize: next });
}

export function setupKeyboard() {
  const settingsOpen = () => document.querySelector(".settings-backdrop") !== null;
  // While the search bar or command palette is up, keystrokes belong to their
  // inputs, so the global shortcuts below must not fire.
  const uiOpen = () => settingsOpen() || isSearchOpen() || isPaletteOpen() || isContextMenuOpen();

  // All app shortcuts dispatch from the configured keybinds (Settings →
  // Keybinds). Bubble phase is fine for these combos: they are not printable
  // terminal keys by default, and even a rebound printable combo is caught
  // here because xterm only sees events that reach its own element.
  window.addEventListener("keydown", (e) => {
    if (uiOpen()) return;
    const kb = getSettings().keybinds;
    if (matchesKeybind(kb.newTab, e)) {
      e.preventDefault();
      // "New agent tab": the configured default agent, or a plain shell
      // when the setting is "don't auto-open anything".
      addPanelWithMode(defaultMode() ?? RAW_MODE);
    }
    // Pick a folder and start a session in it (File → Open Directory…).
    if (matchesKeybind(kb.openDirectory, e)) {
      e.preventDefault();
      void openDirectory();
    }
    // Open a new app window (see openNewWindow).
    if (matchesKeybind(kb.newWindow, e)) {
      e.preventDefault();
      openNewWindow();
    }
    if (matchesKeybind(kb.closePanel, e)) {
      e.preventDefault();
      getApi().activePanel?.api.close();
    }
    // Rename the active tab.
    if (matchesKeybind(kb.renameTab, e)) {
      e.preventDefault();
      const panel = getApi().activePanel;
      if (panel) void renamePanel(panel);
    }
    if (matchesKeybind(kb.settings, e)) {
      e.preventDefault();
      toggleSettings();
    }
    if (matchesKeybind(kb.toggleSidebar, e)) {
      e.preventDefault();
      toggleRightSidebar();
    }
    // Broadcast toggle: send the shortcut to every pane.
    if (matchesKeybind(kb.broadcastToggle, e)) {
      e.preventDefault();
      toggleBroadcast();
      return;
    }
    // Paste the system clipboard into the active terminal / copy its
    // selection. WebViews don't bind these combos natively (Ctrl+V/C are the
    // browser defaults, and Ctrl+C is SIGINT in the shell), so they would
    // otherwise fall through as no-ops.
    if (matchesKeybind(kb.paste, e)) {
      e.preventDefault();
      const entry = activeSessionEntry();
      if (entry) {
        void readText()
          .then((text) => entry.terminal.paste(text))
          .catch((err) => console.error("clipboard read failed", err));
      }
    }
    if (matchesKeybind(kb.copy, e)) {
      const selection = activeSessionEntry()?.terminal.getSelection() ?? "";
      if (selection) {
        e.preventDefault();
        void writeText(selection).catch((err) => console.error("clipboard write failed", err));
      }
      // Without a selection the key is left alone and falls through to the
      // shell, matching other terminals.
    }
  });

  // Vim-style pane movement (focus left/down/up/right), workspace switching
  // (1…10) and font-size zoom. Registered in the
  // CAPTURE phase so the keys are intercepted before xterm sees them
  // (otherwise a rebound Ctrl+H is backspace, Ctrl+J newline, Ctrl+K
  // kill-line, Ctrl+L clear-screen). If there is no adjacent pane in that
  // direction the key falls through to the terminal.
  window.addEventListener(
    "keydown",
    (e) => {
      if (uiOpen()) return;
      const kb = getSettings().keybinds;
      // Workspace slots 1…10 (rebindable). Switching to an empty slot starts
      // a fresh workspace there.
      for (let slot = 1; slot <= 10; slot++) {
        if (matchesKeybind(kb[`workspace${slot}` as KeybindAction], e)) {
          e.preventDefault();
          e.stopPropagation();
          switchToWorkspace(slot);
          return;
        }
      }
      // Font-size zoom.
      if (matchesKeybind(kb.zoomIn, e)) {
        e.preventDefault();
        e.stopPropagation();
        void zoomBy(1);
        return;
      }
      if (matchesKeybind(kb.zoomOut, e)) {
        e.preventDefault();
        e.stopPropagation();
        void zoomBy(-1);
        return;
      }
      // Command blocks: open the navigator, walk blocks in the scrollback, or
      // jump straight to the most recent failure. These are consumed even when
      // there is no block, so they never reach the shell as modified arrows.
      if (matchesKeybind(kb.toggleBlocks, e)) {
        e.preventDefault();
        e.stopPropagation();
        toggleBlocks();
        return;
      }
      if (matchesKeybind(kb.prevBlock, e)) {
        e.preventDefault();
        e.stopPropagation();
        jumpToAdjacentBlock(-1);
        return;
      }
      if (matchesKeybind(kb.nextBlock, e)) {
        e.preventDefault();
        e.stopPropagation();
        jumpToAdjacentBlock(1);
        return;
      }
      if (matchesKeybind(kb.jumpToFailure, e)) {
        e.preventDefault();
        e.stopPropagation();
        jumpToLastFailure();
        return;
      }
      // Reopen the most recently closed session. Intercepted unconditionally
      // so Ctrl+Shift+Z never reaches the shell as a control character.
      if (matchesKeybind(kb.reopenSession, e)) {
        e.preventDefault();
        e.stopPropagation();
        reopenLastClosedSession();
        return;
      }
      // Pane movement: only intercept when there actually is an adjacent pane.
      for (const [id, direction] of [
        ["focusLeft", "left"],
        ["focusDown", "down"],
        ["focusUp", "up"],
        ["focusRight", "right"],
      ] as const) {
        if (matchesKeybind(kb[id], e) && movePaneFocus(direction)) {
          e.preventDefault();
          e.stopPropagation();
          return;
        }
      }
      // Tab cycling: Ctrl+Tab / Ctrl+Shift+Tab move to the next/previous
      // panel in the workspace (wrapping). Intercepted unconditionally — an
      // active panel is effectively always present, and Tab would otherwise
      // reach the shell as a literal tab character.
      if (matchesKeybind(kb.nextTab, e)) {
        e.preventDefault();
        e.stopPropagation();
        cycleTab(1);
        return;
      }
      if (matchesKeybind(kb.previousTab, e)) {
        e.preventDefault();
        e.stopPropagation();
        cycleTab(-1);
        return;
      }
      // Maximize the active pane (Ctrl+Shift+M): same dockview group
      // maximize as fullscreen, but exposed as its own action/keybind so the
      // pane-zoom shortcut is available alongside Ctrl+F.
      if (matchesKeybind(kb.maximizePane, e)) {
        e.preventDefault();
        e.stopPropagation();
        togglePaneMaximize();
        return;
      }
      // Balance every split so all panes stay visible at their largest equal
      // size (Ctrl+Shift+L).
      if (matchesKeybind(kb.balancePanes, e)) {
        e.preventDefault();
        e.stopPropagation();
        balanceWorkspace();
        return;
      }
      // Fullscreen the active split/tab (Ctrl+F): maximize its group so it
      // fills the whole terminal area; pressing again restores the layout.
      // Intercepted unconditionally — Ctrl+F is forward-char in the shell,
      // and dockview's own maximize toggle happens right here.
      if (matchesKeybind(kb.fullscreen, e)) {
        e.preventDefault();
        e.stopPropagation();
        toggleFullscreen();
        return;
      }
      // Show/hide the special-keys bar (Ctrl+Shift+K by default).
      if (matchesKeybind(kb.toggleSpecialKeys, e)) {
        e.preventDefault();
        e.stopPropagation();
        toggleSpecialKeys();
        return;
      }
      // Broadcast toggle: stop the combo from reaching the shell when
      // rebound to a printable key.
      if (matchesKeybind(kb.broadcastToggle, e)) {
        e.preventDefault();
        e.stopPropagation();
        return;
      }
    },
    true,
  );
}
