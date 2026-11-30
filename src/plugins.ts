/**
 * Plug-in host: discovery, activation, commands, events and the runtime API
 * exposed to plug-ins.
 *
 * A plug-in is a directory in `<app_config_dir>/plugins/` containing a
 * `plugin.json` manifest and an ES-module entry point (default `index.js`).
 * The host keeps no knowledge of terminals or dockview: the composition root
 * injects a [`PluginHostHooks`] implementation (see `plugin-api.ts`), so this
 * module stays testable and cycle-free.
 *
 * All plug-in code runs inside the app's webview with the same privileges as
 * the app itself. That is intentional (plug-ins need the IPC bridge to drive
 * sessions), and it is why only trusted code belongs in the plug-ins
 * directory — see docs/PLUGINS.md.
 */

import type { PaletteItem } from "./palette";

/** Default entry module when a manifest does not name one. */
export const DEFAULT_PLUGIN_ENTRY = "index.js";

/** A validated `plugin.json` manifest. */
export interface PluginManifest {
  /** Stable id; namespaces commands and events. Falls back to the folder name. */
  id: string;
  /** Human-readable name shown in the palette. */
  name: string;
  version?: string;
  description?: string;
  /** Entry module, relative to the plug-in directory (default `index.js`). */
  main?: string;
  /** `false` disables the plug-in without removing it. */
  enabled?: boolean;
}

/** A plug-in directory as returned by the backend `plugins_list` command. */
export interface PluginDescriptor {
  /** Absolute directory passed back to `plugin_read`. */
  dir: string;
  /** Folder name (used as the fallback id). */
  name: string;
  /** Raw manifest JSON, or null when it could not be read/parsed. */
  manifest?: unknown;
  /** Backend discovery error, when `manifest` is missing. */
  error?: string;
}

/** A live session as seen by a plug-in. */
export interface PluginSessionInfo {
  sessionId: number;
  mode: string;
  cwd?: string;
  title?: string;
  /** Whether this session is in the focused pane. */
  active: boolean;
}

/** A command contributed by a plug-in; it appears in the command palette. */
export interface PluginCommand {
  /** Id unique within the plug-in (the host namespaces it per plug-in). */
  id: string;
  /** Palette label. */
  title: string;
  /** Optional right-aligned palette detail. */
  detail?: string;
  /** Optional leading glyph. */
  icon?: string;
  run: () => void | Promise<void>;
}

/** Payload map for the events a plug-in can subscribe to. */
export interface PluginEvents {
  /** A PTY session was spawned and attached to a pane. */
  "session:spawned": {
    sessionId: number;
    mode: string;
    cwd?: string;
    panelId: string;
    title?: string;
  };
  /** A session's pane closed (the PTY is killed; parked sessions aside). */
  "session:closed": {
    sessionId: number;
    mode: string;
    cwd?: string;
    panelId: string;
    title?: string;
  };
  /** The window switched to another project (`Open Directory…`). */
  "workspace:changed": { cwd: string };
  /** Settings were changed or loaded. */
  "settings:changed": Record<string, never>;
}

export type PluginEventName = keyof PluginEvents;
export type PluginEventHandler<K extends PluginEventName> = (
  payload: PluginEvents[K],
) => void | Promise<void>;

/** The API object handed to a plug-in's `activate(api)`. */
export interface PluginApi {
  readonly id: string;
  readonly name: string;
  readonly version: string;
  /** The window's current project directory (live; may change at runtime). */
  readonly cwd: string | undefined;
  readonly commands: {
    /** Register a palette command. Returns a disposer. */
    register(command: PluginCommand): () => void;
  };
  readonly events: {
    /** Subscribe to a host event. Returns an unsubscribe function. */
    on<K extends PluginEventName>(event: K, handler: PluginEventHandler<K>): () => void;
  };
  readonly sessions: {
    /** Snapshot of the currently open sessions. */
    list(): PluginSessionInfo[];
    /** The session in the focused pane, if any. */
    active(): PluginSessionInfo | undefined;
    /** Write raw bytes to a session's PTY. */
    write(sessionId: number, data: string): void;
    /** Open a new session (tab) with an optional agent mode and directory. */
    open(options?: { mode?: string; cwd?: string }): void;
  };
  /** Show a native desktop notification. */
  notify(title: string, body: string): void;
  /** Namespaced console logging (`[plugin:<id>]`). */
  log(...args: unknown[]): void;
}

