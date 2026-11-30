import { invoke } from "@tauri-apps/api/core";
import type { FitAddon } from "@xterm/addon-fit";
import type { SearchAddon } from "@xterm/addon-search";
import type { Terminal } from "@xterm/xterm";
import type { GroupPanelPartInitParameters, IContentRenderer } from "dockview";
import { transferAwareness } from "../agent-awareness";
import { EDITOR_CMD, isAgentModeAll, isKnownModeAll } from "../agents";
import { blocksFor } from "../blocks";
import { broadcastToAll } from "../broadcast";
import { toSpawnEnvironment } from "../environments";
import { registerTerminalRoot } from "../file-drop";
import {
  type InputLineState,
  inputLineToTitle,
  sanitizeTitle,
  trackInputLine,
} from "../input-line";
import {
  customs,
  DEFAULT_MODE,
  environmentForMode,
  type Mode,
  modeCommand,
  startupPrompt,
} from "../modes";
import { ackOutput } from "../output-acks";
import { newSessionKey, persistenceEnabled } from "../persistent";
import { emitPluginEvent } from "../plugins";
import { getSettings } from "../settings";
import {
  panelStatus,
  panelToSession,
  parkedKeyFor,
  parkedSessions,
  pendingOutputs,
  refreshSidebarRunning,
  type SessionEntry,
  scheduleWorkspaceRefresh,
  sessions,
  terminalSessions,
} from "../state";
import {
  applyTerminalSettings,
  createTerminal,
  ensureTerminalFont,
  isAtBottom,
  setFollowing,
  setKittyResponder,
  syncSize,
  syncTerminalCursorFocus,
  terminalFontReady,
  writeToTerminal,
} from "../terminal";
import {
  clearIdle,
  clearIndicator,
  clearNotify,
  ensurePanelStatus,
  renderTitle,
  setBaseTitle,
} from "../titles";
import { setupTodoTxtPanel } from "../todotxt";

import { setupCopyOnSelect, setupMiddleClickPaste } from "./mouse";
import { resolveWorktree } from "./worktree";

