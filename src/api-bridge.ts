/**
 * Frontend half of the local HTTP control API (`src-tauri/src/api.rs`).
 *
 * The Rust server owns authentication, routing and all PTY/file/git work. UI
 * state — dockview panes, tabs, workspace slots, broadcast mode — only exists
 * in this process, so native endpoints that touch it forward an
 * `api://request` event here and wait for the `api_respond` IPC command.
 *
 * Handlers stay thin: they compose the same exported functions the keyboard,
 * palette and context menus use, so HTTP control cannot drift from the UI.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AddPanelPositionOptions, GroupNavigationDirection, IDockviewPanel } from "dockview";
import { awarenessEntries, awarenessFor } from "./agent-awareness";
import { isKnownModeAll, RAW_MODE } from "./agents";
import { isBroadcasting, toggleBroadcast } from "./broadcast";
import { customs, defaultMode, type Mode } from "./modes";
import { hideRightSidebar, isRightSidebarVisible, showRightSidebar } from "./right-sidebar";
import { addPanelWithMode, cycleTab, killParkedSession, movePaneFocus } from "./sessions";
import { type AppSettings, getSettings, resetSettings, updateSettings } from "./settings";
import { switchToWorkspace } from "./sidebar";
import { getApi, panelStatus, panelToSession, parkedSessions, sessions } from "./state";
import { dispatchTasksFromFile, taskAssignments } from "./task-dispatch";
import { panelModeLabel, setPanelTitle } from "./titles";
import { parseTasks } from "./todotxt-core";
import { getCurrentSlot, getWorkspaceCwd, getWorkspaceSlots, renameWorkspace } from "./workspace";

interface ApiRequest {
  id: number;
  action: string;
  params?: Record<string, unknown>;
}

interface PaneInfo {
  id: string;
  title: string;
  mode: string | null;
  cwd: string | null;
  sessionId: number | null;
  active: boolean;
  maximized: boolean;
  width: number;
  height: number;
  parked: boolean;
  /** Best-effort activity read from the session's output. */
  agentState: string;
  agentReason: string | null;
}

function panelById(panelId: unknown): IDockviewPanel {
  const id = typeof panelId === "string" ? panelId : "";
  const panel = id ? getApi()?.getPanel(id) : undefined;
  if (!panel) throw new Error(`no pane with id '${id}'`);
  return panel;
}

function paneInfo(panel: IDockviewPanel): PaneInfo {
  const params = panel.api.getParameters() as Record<string, unknown>;
  const sessionId = panelToSession.get(panel.id);
  const entry = sessionId === undefined ? undefined : sessions.get(sessionId);
  const st = panelStatus.get(panel.id);
  const aw = awarenessFor(panel.id);
  return {
    id: panel.id,
    title: st?.baseTitle ?? panel.title ?? "",
    mode: typeof params.mode === "string" ? params.mode : null,
    cwd: typeof params.cwd === "string" ? params.cwd : (entry?.cwd ?? null),
    sessionId: sessionId ?? null,
    active: getApi().activePanel?.id === panel.id,
    maximized: panel.api.isMaximized(),
    width: Math.round(panel.api.width ?? 0),
    height: Math.round(panel.api.height ?? 0),
    parked: sessionId !== undefined && parkedSessions.has(sessionId),
    agentState: aw?.activity ?? "unknown",
    agentReason: aw?.reason ?? null,
  };
}

function resolveMode(raw: unknown): Mode {
  const requested = typeof raw === "string" && raw.trim() ? raw.trim() : undefined;
  if (requested) {
    if (!isKnownModeAll(requested, customs())) {
      throw new Error(`unknown session mode '${requested}'`);
    }
    return requested;
  }
  return defaultMode() ?? RAW_MODE;
}

function direction(raw: unknown): "left" | "right" | "above" | "below" | "within" {
  const value = typeof raw === "string" ? raw : "right";
  if (
    value === "left" ||
    value === "right" ||
    value === "above" ||
    value === "below" ||
    value === "within"
  ) {
    return value;
  }
  throw new Error(`invalid direction '${value}' (left|right|above|below|within)`);
}

