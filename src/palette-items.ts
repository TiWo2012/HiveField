/**
 * The command palette's item list: every open pane (with its rendered title,
 * mode icon, and cwd detail) followed by the available actions. Built fresh
 * every time the palette opens so the list reflects the live layout.
 */

import { invoke } from "@tauri-apps/api/core";
import { isKnownModeAll, modeIconAll, modeLabelAll } from "./agents";
import { jumpToAdjacentBlock, jumpToLastFailure, toggleBlocks } from "./blocks-ui";
import { openBootstrapModal } from "./bootstrap";
import { isBroadcasting, toggleBroadcast } from "./broadcast";
import { copyDiagnostics } from "./diagnostics";
import type { KeybindAction } from "./keybinds";
import { customs, DEFAULT_MODE, defaultMode, sessionModes } from "./modes";
import { openDirectory } from "./open-directory";
import { openPaletteWith, type PaletteItem } from "./palette";
import {
  detachedSessions,
  killPersistentSession,
  listPersistentSessions,
  reattachPersistentSession,
} from "./persistent";
import { pluginPaletteItems, reloadPlugins } from "./plugin-api";
import { openSearch } from "./search";
import {
  activeSessionEntry,
  addPanelWithMode,
  balanceWorkspace,
  cycleTab,
  isFullscreen,
  isPaneMaximized,
  movePaneFocus,
  reopenLastClosedSession,
  shortLabel,
  toggleFullscreen,
  togglePaneMaximize,
} from "./sessions";
import { getSettings } from "./settings";
import { openSettings, toggleSettings } from "./settings-ui";
import { renameWorkspacePrompt, switchToWorkspace } from "./sidebar";
import { snippetPickerItems } from "./snippets";
import { isSpecialKeysVisible, toggleSpecialKeys } from "./special-keys";
import { getApi, isPanelActive, panelToSession, sessions } from "./state";
import { renamePanel } from "./titles";
import { openWebDashboard } from "./web-dashboard";
import { openNewWindow } from "./windows";
import { getCurrentSlot, getWorkspaceCwd, getWorkspaceSlots } from "./workspace";