/** The module shape a plug-in entry point must export. */
export interface PluginModule {
  activate(api: PluginApi): void | Promise<void>;
  deactivate?(): void | Promise<void>;
}

/** A successfully activated plug-in. */
export interface LoadedPlugin {
  id: string;
  name: string;
  version: string;
  dir: string;
  module: PluginModule;
}

/** A plug-in that could not be loaded, with the reason. */
export interface PluginLoadError {
  id?: string;
  dir?: string;
  message: string;
}

export interface PluginLoadReport {
  loaded: LoadedPlugin[];
  errors: PluginLoadError[];
}

/**
 * App integration points the host calls on a plug-in's behalf. Implemented by
 * `plugin-api.ts` against the live sessions/dockview/settings modules.
 */
export interface PluginHostHooks {
  listSessions(): PluginSessionInfo[];
  activeSession(): PluginSessionInfo | undefined;
  writeSession(sessionId: number, data: string): void;
  openSession(options?: { mode?: string; cwd?: string }): void;
  notify(title: string, body: string): void;
  getCwd(): string | undefined;
}

/** Dependencies for [`loadPlugins`], so tests can run without Tauri/bundler. */
export interface PluginLoadOptions {
  /** Backend discovery (`plugins_list`). */
  listPlugins(): Promise<PluginDescriptor[]>;
  /** Read an entry module (`plugin_read`). */
  readPluginFile(dir: string, file: string): Promise<string>;
  /** Activate a module; overridable in tests. Defaults to a Blob import. */
  importModule?: (source: string, name: string) => Promise<PluginModule>;
  hooks: PluginHostHooks;
  /** Called for every load failure (defaults to `console.warn`). */
  onError?: (error: PluginLoadError) => void;
}

interface RegisteredCommand {
  pluginId: string;
  pluginName: string;
  command: PluginCommand;
}

interface RegisteredListener {
  pluginId: string;
  handler: PluginEventHandler<PluginEventName>;
}

const commands = new Map<string, RegisteredCommand>();
const listeners = new Map<PluginEventName, Set<RegisteredListener>>();
const loadedPlugins = new Map<string, LoadedPlugin>();
const loadErrors: PluginLoadError[] = [];
/** Disposers for every contribution of the current generation. */
let disposers: Array<() => void> = [];

/** Commands contributed by plug-ins, newest registration last. */
export function pluginPaletteItems(): PaletteItem[] {
  return [...commands.entries()].map(([key, entry]) => ({
    id: `plugin:${key}`,
    label: entry.command.title,
    detail: entry.command.detail ?? `plug-in: ${entry.pluginName}`,
    icon: entry.command.icon ?? "🔌",
    group: "Plugins",
    run: () => void runPluginCommand(key),
  }));
}

async function runPluginCommand(key: string): Promise<void> {
  const entry = commands.get(key);
  if (!entry) return;
  try {
    await entry.command.run();
  } catch (err) {
    reportError({
      id: entry.pluginId,
      message: `command "${entry.command.id}" failed: ${messageOf(err)}`,
    });
  }
}

/** Currently active plug-ins (for diagnostics/tests). */
export function loadedPluginList(): LoadedPlugin[] {
  return [...loadedPlugins.values()];
}

/** Errors from the most recent load (for diagnostics/tests). */
export function pluginLoadErrors(): PluginLoadError[] {
  return [...loadErrors];
}

/**
 * Emit a host event to every subscribed plug-in. Handler failures are logged
 * and isolated so one broken plug-in cannot break the app or other plug-ins.
 */
export function emitPluginEvent<K extends PluginEventName>(
  event: K,
  payload: PluginEvents[K],
): void {
  const subscribers = listeners.get(event);
  if (!subscribers) return;
  for (const subscriber of subscribers) {
    try {
      const result = subscriber.handler(payload as PluginEvents[PluginEventName]);
      if (result instanceof Promise) {
        result.catch((err) =>
          reportError({
            id: subscriber.pluginId,
            message: `event "${event}" handler rejected: ${messageOf(err)}`,
          }),
        );
      }
    } catch (err) {
      reportError({
        id: subscriber.pluginId,
        message: `event "${event}" handler failed: ${messageOf(err)}`,
      });
    }
  }
}