function positionFrom(params: Record<string, unknown>): AddPanelPositionOptions | undefined {
  if (!params.direction && !params.referencePanel && !params.panelId) return undefined;
  const dir = direction(params.direction);
  const refId = params.referencePanel ?? params.panelId;
  if (dir === "within" && typeof refId !== "string") {
    throw new Error("a 'within' split needs a reference pane");
  }
  // The AddPanelPositionOptions union discriminates on the presence of a
  // reference; build the matching shape rather than widening to AbsolutePosition.
  return (
    typeof refId === "string" && refId
      ? { direction: dir, referencePanel: panelById(refId) }
      : { direction: dir === "within" ? "right" : dir }
  ) as AddPanelPositionOptions;
}

/** Wait until an asynchronously spawned session is registered for a panel. */
async function waitForSession(panelId: string, timeoutMs = 15_000): Promise<number> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const sid = panelToSession.get(panelId);
    if (sid !== undefined) return sid;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error(`session for pane '${panelId}' did not start within ${timeoutMs}ms`);
}

async function createPane(params: Record<string, unknown>): Promise<unknown> {
  const mode = resolveMode(params.mode);
  const cwd = typeof params.cwd === "string" && params.cwd ? params.cwd : undefined;
  const title = typeof params.title === "string" && params.title ? params.title : undefined;
  const panel = addPanelWithMode(mode, positionFrom(params), cwd, title);
  const sessionId = await waitForSession(panel.id);
  return { pane: paneInfo(panel), sessionId };
}

function sessionList() {
  const panes = getApi()?.panels ?? [];
  return {
    panes: panes.map(paneInfo),
    sessions: [...sessions.entries()].map(([id, entry]) => ({
      id,
      mode: entry.mode,
      cwd: entry.cwd ?? null,
      panelId: entry.panel?.id ?? null,
      running: true,
    })),
    parked: [...parkedSessions.entries()].map(([id, parked]) => ({
      id,
      slot: parked.slot,
      mode: sessions.get(id)?.mode ?? null,
    })),
  };
}

function snapshot() {
  const api = getApi();
  return {
    ...sessionList(),
    activePane: api?.activePanel ? paneInfo(api.activePanel) : null,
    workspace: {
      cwd: getWorkspaceCwd() ?? null,
      slot: getCurrentSlot(),
      slots: getWorkspaceSlots(),
    },
    broadcasting: isBroadcasting(),
    sidebarVisible: isRightSidebarVisible(),
  };
}

/** Close a pane; agents' throwaway worktrees are cleaned up by the normal path. */
function closeSession(sessionId: number): unknown {
  for (const [panelId, sid] of panelToSession) {
    if (sid !== sessionId) continue;
    const panel = getApi()?.getPanel(panelId);
    if (panel) {
      panel.api.close();
      return { sessionId, closed: true, panelId };
    }
  }
  if (sessions.has(sessionId) || parkedSessions.has(sessionId)) {
    killParkedSession(sessionId);
    return { sessionId, closed: true, parked: true };
  }
  return invoke("pty_kill", { sessionId }).then(() => ({ sessionId, closed: true }));
}

type Handler = (params: Record<string, unknown>) => unknown;