export function buildPaletteItems(): PaletteItem[] {
  const kb = () => getSettings().keybinds;
  const items: PaletteItem[] = [];

  for (const panel of getApi().panels) {
    const params = panel.api.getParameters() as Record<string, unknown>;
    const mode =
      typeof params.mode === "string" && isKnownModeAll(params.mode, customs())
        ? params.mode
        : DEFAULT_MODE;
    const sessionId = panelToSession.get(panel.id);
    const entry = sessionId !== undefined ? sessions.get(sessionId) : undefined;
    const cwd = entry?.cwd ?? (typeof params.cwd === "string" ? params.cwd : undefined);
    const detail = [isPanelActive(panel.id) ? "active" : null, cwd ? shortLabel(cwd) : null]
      .filter((part): part is string => part !== null)
      .join(" · ");
    items.push({
      id: panel.id,
      label: panel.title ?? "…",
      detail,
      icon: modeIconAll(mode, customs()),
      group: "Panes",
      run: () => {
        panel.api.setActive();
        const sid = panelToSession.get(panel.id);
        const e = sid !== undefined ? sessions.get(sid) : undefined;
        e?.terminal.focus();
      },
    });
  }

  const actions: Array<{
    label: string;
    detail?: string;
    icon?: string;
    run: () => void;
  }> = [
    // One "new tab" and one "new split" action per session mode; the fuzzy
    // finder keeps 30 actions navigable (type "cop" to jump to Copilot).
    ...sessionModes().map(({ mode, label, icon }) => ({
      label: `New ${label} tab`,
      detail: mode === defaultMode() ? kb().newTab : undefined,
      icon,
      run: () => addPanelWithMode(mode),
    })),
    ...sessionModes().map(({ mode, label, icon }) => ({
      label: `New ${label} split`,
      icon,
      run: () => addPanelWithMode(mode, { direction: "right" }),
    })),
    {
      label: "Insert prompt…",
      detail: (() => {
        const count = getSettings().promptSnippets.length;
        return `${count} snippet${count === 1 ? "" : "s"}`;
      })(),
      icon: "✎",
      run: () =>
        // Sub-picker: list every configured snippet; picking one pastes its
        // content into the active terminal (bracketed-paste aware).
        openPaletteWith(
          () =>
            snippetPickerItems((snippet) => {
              const entry = activeSessionEntry();
              if (entry) entry.terminal.paste(snippet.content);
            }),
          "Pick a prompt to insert…",
        ),
    },
    {
      label: "Find in terminal",
      detail: kb().find,
      icon: "⌕",
      run: () => openSearch(),
    },
    {
      label: "Command blocks…",
      detail: kb().toggleBlocks,
      icon: "▤",
      run: () => toggleBlocks(),
    },
    {
      label: "Jump to previous command block",
      detail: kb().prevBlock,
      icon: "↑",
      run: () => jumpToAdjacentBlock(-1),
    },
    {
      label: "Jump to next command block",
      detail: kb().nextBlock,
      icon: "↓",
      run: () => jumpToAdjacentBlock(1),
    },
    {
      label: "Jump to last failed command",
      detail: kb().jumpToFailure,
      icon: "⚠",
      run: () => jumpToLastFailure(),
    },
    {
      label: "Open directory…",
      detail: kb().openDirectory,
      icon: "📂",
      run: () => void openDirectory(),
    },
    {
      label: "Bootstrap project…",
      detail: "AGENTS.md, README, license, git",
      icon: "✦",
      run: () => void openBootstrapModal(getWorkspaceCwd()),
    },
    {
      label: "New window",
      detail: kb().newWindow,
      icon: "▭",
      run: () => openNewWindow(),
    },
    {
      label: "Open web dashboard",
      detail: "one browser view of this project",
      icon: "◫",
      run: () => {
        void openWebDashboard().catch((err) => console.error(err));
      },
    },
    {
      label: "Focus pane left",
      detail: kb().focusLeft,
      run: () => movePaneFocus("left"),
    },
    {
      label: "Focus pane right",
      detail: kb().focusRight,
      run: () => movePaneFocus("right"),
    },
    {
      label: "Focus pane up",
      detail: kb().focusUp,
      run: () => movePaneFocus("up"),
    },
    {
      label: "Focus pane down",
      detail: kb().focusDown,
      run: () => movePaneFocus("down"),
    },
    {
      label: "Next tab",
      detail: kb().nextTab,
      run: () => cycleTab(1),
    },
    {
      label: "Previous tab",
      detail: kb().previousTab,
      run: () => cycleTab(-1),
    },
    {
      label: "Rename active tab",
      detail: kb().renameTab,
      run: () => {
        const panel = getApi().activePanel;
        if (panel) void renamePanel(panel);
      },
    },
    {
      label: isPaneMaximized() ? "Restore pane size" : "Maximize active pane",
      detail: kb().maximizePane,
      icon: "⛶",
      run: () => togglePaneMaximize(),
    },
    {
      label: isFullscreen() ? "Exit fullscreen" : "Fullscreen active pane",
      detail: kb().fullscreen,
      icon: "⛶",
      run: () => toggleFullscreen(),
    },
    {
      label: "Balance panes",
      detail: kb().balancePanes,
      icon: "▚",
      run: () => balanceWorkspace(),
    },
    {
      label: "Close active panel",
      detail: kb().closePanel,
      run: () => getApi().activePanel?.api.close(),
    },
    {
      label: isSpecialKeysVisible() ? "Hide special keys bar" : "Show special keys bar",
      detail: kb().toggleSpecialKeys,
      icon: "⌨",
      run: () => toggleSpecialKeys(),
    },
    {
      label: isBroadcasting() ? "Stop broadcasting input" : "Broadcast input to all panes",
      detail: kb().broadcastToggle,
      icon: "⤳",
      run: () => toggleBroadcast(),
    },
    {
      label: "Reopen last closed session",
      detail: kb().reopenSession,
      icon: "↺",
      run: () => reopenLastClosedSession(),
    },
    {
      label: "Reattach background session…",
      icon: "⧉",
      run: () => {
        // Persistent tmux sessions that outlived their pane (crash before the
        // layout was saved, or closed from another window) can be brought
        // back into a new pane.
        void listPersistentSessions().then((all) => {
          const detached = detachedSessions(all);
          openPaletteWith(
            () =>
              detached.length === 0
                ? [
                    {
                      id: "persistent-none",
                      label: "No detached background sessions",
                      icon: "⧉",
                      group: "Background sessions",
                      run: () => {},
                    },
                  ]
                : detached.map((session) => ({
                    id: `persistent-${session.key}`,
                    label:
                      session.title ??
                      `${modeLabelAll(session.mode, customs())} session (${session.key.slice(0, 8)})`,
                    detail: session.cwd ? shortLabel(session.cwd) : session.key,
                    icon: modeIconAll(session.mode, customs()),
                    group: "Background sessions",
                    run: () => reattachPersistentSession(session),
                  })),
            "Re-attach a background session…",
          );
        });
      },
    },
    {
      label: "Kill detached background sessions",
      icon: "⏹",
      run: () => {
        void listPersistentSessions().then((all) => {
          for (const session of detachedSessions(all)) {
            void killPersistentSession(session.key);
          }
        });
      },
    },
    {
      label: "Send SIGINT to all panes",
      icon: "⏹",
      run: () => {
        // Ctrl+C as a PTY byte: the tty driver turns 0x03 into SIGINT for
        // the foreground process group of every live session in this
        // workspace (parked background sessions are not touched).
        for (const panel of getApi().panels) {
          const sessionId = panelToSession.get(panel.id);
          if (sessionId === undefined || !sessions.has(sessionId)) continue;
          invoke("pty_write", { sessionId, data: "\x03" }).catch(() => {});
        }
      },
    },
    {
      label: "Close all panes",
      icon: "✕",
      run: () => {
        // Snapshot the list: closing a panel mutates api.panels mid-loop.
        // Each close goes through onDidRemovePanel, which kills the session
        // and tears down its terminal/worktree as usual.
        for (const panel of [...getApi().panels]) panel.api.close();
      },
    },
    {
      label: "Copy diagnostics",
      icon: "🩺",
      run: () => {
        // Best-effort: an IPC/clipboard failure shouldn't crash the palette;
        // the user can retry or use `hivefield --doctor` instead.
        void copyDiagnostics().catch((err) => console.error(err));
      },
    },
    {
      label: "Reload plug-ins",
      icon: "🔌",
      run: () => {
        // Deactivate every loaded plug-in, re-scan the plug-ins directory,
        // and activate what is there now. Failures are logged per plug-in;
        // the palette stays usable either way.
        void reloadPlugins().catch((err) => console.error("[plugins] reload failed", err));
      },
    },
    {
      label: "Settings",
      detail: kb().settings,
      icon: "⚙",
      run: () => toggleSettings(),
    },
    {
      label: "Keybindings…",
      detail: kb().settings,
      icon: "⌨",
      run: () => openSettings("keybinds"),
    },
  ];
  for (const action of actions) {
    items.push({ id: `action-${action.label}`, group: "Actions", ...action });
  }

  // Every workspace slot: jump to it (Ctrl+1…Ctrl+0) or rename it.
  for (const ws of getWorkspaceSlots()) {
    const isCurrent = ws.slot === getCurrentSlot();
    items.push({
      id: `workspace-${ws.slot}`,
      label: ws.name ? `Workspace ${ws.slot} · ${ws.name}` : `Workspace ${ws.slot}`,
      detail: isCurrent
        ? "current"
        : ws.hasLayout
          ? kb()[`workspace${ws.slot}` as KeybindAction]
          : "empty",
      icon: "▦",
      group: "Workspaces",
      run: () => switchToWorkspace(ws.slot),
    });
  }
  items.push({
    id: `action-rename-workspace-${getCurrentSlot()}`,
    label: `Rename workspace ${getCurrentSlot()}`,
    icon: "▦",
    group: "Workspaces",
    run: () => void renameWorkspacePrompt(getCurrentSlot()),
  });
  // Plug-in commands live in their own palette group, after the built-ins.
  items.push(...pluginPaletteItems());
  return items;
}