function messageOf(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

function reportError(error: PluginLoadError): void {
  loadErrors.push(error);
  console.warn(`[plugins] ${error.id ? `${error.id}: ` : ""}${error.message}`);
}

/**
 * Validate a raw manifest. The id falls back to the folder name; everything
 * else is optional. Throws with a user-readable reason for invalid shapes.
 */
export function normalizeManifest(raw: unknown, folderName: string): PluginManifest {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    throw new Error("plugin.json must be a JSON object");
  }
  const value = raw as Record<string, unknown>;
  const id = typeof value.id === "string" && value.id.trim() !== "" ? value.id.trim() : folderName;
  if (!/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(id)) {
    throw new Error(`invalid plug-in id "${id}" (use letters, digits, ".", "_" or "-")`);
  }
  const name = typeof value.name === "string" && value.name.trim() !== "" ? value.name.trim() : id;
  const main =
    typeof value.main === "string" && value.main.trim() !== ""
      ? value.main.trim()
      : DEFAULT_PLUGIN_ENTRY;
  return {
    id,
    name,
    version: typeof value.version === "string" ? value.version : "0.0.0",
    description: typeof value.description === "string" ? value.description : undefined,
    main,
    enabled: value.enabled !== false,
  };
}

/** Import a plug-in module from source text. Exported for reuse/tests. */
export async function importPluginModule(source: string, name: string): Promise<PluginModule> {
  const blob = new Blob([`${source}\n//# sourceURL=hivefield-plugin://${name}`], {
    type: "text/javascript",
  });
  const url = URL.createObjectURL(blob);
  try {
    // The URL is a runtime Blob, so the bundler must leave this import alone.
    // `script-src blob:` in tauri.conf.json allows the webview to run it.
    return (await import(/* @vite-ignore */ url)) as PluginModule;
  } finally {
    URL.revokeObjectURL(url);
  }
}

function makeApi(
  manifest: PluginManifest,
  hooks: PluginHostHooks,
  track: (dispose: () => void) => void,
): PluginApi {
  return {
    id: manifest.id,
    name: manifest.name,
    version: manifest.version ?? "0.0.0",
    get cwd() {
      return hooks.getCwd();
    },
    commands: {
      register(command) {
        if (!command || typeof command.id !== "string" || command.id.trim() === "") {
          throw new Error("plug-in command requires a non-empty id");
        }
        if (typeof command.title !== "string" || command.title.trim() === "") {
          throw new Error(`plug-in command "${command.id}" requires a title`);
        }
        if (typeof command.run !== "function") {
          throw new Error(`plug-in command "${command.id}" requires a run() function`);
        }
        const key = `${manifest.id}:${command.id}`;
        if (commands.has(key)) {
          throw new Error(`duplicate plug-in command "${key}"`);
        }
        commands.set(key, {
          pluginId: manifest.id,
          pluginName: manifest.name,
          command,
        });
        const remove = () => {
          commands.delete(key);
        };
        track(remove);
        return remove;
      },
    },
    events: {
      on(event, handler) {
        if (typeof handler !== "function") {
          throw new Error(`plug-in event "${String(event)}" requires a handler function`);
        }
        const subscriber: RegisteredListener = {
          pluginId: manifest.id,
          handler: handler as PluginEventHandler<PluginEventName>,
        };
        const set = listeners.get(event) ?? new Set<RegisteredListener>();
        listeners.set(event, set);
        set.add(subscriber);
        const remove = () => {
          const current = listeners.get(event);
          current?.delete(subscriber);
          if (current && current.size === 0) listeners.delete(event);
        };
        track(remove);
        return remove;
      },
    },
    sessions: {
      list: () => hooks.listSessions(),
      active: () => hooks.activeSession(),
      write: (sessionId, data) => hooks.writeSession(sessionId, data),
      open: (options) => hooks.openSession(options),
    },
    notify: (title, body) => hooks.notify(title, body),
    log: (...args) => console.info(`[plugin:${manifest.id}]`, ...args),
  };
}