const handlers: Record<string, Handler> = {
  "actions.list": () => ({
    actions: [
      "state.get",
      "pane.list",
      "pane.get",
      "pane.create",
      "pane.split",
      "pane.close",
      "pane.focus",
      "pane.zoom",
      "pane.fullscreen",
      "pane.rename",
      "pane.cycle",
      "pane.moveFocus",
      "session.create",
      "session.list",
      "session.close",
      "agent.list",
      "agent.get",
      "tasks.list",
      "tasks.dispatch",
      "workspace.list",
      "workspace.switch",
      "workspace.rename",
      "broadcast.get",
      "broadcast.set",
      "sidebar.get",
      "sidebar.set",
      "settings.get",
      "settings.patch",
      "settings.set",
      "settings.reset",
    ],
  }),
  "state.get": () => snapshot(),
  "pane.list": () => (getApi()?.panels ?? []).map(paneInfo),
  "pane.get": (p) => paneInfo(panelById(p.panelId)),
  "pane.create": (p) => createPane(p),
  "pane.split": (p) => {
    const reference = panelById(p.panelId);
    return createPane({ ...p, referencePanel: reference.id, direction: p.direction ?? "right" });
  },
  "pane.close": (p) => {
    const panel = panelById(p.panelId);
    panel.api.close();
    return { panelId: panel.id, closed: true };
  },
  "pane.focus": (p) => {
    const panel = panelById(p.panelId);
    panel.api.setActive();
    return { panelId: panel.id, active: true };
  },
  "pane.zoom": (p) => {
    const panel = p.panelId ? panelById(p.panelId) : getApi()?.activePanel;
    if (!panel) throw new Error("no active pane");
    if (panel.api.isMaximized()) panel.api.exitMaximized();
    else panel.api.maximize();
    return { panelId: panel.id, maximized: panel.api.isMaximized() };
  },
  "pane.fullscreen": (p) => {
    const api = getApi();
    const panel = p.panelId ? panelById(p.panelId) : api?.activePanel;
    if (!panel) throw new Error("no active pane");
    if (api.hasMaximizedGroup()) api.exitMaximizedGroup();
    else api.maximizeGroup(panel);
    return { panelId: panel.id, fullscreen: api.hasMaximizedGroup() };
  },
  "pane.rename": (p) => {
    const panel = panelById(p.panelId);
    if (typeof p.title !== "string") throw new Error("title must be a string");
    const title = p.title.trim() || panelModeLabel(panel);
    setPanelTitle(panel.id, title, true);
    return paneInfo(panel);
  },
  "pane.cycle": (p) => {
    const delta = Number(p.direction ?? p.delta ?? 1) < 0 ? -1 : 1;
    cycleTab(delta);
    const active = getApi()?.activePanel;
    return active ? paneInfo(active) : null;
  },
  "pane.moveFocus": (p) => {
    const dir = String(p.direction ?? "");
    if (!["left", "right", "up", "down"].includes(dir)) {
      throw new Error("direction must be left|right|up|down");
    }
    const moved = movePaneFocus(dir as GroupNavigationDirection);
    const active = getApi()?.activePanel;
    return { moved, active: active ? paneInfo(active) : null };
  },
  "session.create": (p) => createPane(p),
  "session.list": () => sessionList(),
  "session.close": (p) => {
    const id = Number(p.sessionId ?? p.id);
    if (!Number.isFinite(id)) throw new Error("sessionId must be a number");
    return closeSession(id);
  },
  "agent.list": () => {
    const panes = (getApi()?.panels ?? []).map((panel) => {
      const info = paneInfo(panel);
      return {
        panelId: info.id,
        title: info.title,
        mode: info.mode,
        sessionId: info.sessionId,
        state: info.agentState,
        reason: info.agentReason,
      };
    });
    const parked = awarenessEntries()
      .filter(([key]) => key.startsWith("parked:"))
      .map(([key, aw]) => ({
        key,
        sessionId: Number(key.slice("parked:".length)) || null,
        state: aw.activity,
        reason: aw.reason,
        mode: aw.mode ?? null,
      }));
    return { panes, parked };
  },
  "agent.get": (p) => {
    const panel = p.panelId ? panelById(p.panelId) : getApi()?.activePanel;
    if (!panel) throw new Error("no active pane");
    const info = paneInfo(panel);
    return {
      panelId: info.id,
      title: info.title,
      mode: info.mode,
      state: info.agentState,
      reason: info.agentReason,
    };
  },
  "tasks.list": async (p) => {
    const cwd = typeof p.cwd === "string" && p.cwd ? p.cwd : getWorkspaceCwd();
    if (!cwd) throw new Error("no workspace directory");
    let raw = "";
    try {
      raw = await invoke<string>("file_read", { path: `${cwd}/todo.txt` });
    } catch {
      // No todo.txt yet: an empty list is the correct answer.
    }
    const assignments = taskAssignments();
    return {
      cwd,
      tasks: parseTasks(raw).map((t) => {
        const key = (t.text || t.raw).trim().replace(/\s+/g, " ");
        const assignment = assignments.find((a) => a.key === key);
        const aw = assignment ? awarenessFor(assignment.panelId) : undefined;
        return {
          text: t.text,
          raw: t.raw,
          done: t.done,
          priority: t.priority,
          created: t.created,
          completed: t.completed,
          assignment: assignment
            ? {
                ...assignment,
                state: aw?.activity ?? "unknown",
                reason: aw?.reason ?? null,
              }
            : null,
        };
      }),
    };
  },
  "tasks.dispatch": async (p) => {
    const cwd = typeof p.cwd === "string" && p.cwd ? p.cwd : getWorkspaceCwd();
    if (!cwd) throw new Error("no workspace directory");
    const mode = resolveMode(p.mode);
    if (mode === RAW_MODE) throw new Error("the raw shell cannot receive a task");
    const texts = Array.isArray(p.texts)
      ? p.texts.filter((t): t is string => typeof t === "string")
      : undefined;
    const assignments = await dispatchTasksFromFile(cwd, mode, {
      includeAssigned: p.includeAssigned === true,
      texts,
    });
    return { cwd, mode, dispatched: assignments };
  },
  "workspace.list": () => ({ slot: getCurrentSlot(), slots: getWorkspaceSlots() }),
  "workspace.switch": (p) => {
    const slot = Number(p.slot);
    if (!Number.isInteger(slot) || slot < 1 || slot > 10) {
      throw new Error("slot must be an integer from 1 to 10");
    }
    switchToWorkspace(slot);
    return { slot };
  },
  "workspace.rename": async (p) => {
    const slot = Number(p.slot);
    if (!Number.isInteger(slot) || slot < 1 || slot > 10) {
      throw new Error("slot must be an integer from 1 to 10");
    }
    await renameWorkspace(slot, typeof p.name === "string" ? p.name : "");
    return { slot, name: typeof p.name === "string" ? p.name : "" };
  },
  "broadcast.get": () => ({ enabled: isBroadcasting() }),
  "broadcast.set": (p) => {
    const desired = Boolean(p.enabled);
    if (desired !== isBroadcasting()) toggleBroadcast();
    return { enabled: isBroadcasting() };
  },
  "sidebar.get": () => ({ visible: isRightSidebarVisible() }),
  "sidebar.set": (p) => {
    if (p.visible === false) hideRightSidebar();
    else showRightSidebar();
    return { visible: isRightSidebarVisible() };
  },
  "settings.get": () => getSettings(),
  "settings.patch": async (p) => {
    const patch = p.patch && typeof p.patch === "object" ? p.patch : p;
    return updateSettings(patch as Partial<AppSettings>);
  },
  "settings.set": async (p) => {
    const next = p.settings && typeof p.settings === "object" ? p.settings : p;
    return updateSettings(next as Partial<AppSettings>);
  },
  "settings.reset": () => resetSettings(),
};

async function respond(request: ApiRequest): Promise<void> {
  const handler = handlers[request.action];
  try {
    if (!handler) throw new Error(`unknown UI action '${request.action}'`);
    const data = await handler(request.params ?? {});
    await invoke("api_respond", { id: request.id, ok: true, data: data ?? null });
  } catch (err) {
    await invoke("api_respond", {
      id: request.id,
      ok: false,
      error: err instanceof Error ? err.message : String(err),
    }).catch(() => {});
  }
}

/** Start listening for bridged UI requests. Call once after `setApi()`. */
export function initApiBridge(): void {
  void listen<ApiRequest>("api://request", ({ payload }) => {
    void respond(payload);
  });
}
