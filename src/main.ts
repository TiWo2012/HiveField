/**
 * Composition root: builds the dockview layout, wires every feature module
 * together, and owns the startup/splash flow.
 *
 * All feature logic lives in dedicated modules (sessions, sidebar, titles,
 * bell, dnd, menus, keyboard, palette-items, listeners, terminal, …); this
 * file only glues them together, so the app's wiring is readable in one
 * place and each concern is independently testable.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  type AddPanelPositionOptions,
  createDockview,
  type IDockviewPanel,
  positionToDirection,
} from "dockview";
import "dockview/dist/styles/dockview.css";
import "./styles.css";
import { clearAwareness } from "./agent-awareness";
import { isKnownModeAll, RAW_MODE } from "./agents";
import { initApiBridge } from "./api-bridge";
import { blocksFor } from "./blocks";
import { initBlocksUi, refreshBlocks } from "./blocks-ui";
import { openBootstrapModal } from "./bootstrap";
import { fetchDemoReport, showDemoReport } from "./demo";
import {
  isHiveFieldDrag,
  markDragOpenedSession,
  resolveDragPayload,
  setupSidebarDndFallback,
} from "./dnd";
import { initFileDrop, shellQuote } from "./file-drop";
import { scheduleGitDiffReport } from "./git-toast";
import { setupKeyboard } from "./keyboard";
import { registerGlobalListeners } from "./listeners";
import { setupContextMenu } from "./menus";
import { customs, defaultMode, sessionModes } from "./modes";
import { openDirectory, openDirectoryAt } from "./open-directory";
import { initPalette } from "./palette";
import { buildPaletteItems } from "./palette-items";
import { initPlugins } from "./plugin-api";
import { emitPluginEvent } from "./plugins";
import { initRightSidebar } from "./right-sidebar";
import { initSearch, isSearchOpen, rerunSearch } from "./search";
import {
  activeSessionEntry,
  addPanelWithMode,
  createTerminalComponent,
  removeSessionWorktree,
} from "./sessions";
import { getSettings, loadSettings, subscribe } from "./settings";
import {
  buildSidebar,
  refreshSidebarRunning,
  refreshWorkspaceInfo,
  renderWorkspaceStrip,
  scheduleWorkspaceRefresh,
  syncSidebarSourcesToSettings,
} from "./sidebar";
import { applySpecialKeysSetting, initSpecialKeys } from "./special-keys";
import { mountSplash, type SplashHandle } from "./splash";
import {
  bumpPanelCounter,
  discardSession,
  getApi,
  panelStatus,
  panelToSession,
  parkedSessions,
  pendingOutputs,
  recordClosedSession,
  sessions,
  setApi,
  setSidebarHooks,
  setWindowFocused,
} from "./state";
import { initStatusBar, refreshStatusBar } from "./status-bar";
import {
  applyTerminalSettings,
  applyUiTheme,
  ensureTerminalFont,
  syncSize,
  syncTerminalCursorFocus,
} from "./terminal";
import { getTheme } from "./themes";
import { clearIndicator, panelForTabElement, renamePanel } from "./titles";
import { checkForUpdatesOnStartup } from "./update-prompt";
import { openNewWindow } from "./windows";
import {
  bindWorkspaceSave,
  clearCurrentWorkspaceIfEmpty,
  getWorkspaceCwd,
  getWorkspaceSlots,
  loadWorkspaces,
  restoreWorkspace,
} from "./workspace";

async function init() {
  await loadSettings();

  // Report repo changes since launch 10s after startup (git diff against the
  // HEAD commit captured at launch).
  scheduleGitDiffReport();

  // Track OS window focus so agent-done notifications still fire while the
  // user is in another application (even when the agent's panel is active).
  const win = getCurrentWindow();
  setWindowFocused(await win.isFocused().catch(() => true));
  win.onFocusChanged(({ payload }) => {
    setWindowFocused(payload);
  });

  // Keep every open terminal in sync with the settings, and let the whole UI
  // use the chosen font family + theme (sidebar, tabs, settings page).
  subscribe((settings) => {
    // Load the (possibly changed) configured font so syncSize can fit.
    void ensureTerminalFont();
    for (const [id, entry] of sessions) {
      applyTerminalSettings(entry.terminal, settings);
      // Parked sessions live in off-screen zero-size containers; fitting
      // them would resize the PTY to garbage dimensions (2 cols × 1 row),
      // corrupting running processes. Skip them — they'll be resized when
      // their workspace is restored and their element is laid out again.
      if (!parkedSessions.has(id)) syncSize(id, entry.fitAddon, entry.terminal);
    }
    document.documentElement.style.setProperty(
      "--hivefield-font",
      `"${settings.fontFamily}", monospace`,
    );
    applyUiTheme(settings);
    // Keep the status bar's keybind hint current.
    refreshStatusBar();
    // Show/hide the special-keys bar as configured.
    applySpecialKeysSetting();
    // Re-apply search highlights so they pick up the new theme colors.
    if (isSearchOpen()) rerunSearch();
  });

  await registerGlobalListeners();

  // Load the configured terminal font up front so the first fit() measures
  // the real cell size — a fallback font's metrics would resize the PTY
  // wrong and garble the shell's startup output in the scrollback. Also
  // refit every terminal once the font actually lands (covers sessions that
  // spawned before the font finished loading, and font changes in settings).
  void ensureTerminalFont();
  try {
    const fonts = (document as Document & { fonts?: FontFaceSet }).fonts;
    if (fonts?.ready) {
      fonts.ready.then(() => {
        for (const [id, entry] of sessions) {
          if (!parkedSessions.has(id)) syncSize(id, entry.fitAddon, entry.terminal);
        }
      });
    }
  } catch {
    // Font API unavailable — nothing to wait on.
  }

  // The native File menu items broadcast these events; only the focused
  // window acts on them (it knows its own launch directory, which it passes
  // to the backend so the new window opens on the same project).
  await listen("menu://open-directory", async () => {
    const win = getCurrentWindow();
    if (await win.isFocused().catch(() => true)) await openDirectory();
  });
  await listen("menu://new-window", async () => {
    const win = getCurrentWindow();
    if (await win.isFocused().catch(() => true)) openNewWindow();
  });

  buildSidebar();
  // The sidebar's Running list and Workspace section re-render on state
  // changes through these hooks; also rebuild its drag sources when the
  // visible-agent selection changes.
  setSidebarHooks({
    refreshRunning: refreshSidebarRunning,
    scheduleWorkspaceRefresh: scheduleWorkspaceRefresh,
  });
  syncSidebarSourcesToSettings();
  refreshSidebarRunning();
  void refreshWorkspaceInfo();

  setApi(
    createDockview(document.getElementById("terminal")!, {
      createComponent: createTerminalComponent,
      disableFloatingGroups: true,
      theme: getTheme(getSettings().theme).dockview,
      dropOverlayModel: ({ location }) => {
        // Wider edge zones on the terminal content so dropping a session as a
        // split in a chosen direction is easy to hit (default is 20%).
        if (location !== "content") return undefined;
        return { activationSize: { value: 30, type: "percentage" } };
      },
    }),
  );
  applyUiTheme(getSettings());

  // Local HTTP control API: answer bridged UI actions (panes, tabs,
  // workspaces, broadcast) for `src-tauri/src/api.rs`.
  initApiBridge();

  // Right sidebar: git status/history graph, branches, and a file explorer.
  initRightSidebar();

  // Accept our sidebar drags so dockview shows the drop-target overlay.
  getApi().onUnhandledDragOver((event) => {
    if (isHiveFieldDrag((event.nativeEvent as DragEvent).dataTransfer)) {
      event.accept();
    }
  });

  // Create a new session where the sidebar entry was dropped. Session drops
  // always open as a *split*, never as a tab: dropping in the middle of a
  // pane splits to the right (kitty-style default) so users don't have to
  // hit a thin edge or drag a tab out afterwards. Ctrl+Shift+T is still the
  // way to open a session as a tab.
  getApi().onDidDrop((event) => {
    const drag = resolveDragPayload((event.nativeEvent as DragEvent).dataTransfer);
    if (!drag) return;

    try {
      const direction = positionToDirection(event.position);
      const splitDirection = direction === "within" ? "right" : direction;
      let position: AddPanelPositionOptions | undefined;
      if (event.panel) {
        position = { direction: splitDirection, referencePanel: event.panel };
      } else if (event.group) {
        position = { direction: splitDirection, referenceGroup: event.group };
      } else {
        position = { direction: splitDirection };
      }

      addPanelWithMode(drag.mode, position, drag.cwd);
      markDragOpenedSession();
    } catch (err) {
      // A bad position must not swallow the drop: the document-level
      // fallback opens the session at the pointer instead.
      console.error("drop failed to open session", err);
    }
  });

  // WebKitGTK can drop the final `drop` near pane top/bottom edges, deliver
  // it late, or swallow it entirely; make sure a released session still opens.
  setupSidebarDndFallback();

  getApi().onDidRemovePanel((panel: IDockviewPanel) => {
    // A workspace that just lost its last panel and has no name is completely
    // empty: drop it (saved layout included) so it goes away from the
    // strip/palette and from disk. Named workspaces are kept.
    clearCurrentWorkspaceIfEmpty();
    const sessionId = panelToSession.get(panel.id);
    if (sessionId === undefined) return;
    const entry = sessions.get(sessionId);
    if (entry) {
      if (parkedSessions.has(sessionId)) {
        // Workspace switch-away: parkWorkspaceSessions() already moved the
        // terminal off-screen. Keep the session running in the background —
        // it is re-attached when this workspace comes back. The session
        // entry, panel status and timers are deliberately kept so the tab
        // indicator / agent-done notifications keep working while hidden.
      } else {
        // Remember the session so Ctrl+Shift+Z can re-create it (fresh PTY,
        // same mode/directory/title) before its state is torn down.
        const closedTitle = panelStatus.get(panel.id)?.baseTitle ?? panel.title;
        recordClosedSession({
          mode: entry.mode,
          cwd: entry.cwd,
          title: closedTitle,
          worktreeWasAuto: entry.worktreePath !== undefined,
        });
        emitPluginEvent("session:closed", {
          sessionId,
          mode: entry.mode,
          cwd: entry.cwd,
          panelId: panel.id,
          title: closedTitle,
        });
        invoke("pty_kill", { sessionId }).catch(() => {});
        // Auto-created throwaway worktrees are torn down with the session.
        removeSessionWorktree(entry);
        blocksFor(entry.terminal).dispose();
        entry.terminal.dispose();
        sessions.delete(sessionId);
        discardSession(sessionId);
        pendingOutputs.delete(sessionId);
        clearIndicator(panel.id);
        clearAwareness(panel.id);
        panelStatus.delete(panel.id);
      }
    }
    panelToSession.delete(panel.id);
    refreshSidebarRunning();
    scheduleWorkspaceRefresh();
    renderWorkspaceStrip();
    // If the searched terminal just went away, move the highlights onto
    // whatever is active now (or clear them if nothing is).
    if (isSearchOpen()) rerunSearch();
  });

  setupKeyboard();
  setupContextMenu();

  // Status bar (below the terminal area): broadcast toggle + active session info.
  initStatusBar();
  // Special-keys bar sits between the terminal and the status bar.
  initSpecialKeys(document.getElementById("terminal-area")!);

  // Floating search bar (Ctrl+Shift+F) over the terminal workspace.
  initSearch({
    container: document.getElementById("terminal")!,
    getActive: () => activeSessionEntry(),
    toggleKeybind: () => getSettings().keybinds.find,
  });

  // Floating command-block navigator (Ctrl+Shift+K): rerun / copy output /
  // jump to any command in the active pane's scrollback.
  initBlocksUi({ container: document.getElementById("terminal")! });

  // Command palette (Ctrl+Shift+P): fuzzy finder over panes and actions.
  initPalette({
    getItems: buildPaletteItems,
    onClose: () => activeSessionEntry()?.terminal.focus(),
    toggleKeybind: () => getSettings().keybinds.palette,
  });

  // OS file drops: insert shell-quoted paths into the pane under the pointer,
  // falling back to the active session when the drop misses every pane.
  initFileDrop(() => {
    const panel = getApi().activePanel;
    if (!panel) return undefined;
    return panelToSession.get(panel.id);
  }).catch((err) => console.error("failed to init file drop", err));

  // If the user switches panels while searching, move the highlights to the
  // newly active terminal instead of leaving them stale on the old one, and
  // clear any activity/completion indicator on the newly focused tab.
  getApi().onDidActivePanelChange(() => {
    if (isSearchOpen()) rerunSearch();
    refreshBlocks();
    refreshSidebarRunning();
    const panel = getApi().activePanel;
    if (panel) clearIndicator(panel.id);
    syncTerminalCursorFocus();
    refreshStatusBar();
  });

  // Double-click a tab to rename it.
  document.addEventListener("dblclick", (e) => {
    const target = e.target as HTMLElement | null;
    const tabEl = target?.closest?.(".dv-tab");
    if (!tabEl || !(tabEl instanceof HTMLElement)) return;
    e.preventDefault();
    const panel = panelForTabElement(tabEl);
    if (panel) void renamePanel(panel);
  });

  // Resolve the launch directory and its saved layouts up front so the splash
  // can label the resume action (idempotent; restoreWorkspace re-reads too).
  await loadWorkspaces();
  const hasSavedWorkspace = getWorkspaceSlots().some((slot) => slot.hasLayout);
  // A blank launch directory gets a non-blocking bootstrap offer on the
  // splash (starters like AGENTS.md plus an optional git repository).
  const launchDirEmpty = await invoke<boolean>("project_is_empty").catch(() => false);

  /**
   * Restore the saved layout for the launch directory. Restored panels carry
   * serialized ids like `panel-1`, so bump the panel counter past them before
   * any new panel is added (avoids duplicate ids).
   */
  async function resumeSavedWorkspace(): Promise<boolean> {
    const restored = await restoreWorkspace(getApi());
    if (restored) {
      for (const panel of getApi().panels) {
        const m = /^panel-(\d+)$/.exec(panel.id);
        if (m) bumpPanelCounter(parseInt(m[1], 10));
      }
    }
    return restored;
  }

  /**
   * Write `data` into the active session's PTY once it exists (sessions spawn
   * asynchronously after their panel is created). Retries for a couple of
   * seconds, then gives up — the drop is best-effort, like normal file drops.
   */
  function writeIntoActiveSession(data: string): void {
    let attempts = 0;
    const tryWrite = () => {
      const panel = getApi().activePanel;
      const sessionId = panel ? panelToSession.get(panel.id) : undefined;
      if (sessionId !== undefined) {
        invoke("pty_write", { sessionId, data }).catch((err) =>
          console.error("failed to write dropped path", err),
        );
        return;
      }
      if (++attempts < 40) setTimeout(tryWrite, 50);
    };
    tryWrite();
  }

  let splash!: SplashHandle;

  /**
   * Dismiss the splash and continue: restore the launch directory's saved
   * layout (the deferred auto-resume). `dropPath`, when a folder/file was
   * dropped on the splash, still lands in the shell once a session is up;
   * with nothing to restore, a dropped *folder* becomes the new session's
   * directory instead.
   */
  async function continueFromSplash(dropPath?: string): Promise<void> {
    splash.hide();
    const restored = await resumeSavedWorkspace();
    // Reconcile cursor fill/outline state with the active pane once restored
    // (or fresh) sessions are attached.
    syncTerminalCursorFocus();
    if (dropPath) {
      if (restored) {
        // The drop happened while the splash deferred the resume — land the
        // path in the restored shell, like a normal file drop would.
        writeIntoActiveSession(shellQuote(dropPath));
      } else {
        const isDir = await invoke<boolean>("dir_exists", { path: dropPath }).catch(() => false);
        if (isDir) {
          // Nothing saved here: the dropped folder becomes this window's
          // project, exactly like launching hiveField inside it.
          await openDirectoryAt(dropPath);
        } else {
          addPanelWithMode(defaultMode() ?? RAW_MODE);
          writeIntoActiveSession(shellQuote(dropPath));
        }
      }
    } else if (!restored) {
      // Fresh start with no saved layout: open the configured default agent.
      // When the setting is "nothing", leave the workspace empty — sessions
      // are started from the sidebar or palette instead.
      const mode = defaultMode();
      if (mode) addPanelWithMode(mode);
    }
  }

  // A `--demo` launch (the installer's "hiveField Demo" launcher) opens the
  // sample workspace and its compatibility report instead of the welcome
  // screen. A failed report falls back to the normal splash flow.
  const demo = await fetchDemoReport().catch((err) => {
    console.error("failed to load the demo report", err);
    return null;
  });
  if (demo?.active) {
    // Two live shells side by side, with the Todo.txt renderer below them.
    // The demo report stays on top until dismissed, then the panes are ready
    // to explore.
    const left = addPanelWithMode(RAW_MODE);
    const right = addPanelWithMode(RAW_MODE, {
      direction: "right",
      referencePanel: left,
    });
    addPanelWithMode("todotxt", {
      direction: "below",
      referencePanel: right,
    });
    showDemoReport(demo);
  } else {
    // Always show the welcome screen *before* auto-resuming — except when this
    // window was opened with a session start request (an agent dragged out of
    // another window): then open the requested session directly, so the drag-out
    // gesture lands the agent in the new window without a welcome step.
    const startMode = new URLSearchParams(location.search).get("start");
    if (startMode && isKnownModeAll(startMode, customs())) {
      addPanelWithMode(startMode);
    } else {
      splash = mountSplash(document.getElementById("terminal")!, {
        cwd: getWorkspaceCwd(),
        hasSavedWorkspace,
        // Whether a default session is configured (the resume button label
        // and the skip link reflect it: "nothing" opens an empty workspace).
        hasDefaultSession: defaultMode() !== undefined,
        // The first few visible agents (respecting the settings filter) plus
        // the raw shell, matching the sidebar's session sources.
        quickAgents: sessionModes().slice(0, 4),
        cwdIsEmpty: launchDirEmpty,
        onBootstrap: () => {
          splash.hide();
          void openBootstrapModal(getWorkspaceCwd());
        },
        onContinue: () => void continueFromSplash(),
        onOpenProject: (path) => {
          // Switch this window to the chosen project: its saved workspace is
          // restored (or the default agent starts there), and every later pane
          // and worktree belongs to that directory.
          void openDirectoryAt(path);
        },
        onNewSession: (mode) => addPanelWithMode(mode),
        onSkip: () => {
          // "Skip — open a fresh session here": open the configured default
          // agent; with the setting at "nothing", dismiss the splash and leave
          // the workspace empty (sessions are started from the sidebar or
          // palette).
          const mode = defaultMode();
          if (mode) addPanelWithMode(mode);
          else splash.hide();
        },
        onForgetProject: (path) => {
          void invoke("workspace_set", { cwd: path, layout: null }).catch(() => {});
        },
        onDropPath: (path) => void continueFromSplash(path),
      });
      // Any panel appearing (sidebar drop, palette action, keyboard shortcut, …)
      // dismisses the splash.
      getApi().onDidAddPanel(() => splash.hide());
    }
  }

  // Persist subsequent layout changes for this launch directory.
  bindWorkspaceSave(getApi());

  // Keep the sidebar workspace strip in sync with the live layout (a new tab
  // or split marks the current slot as having a layout immediately).
  getApi().onDidLayoutChange(() => renderWorkspaceStrip());
  renderWorkspaceStrip();

  // Load user plug-ins from <app_config_dir>/plugins/. They contribute palette
  // commands and can subscribe to session/workspace/settings events. A broken
  // plug-in is logged and skipped; it never blocks startup.
  void initPlugins();

  // Ask GitHub for a newer release in the background (never blocks startup).
  // A hit shows the prominent update prompt; failures are silent.
  void checkForUpdatesOnStartup();
}

init().catch((err) => console.error("failed to initialize terminal layout", err));