/**
 * Discover and activate every enabled plug-in. Never throws for individual
 * plug-in failures: they are reported in the returned report (and via
 * `onError`), so the rest of the app and the remaining plug-ins still start.
 */
export async function loadPlugins(options: PluginLoadOptions): Promise<PluginLoadReport> {
  const report: PluginLoadReport = { loaded: [], errors: [] };
  const importModule = options.importModule ?? importPluginModule;
  const onError = options.onError ?? ((error: PluginLoadError) => reportError(error));

  let descriptors: PluginDescriptor[];
  try {
    descriptors = await options.listPlugins();
  } catch (err) {
    const error = { message: `failed to list plug-ins: ${messageOf(err)}` };
    report.errors.push(error);
    onError(error);
    return report;
  }
  if (!Array.isArray(descriptors)) {
    const error = { message: "failed to list plug-ins: backend returned a non-list value" };
    report.errors.push(error);
    onError(error);
    return report;
  }

  for (const descriptor of descriptors) {
    const fail = (message: string, id?: string) => {
      const error: PluginLoadError = { id, dir: descriptor.dir, message };
      report.errors.push(error);
      onError(error);
    };

    if (descriptor.error) {
      fail(descriptor.error);
      continue;
    }
    let manifest: PluginManifest;
    try {
      manifest = normalizeManifest(descriptor.manifest, descriptor.name);
    } catch (err) {
      const raw = descriptor.manifest;
      const rawId =
        raw && typeof raw === "object" && typeof (raw as Record<string, unknown>).id === "string"
          ? ((raw as Record<string, unknown>).id as string)
          : undefined;
      fail(`invalid manifest: ${messageOf(err)}`, rawId);
      continue;
    }
    if (manifest.enabled === false) continue;
    if (loadedPlugins.has(manifest.id)) {
      fail(`duplicate plug-in id "${manifest.id}" (already loaded)`, manifest.id);
      continue;
    }

    let module: PluginModule;
    try {
      const source = await options.readPluginFile(
        descriptor.dir,
        manifest.main ?? DEFAULT_PLUGIN_ENTRY,
      );
      module = await importModule(source, `${manifest.id}/${manifest.main}`);
    } catch (err) {
      fail(`failed to load entry module: ${messageOf(err)}`, manifest.id);
      continue;
    }
    if (!module || typeof module.activate !== "function") {
      fail("entry module must export an activate(api) function", manifest.id);
      continue;
    }

    const contributions: Array<() => void> = [];
    const api = makeApi(manifest, options.hooks, (dispose) => contributions.push(dispose));
    try {
      await module.activate(api);
    } catch (err) {
      for (const dispose of contributions) {
        try {
          dispose();
        } catch {
          // A disposer throwing must not mask the activation error.
        }
      }
      fail(`activate() failed: ${messageOf(err)}`, manifest.id);
      continue;
    }

    const loaded: LoadedPlugin = {
      id: manifest.id,
      name: manifest.name,
      version: manifest.version ?? "0.0.0",
      dir: descriptor.dir,
      module,
    };
    loadedPlugins.set(manifest.id, loaded);
    disposers.push(...contributions);
    report.loaded.push(loaded);
    console.info(`[plugins] activated ${manifest.id} v${loaded.version}`);
  }

  return report;
}

/**
 * Deactivate every plug-in and remove its commands/listeners. Used by the
 * "Reload plug-ins" palette action; the host can then be loaded again.
 */
export async function unloadAllPlugins(): Promise<void> {
  for (const plugin of loadedPlugins.values()) {
    try {
      await plugin.module.deactivate?.();
    } catch (err) {
      console.warn(`[plugins] ${plugin.id}: deactivate() failed: ${messageOf(err)}`);
    }
  }
  for (const dispose of disposers) {
    try {
      dispose();
    } catch {
      // Contributions are best-effort cleanup; keep unloading the rest.
    }
  }
  disposers = [];
  commands.clear();
  listeners.clear();
  loadedPlugins.clear();
  loadErrors.length = 0;
}