export function createTerminalComponent(): IContentRenderer {
  const element = document.createElement("div");
  element.classList.add("terminal-panel");

  // Populated when the async spawn resolves; sync() no-ops until then.
  let sessionId: number | undefined;
  let terminal: Terminal | null = null;
  let fitAddon: FitAddon | null = null;
  let searchAddon: SearchAddon | null = null;

  function sync(): boolean {
    if (sessionId === undefined || !terminal || !fitAddon) return false;
    return syncSize(sessionId, fitAddon, terminal);
  }

  /**
   * Fit + pty_resize once the configured font is loaded. Fitting before the
   * font loads measures a fallback font's cell metrics and resizes the PTY
   * to a bogus size — the shell's startup output then renders at the wrong
   * width/height and the later correction garbles the scrollback. Retries on
   * the next frame if the panel is not yet laid out.
   */
  async function syncWhenReady(): Promise<void> {
    await ensureTerminalFont();
    if (terminal) applyTerminalSettings(terminal, getSettings());
    // syncSize still gates on terminalFontReady; by now it should pass.
    sync();
  }

  return {
    element,
    init({ api: panelApi, containerApi, params }: GroupPanelPartInitParameters) {
      const mode: Mode =
        typeof params.mode === "string" && isKnownModeAll(params.mode, customs())
          ? params.mode
          : DEFAULT_MODE;
      const cwd = typeof params.cwd === "string" ? params.cwd : undefined;
      const requestedName = typeof params.name === "string" ? params.name : undefined;
      const userTitle = typeof params.userTitle === "string" ? params.userTitle : undefined;
      // Stable key for tmux-backed persistence. Restored layouts carry the
      // key that names the still-running background session; fresh panels
      // mint one and persist it below.
      const sessionKey =
        typeof params.sessionKey === "string" && params.sessionKey
          ? params.sessionKey
          : newSessionKey();

      // Track this panel's tab title (OSC / input-line / user override).
      const st = ensurePanelStatus(panelApi.id, panelApi.title ?? "", userTitle);
      // Let right-click handlers map a terminal back to its panel cheaply.
      element.dataset.panelId = panelApi.id;

      // --- todo.txt: custom renderer, no terminal / PTY ---
      if (mode === "todotxt") {
        invoke<string>("workspace_cwd")
          .then((resolvedCwd) =>
            setupTodoTxtPanel(element, resolvedCwd, () => panelApi.setActive()),
          )
          .catch(() => setupTodoTxtPanel(element, "", () => panelApi.setActive()));
        return;
      }

      // A restored layout may carry the sessionId of a session parked in the
      // background when its workspace was left. Reuse that session: its PTY
      // kept running and its terminal (scrollback and all) was kept alive
      // off-screen — just move the element back into this panel. Input
      // forwarding, OSC titles and the resize handlers were wired when the
      // terminal was first created, so nothing else needs redoing.
      const parked =
        typeof params.sessionId === "number" ? parkedSessions.get(params.sessionId) : undefined;
      if (parked) {
        const parkedEntry = sessions.get(params.sessionId as number);
        if (parkedEntry) {
          const parkedKey = parkedKeyFor(params.sessionId as number);
          // Move the parked title/notification status back under the panel's
          // own id (it was re-keyed when the session was parked, so a live
          // panel could not collide with it). Pending timers are re-armed by
          // the next output event.
          const parkedSt = panelStatus.get(parkedKey);
          if (parkedSt) {
            panelStatus.delete(parkedKey);
            panelStatus.set(panelApi.id, parkedSt);
            clearIdle(parkedKey);
            clearNotify(parkedKey);
            // Paint the tab with the status kept across the park (the
            // serialized title may carry a stale indicator prefix).
            renderTitle(panelApi.id);
          }
          transferAwareness(parkedKey, panelApi.id);
          parkedSessions.delete(params.sessionId as number);
          sessionId = params.sessionId as number;
          terminal = parkedEntry.terminal;
          terminalSessions.set(terminal, sessionId);
          fitAddon = parkedEntry.fitAddon;
          searchAddon = parkedEntry.searchAddon;
          element.appendChild(parked.element);
          panelToSession.set(panelApi.id, sessionId);
          refreshSidebarRunning();
          scheduleWorkspaceRefresh();
          // The panel registers into its group only after this content
          // component is initialized, so backfill the reference next tick
          // (same as the fresh-spawn path below).
          setTimeout(() => {
            const panel = containerApi.getPanel(panelApi.id);
            if (panel && sessions.has(sessionId!)) parkedEntry.panel = panel;
          }, 0);
          panelApi.onDidDimensionsChange(() => sync());
          panelApi.onDidActiveChange(({ isActive }) => {
            if (isActive) {
              terminal?.focus();
              clearIndicator(panelApi.id);
            }
          });
          // The panel only gets its real size after it is laid out, so defer
          // the first fit + pty resize until the next tick (like the fresh-
          // spawn path, which relies on the async spawn timing).
          setTimeout(() => {
            void syncWhenReady();
            // Give every restored terminal its correct cursor rendering
            // (filled only in the active pane, outlined elsewhere).
            syncTerminalCursorFocus();
          }, 0);
          return;
        }
        // The parked session died in the background (exit event): fall
        // through and spawn a fresh one, like any other restored layout.
        parkedSessions.delete(params.sessionId as number);
      }

      const created = createTerminal();
      terminal = created.terminal;
      fitAddon = created.fitAddon;
      searchAddon = created.searchAddon;
      terminal.open(element);
      // terminal.element is only created by open(); re-apply settings so
      // element-dependent options (font ligatures) take effect. Do not fit
      // here: Dockview may still report a zero-size panel, and fitting that
      // state corrupts xterm's startup buffer with a 2x1 reflow.
      applyTerminalSettings(terminal, getSettings());

      // X11-style mouse conveniences: copy on select, middle-click paste.
      setupCopyOnSelect(terminal);
      setupMiddleClickPaste(terminal, element, () => panelApi.setActive());

      // OS file drops over this pane write the quoted path(s) into its PTY.
      registerTerminalRoot(element, () => sessionId);

      // Track the user's scroll intent so output stays pinned unless the user
      // explicitly scrolled up to read (see `followState`). xterm stopPropagation's
      // wheel/key events at the terminal element, so listen in the capture phase
      // on this panel root, which runs before xterm's own handlers.
      const followAtBottom = () => {
        if (isAtBottom(terminal!)) setFollowing(terminal!, true);
      };
      element.addEventListener(
        "wheel",
        (ev) => {
          if (!terminal?.element?.contains(ev.target as Node)) return;
          if (ev.deltaY < 0) {
            // Scrolling up = reading scrollback: leave follow mode.
            setFollowing(terminal, false);
          } else if (ev.deltaY > 0) {
            // Scrolling down re-enters follow mode once the viewport actually
            // reaches the bottom (trackpad bursts: re-check a frame later).
            requestAnimationFrame(followAtBottom);
          }
          // deltaY === 0 (momentum-scroll end) is handled by onScroll below.
        },
        { capture: true, passive: true },
      );
      element.addEventListener(
        "keydown",
        (ev) => {
          if (!terminal?.element?.contains(ev.target as Node)) return;
          if (ev.key === "PageUp") {
            setFollowing(terminal, false);
          } else if (ev.key === "PageDown" || ev.key === "End") {
            requestAnimationFrame(followAtBottom);
          }
        },
        { capture: true },
      );

      // xterm's onScroll fires for every viewport change (wheel, keyboard,
      // touch, and programmatic scrolls). Use it as a backstop: when the
      // viewport lands at the bottom — including after a momentum-scroll
      // whose final wheel event carries deltaY === 0 — re-enter follow mode
      // so the next output chunk stays pinned.
      terminal.onScroll(() => {
        if (isAtBottom(terminal!)) setFollowing(terminal!, true);
      });

      // Buffer of the input line currently being typed, used to title the
      // pane once the line is submitted to the agent.
      let inputState: InputLineState = { line: "", escape: 0 };

      // Once a program reports an OSC 0/2 title it owns this pane's tab, so
      // input-line titles no longer override it.
      let oscTitleSeen = false;

      // xterm parses OSC 0/1/2 and exposes the parsed title here; let the
      // running program's title win over the derived input-line one — but a
      // user-renamed tab is never overridden.
      //
      // Resolves the panel id and status at fire time so the handler stays
      // correct after a session is parked and restored into a different panel
      // (the captured `panelApi.id` would point at the original panel, whose
      // status was re-keyed).
      terminal.onTitleChange((title) => {
        const sanitized = sanitizeTitle(title);
        if (!sanitized) return;
        oscTitleSeen = true;
        const sid = sessionId;
        const livePanelId = sid !== undefined ? sessions.get(sid)?.panel?.id : panelApi.id;
        if (!livePanelId) return;
        const liveSt = panelStatus.get(livePanelId);
        if (liveSt?.userTitle) return;
        setBaseTitle(livePanelId, sanitized);
      });

      // Register input forwarding immediately so no early keystrokes are lost;
      // it no-ops until the session id is known.
      terminal.onData((data) => {
        if (sessionId !== undefined) {
          const sid = sessionId;
          // Typing happens at the prompt at the bottom of the buffer: the
          // user wants output to follow again (also covers pastes).
          setFollowing(terminal!, true);
          // Track the line being typed; when it is submitted (Enter) it
          // becomes this pane's title before being forwarded to the agent.
          inputState = trackInputLine(inputState, data, (line) => {
            // Fallback block boundaries for shells without OSC 133: every
            // submitted line becomes a navigable command block.
            blocksFor(terminal!).submitInput(line);
            if (isAgentModeAll(mode, customs()) && !oscTitleSeen) {
              const livePanelId = sessions.get(sid)?.panel?.id ?? panelApi.id;
              if (!livePanelId) return;
              const liveSt = panelStatus.get(livePanelId);
              if (liveSt?.userTitle) return;
              const title = inputLineToTitle(line);
              if (title) setBaseTitle(livePanelId, title);
            }
          });
          invoke("pty_write", { sessionId: sid, data }).catch(() => {});
          broadcastToAll(sid, data);
        }
      });

      panelApi.onDidDimensionsChange(() => sync());
      panelApi.onDidActiveChange(({ isActive }) => {
        if (isActive) {
          terminal?.focus();
          clearIndicator(panelApi.id);
        }
      });

      // Resolve the execution environment (local by default, or a configured
      // Docker/SSH profile) first: SSH sessions skip the local worktree, and
      // Docker sessions mount it into their per-session container.
      const environment = environmentForMode(mode);
      const spawnEnvironment = toSpawnEnvironment(environment);
      // Resolve the session: agent sessions auto-create a throwaway worktree
      // (unless restored with an existing cwd), then ask the backend for a
      // fresh PTY in the requested mode and directory, and wire the terminal
      // to it once we know its id.
      void resolveWorktree(mode, cwd, requestedName, environment?.kind)
        .then(async (resolved) => {
          let id: number;
          try {
            // Auto-run the agent (except raw). Pass the exact command only
            // when the CLI binary differs from the mode id. The Editor agent
            // resolves $EDITOR through the backend so a profile-set value
            // (and a per-platform fallback) is honored; custom agents pass
            // their full command line (args allowed).
            const command = modeCommand(mode);
            let autorun: string | undefined;
            if (command === EDITOR_CMD) {
              try {
                autorun = await invoke<string>("editor_command");
              } catch {
                autorun = "vi";
              }
            } else if (command !== undefined && command !== mode) {
              autorun = command;
            }
            // Fit before spawn now that the async worktree resolution gave
            // WebKitGTK time to complete layout (getBoundingClientRect on a
            // just-attached element may return zeros). Gated on the same
            // conditions as syncSize: non-zero element + font loaded.
            let spawnCols: number | undefined;
            let spawnRows: number | undefined;
            if (terminalFontReady()) {
              const el = terminal!.element;
              if (el) {
                const rect = el.getBoundingClientRect();
                if (rect.width > 0 && rect.height > 0) {
                  try {
                    fitAddon!.fit();
                  } catch {
                    /* ignore */
                  }
                  if (terminal!.cols > 2 && terminal!.rows > 1) {
                    spawnCols = terminal!.cols;
                    spawnRows = terminal!.rows;
                  }
                }
              }
            }
            id = await invoke<number>("pty_spawn", {
              mode,
              ...(resolved.cwd ? { cwd: resolved.cwd } : {}),
              ...(autorun !== undefined ? { autorun } : {}),
              ...(spawnCols !== undefined ? { cols: spawnCols } : {}),
              ...(spawnRows !== undefined ? { rows: spawnRows } : {}),
              ...(spawnEnvironment ? { environment: spawnEnvironment } : {}),
              // Persistent sessions run under tmux under this key, so a
              // restart can re-attach to the still-running agent.
              persistent: persistenceEnabled(),
              sessionKey,
            });
          } catch (err) {
            console.error("failed to spawn session", err);
            return;
          }
          sessionId = id;
          terminalSessions.set(terminal!, id);
          // Kitty graphics replies (transmit/query acknowledgements) go back
          // to the program running in this PTY.
          setKittyResponder(terminal!, (data) => {
            invoke("pty_write", { sessionId: id, data }).catch(() => {});
          });
          const entry: SessionEntry = {
            mode,
            terminal: terminal!,
            fitAddon: fitAddon!,
            searchAddon: searchAddon!,
            cwd: resolved.cwd,
            // Only auto-created throwaway worktrees are force-deleted on close.
            ...(resolved.created ? { worktreePath: resolved.cwd } : {}),
            ...(resolved.repo ? { repoCwd: resolved.repo } : {}),
          };
          sessions.set(id, entry);
          panelToSession.set(panelApi.id, id);
          // Persist the sessionId in the panel params so the saved workspace
          // layout can re-attach this session (instead of spawning a new one)
          // when the workspace is restored while the session is still alive.
          panelApi.updateParameters({
            sessionId: id,
            sessionKey,
            ...(resolved.cwd ? { cwd: resolved.cwd } : {}),
            ...(resolved.name ? { name: resolved.name } : {}),
          });
          emitPluginEvent("session:spawned", {
            sessionId: id,
            mode,
            cwd: resolved.cwd,
            panelId: panelApi.id,
            title: panelApi.title,
          });
          refreshSidebarRunning();
          scheduleWorkspaceRefresh();

          const pending = pendingOutputs.get(id);
          if (pending) {
            for (const chunk of pending) {
              if (terminal) {
                writeToTerminal(terminal, chunk.text, () => ackOutput(id, chunk.sent));
              } else {
                ackOutput(id, chunk.sent);
              }
            }
            pendingOutputs.delete(id);
          }

          // A per-agent profile may carry a startup prompt (e.g. a standing
          // instruction or a task). Give the agent time to boot before typing
          // it, and skip it if the session was closed in the meantime.
          const prompt = startupPrompt(mode);
          if (prompt && isAgentModeAll(mode, customs())) {
            setTimeout(() => {
              if (!sessions.has(id)) return;
              invoke("pty_write", { sessionId: id, data: `${prompt}\r` }).catch((err) =>
                console.error("failed to send startup prompt", err),
              );
            }, 3000);
          }

          // The panel is registered into its group only after this content
          // component is initialized, so backfill the reference next tick.
          setTimeout(() => {
            const panel = containerApi.getPanel(panelApi.id);
            if (panel && sessions.has(id)) entry.panel = panel;
          }, 0);

          // A fresh agent session's tab takes the worktree's codename.
          if (resolved.name && !st.userTitle && !oscTitleSeen) {
            setBaseTitle(panelApi.id, resolved.name);
          }

          // First pty_resize -> backend flushes the buffered prompt. Wait for
          // the configured font so the fit measures the real cell size (a
          // fallback font would resize the PTY wrong and garble the startup
          // output in the scrollback). syncSize also refuses zero-size panes.
          void syncWhenReady();
          // Reconcile cursor fill/outline state with the active pane instead
          // of unconditionally focusing: the session may have spawned while
          // another pane is focused, and stealing focus would leave this
          // terminal's cursor filled in an inactive pane.
          syncTerminalCursorFocus();
        })
        .catch((err) => console.error("failed to spawn session", err));
    },
    onShow() {
      sync();
    },
  };
}
