/**
 * Live wiring for the plug-in host: binds the generic API in `plugins.ts` to
 * the app's sessions, workspace, notifications and settings.
 *
 * Kept separate from `plugins.ts` so the host itself has no dependency on
 * dockview/terminals and can be tested in isolation. Import this module from
 * the composition root (`main.ts`) only.
 */

import { invoke } from "@tauri-apps/api/core";

import { RAW_MODE } from "./agents";
import {
  emitPluginEvent,
  pluginPaletteItems as hostPaletteItems,
  loadPlugins,
  type PluginDescriptor,
  type PluginHostHooks,
  type PluginLoadReport,
  type PluginSessionInfo,
  unloadAllPlugins,
} from "./plugins";
import { addPanelWithMode } from "./sessions";
import { subscribe } from "./settings";
import { getApi, isPanelActive, panelStatus, panelToSession, sessions } from "./state";
import { getWorkspaceCwd } from "./workspace";

function sessionInfo(id: number): PluginSessionInfo | undefined {
  const entry = sessions.get(id);
  if (!entry) return undefined;
  const panel = entry.panel;
  return {
    sessionId: id,
    mode: entry.mode,
    cwd: entry.cwd,
    title: panel ? (panelStatus.get(panel.id)?.baseTitle ?? panel.title) : undefined,
    active: panel ? isPanelActive(panel.id) : false,
  };
}

const hooks: PluginHostHooks = {
  listSessions() {
    const list: PluginSessionInfo[] = [];
    for (const id of sessions.keys()) {
      const info = sessionInfo(id);
      if (info) list.push(info);
    }
    return list;
  },
  activeSession() {
    const panel = getApi().activePanel;
    if (!panel) return undefined;
    const id = panelToSession.get(panel.id);
    return id === undefined ? undefined : sessionInfo(id);
  },
  writeSession(sessionId, data) {
    invoke("pty_write", { sessionId, data }).catch((err) =>
      console.error(`[plugins] failed to write to session ${sessionId}`, err),
    );
  },
  openSession(options) {
    addPanelWithMode(options?.mode?.trim() || RAW_MODE, undefined, options?.cwd);
  },
  notify(title, body) {
    invoke("notify_desktop", { title, body }).catch((err) =>
      console.error("[plugins] failed to show notification", err),
    );
  },
  getCwd() {
    return getWorkspaceCwd();
  },
};

let initialised: Promise<PluginLoadReport> | null = null;
let settingsHooked = false;

async function discover(): Promise<PluginDescriptor[]> {
  return invoke<PluginDescriptor[]>("plugins_list");
}

async function read(dir: string, file: string): Promise<string> {
  return invoke<string>("plugin_read", { dir, file });
}

/**
 * Load every plug-in once. Safe to call repeatedly: the first call performs
 * the load, later calls return the same report. Failures never reject.
 */
export function initPlugins(): Promise<PluginLoadReport> {
  if (!initialised) {
    initialised = (async () => {
      const report = await loadPlugins({
        listPlugins: discover,
        readPluginFile: read,
        hooks,
      });
      if (!settingsHooked) {
        settingsHooked = true;
        // Emitted for loaded plug-ins on every settings change; the initial
        // synchronous call happens before any plug-in can subscribe.
        subscribe(() => emitPluginEvent("settings:changed", {}));
      }
      return report;
    })().catch((err) => {
      console.error("[plugins] failed to initialise the plug-in host", err);
      return { loaded: [], errors: [{ message: String(err) }] };
    });
  }
  return initialised;
}

/** Tear down every plug-in and load the directory again (palette action). */
export async function reloadPlugins(): Promise<PluginLoadReport> {
  await unloadAllPlugins();
  initialised = null;
  return initPlugins();
}

/** Commands contributed by plug-ins, ready for the command palette. */
export const pluginPaletteItems = hostPaletteItems;

/** Where the backend looks for plug-ins (created on demand). */
export async function pluginsDirectory(): Promise<string> {
  return invoke<string>("plugins_dir");
}
