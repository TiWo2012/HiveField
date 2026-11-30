/**
 * App settings store: types, defaults, persistence, and change notification.
 *
 * Settings are persisted to the Rust backend (`settings_get` / `settings_set`
 * IPC commands) which stores them in `<app_config_dir>/settings.json`, with a
 * localStorage fallback so the app still works if the backend is unavailable.
 */

import { invoke } from "@tauri-apps/api/core";
import { type AgentProfile, normalizeAgentProfiles } from "./agent-profiles";
import { AGENT_MODES, AGENTS, type CustomAgentDef, RAW_MODE } from "./agents";
import {
  type EnvironmentProfile,
  LOCAL_ENVIRONMENT_ID,
  normalizeAgentEnvironments,
  normalizeEnvironmentProfiles,
} from "./environments";
import { DEFAULT_KEYBINDS, KEYBIND_ACTIONS, type KeybindAction, parseKeybind } from "./keybinds";
import { DEFAULT_THEME_ID, getTheme } from "./themes";
import type { UpdateSource } from "./updater";

export type FontWeightValue = "normal" | "bold";
export type UnicodeVersion = "6" | "11";

/** A prompt snippet: a named chunk of text inserted into the active terminal. */
export interface PromptSnippet {
  name: string;
  content: string;
}

/**
 * Settings captured by an application profile. Everything except the profile
 * list itself and the schema stamp can be bundled, so a profile can switch
 * theme, agent roster, agent profiles, keybinds, notifications, etc. in one
 * action.
 */
export type AppProfileSettings = Partial<
  Omit<AppSettings, "schemaVersion" | "appProfiles" | "activeProfile">
>;

/**
 * A named bundle of settings (Settings → Profiles). Applying one patches the
 * current settings with the bundle; the rest are left untouched.
 */
export interface AppProfile {
  /** Stable id, minted from the name. */
  id: string;
  /** Human-readable profile name. */
  name: string;
  /** Settings to apply. */
  settings: AppProfileSettings;
}

/**
 * Version of the settings document shape (persisted as `schemaVersion`).
 * Bump on any incompatible change and add a migration step on the Rust side
 * (src-tauri/src/settings.rs `migrate`). The backend refuses to overwrite a
 * document written by a newer app, so a downgrade never corrupts settings.
 */
export const SETTINGS_SCHEMA_VERSION = 1;

/** Built-in prompt snippets offered out of the box (editable in Settings). */
export const DEFAULT_PROMPT_SNIPPETS: PromptSnippet[] = [
  {
    name: "Explain this code",
    content:
      "Explain what this code does, section by section, and call out anything surprising, fragile, or hard to follow.",
  },
  {
    name: "Review my changes",
    content:
      "Review the current changes. Point out bugs, style issues, and missing edge cases, ordered by severity.",
  },
  {
    name: "Write tests",
    content:
      "Write tests for this code covering the main happy paths and the edge cases. Run them and fix any failures.",
  },
  {
    name: "Fix failing tests",
    content:
      "Run the test suite, diagnose the failures, fix the underlying bugs, and re-run until everything is green.",
  },
  {
    name: "Debug this problem",
    content:
      "I'm hitting a problem here. Diagnose the most likely cause, then fix it and verify the fix actually works.",
  },
  {
    name: "Summarize recent changes",
    content:
      "Summarize the recent git history and the current state of the working tree in a few bullet points.",
  },
];

export interface AppSettings {
  /**
   * Version of the persisted settings document (see SETTINGS_SCHEMA_VERSION).
   * Kept as the document's own version, so a newer doc loaded by an older app
   * is never silently downgraded.
   */
  schemaVersion: number;
  fontFamily: string;
  fontSize: number;
  lineHeight: number;
  letterSpacing: number;
  fontWeight: FontWeightValue;
  fontWeightBold: FontWeightValue;
  unicodeVersion: UnicodeVersion;
  minimumContrastRatio: number;
  cursorBlink: boolean;
  fontLigatures: boolean;
  /** Terminal + UI color theme id (see themes.ts). */
  theme: string;
  /** Terminal background opacity: 1 = opaque, < 1 = translucent. */
  backgroundOpacity: number;
  /**
  /**
   * Accessibility: disable non-essential UI animations and transitions. The
   * OS "reduce motion" preference is always honored on top of this.
   */
  reduceMotion: boolean;
  /** Accessibility: always draw a strong focus ring, even for pointer focus. */
  alwaysShowFocus: boolean;
  /** Accessibility: force opaque backgrounds regardless of backgroundOpacity. */
  reduceTransparency: boolean;
  /**
   * Show the special-keys bar (Esc, Tab, Ctrl+C, arrows, …) above the status
   * bar. Off frees ~28px of vertical space for terminals.
   */
  specialKeysBar: boolean;
  /**
   * Run sessions inside tmux so shells and agents keep running when the
   * window closes or the app crashes, and are re-attached on the next launch
   * by session key. Requires tmux; without it sessions fall back to normal
   * PTYs that die with the app.
   */
  persistentSessions: boolean;
  /**
   * Which release stream to update from: `stable` tracks releases built from
   * master, `dev` tracks prereleases built from the dev branch.
   */
  updateSource: UpdateSource;
  /** Base directory for auto-created worktree sessions (default /tmp). */
  worktreeBaseDir: string;
  /** Show a native desktop notification when an agent session finishes. */
  desktopNotifications: boolean;
  /** Play an audible bell tone when a terminal receives the BEL character. */
  terminalBellSound: boolean;
  /** Selecting text copies it to the clipboard automatically (X11-style). */
  copyOnSelect: boolean;
  /** Middle mouse button pastes the clipboard into the terminal. */
  pasteWithMiddleClick: boolean;
  /**
   * Show a system notification when a terminal rings while its session is
   * not the one the user is looking at.
   */
  terminalBellNotify: boolean;
  /** Master switch for ntfy push notifications. */
  ntfyEnabled: boolean;
  /** ntfy server base URL (https://ntfy.sh or a self-hosted instance). */
  ntfyServer: string;
  /** ntfy topic to publish agent-done notifications to. */
  ntfyTopic: string;
  /** Optional ntfy access token (sent as Authorization: Bearer; stored unencrypted). */
  ntfyToken: string;
  /**
   * Agent mode ids offered as new-session sources (sidebar / context menu /
   * palette). Empty array hides every agent (the raw shell is always shown).
   * Covers built-in ids and custom-agent ids.
   */
  visibleAgents: string[];
  /**
   * The session that auto-opens on a fresh start (splash Skip / Continue with
   * no saved layout, "New agent tab", opening a recent project). A built-in
   * or custom agent id, `RAW_MODE` for a plain shell, or an empty string to
   * open nothing (an empty workspace — sessions are started from the sidebar
   * or palette instead).
   */
  defaultMode: string;
  /**
   * User-defined agents (Settings → Agents → Custom agents), merged with the
   * built-in registry at runtime. Each has its own command line, so agents
   * with custom flags/args are supported (e.g. `opencode --model gpt-5`).
   */
  customAgents: CustomAgentDef[];
  /**
   * Per-agent overrides keyed by mode id: command line, extra arguments,
   * worktree policy, and a startup prompt. The registry stays the default;
   * a profile only changes what it names.
   */
  agentProfiles: Record<string, AgentProfile>;
  /**
   * Named bundles of settings that can be applied in one click
   * (Settings → Profiles), e.g. "review", "docs", "prototype".
   */
  appProfiles: AppProfile[];
  /** Id of the last applied app profile, or "" for none. */
  activeProfile: string;
  /**
   * Saved Docker / SSH execution environments (Settings → Environments).
   * Sessions run locally unless routed here by `defaultEnvironment` or a
   * per-agent override in `agentEnvironments`.
   */
  environmentProfiles: EnvironmentProfile[];
  /** Environment id used by sessions with no per-agent override. */
  defaultEnvironment: string;
  /** Per-agent environment override: agent id -> environment profile id. */
  agentEnvironments: Record<string, string>;
  /**
   * Keyboard shortcuts, keyed by action id (see keybinds.ts). An empty string
   * means the action is unbound. Missing/invalid entries fall back to the
   * action's default.
   */
  keybinds: Record<KeybindAction, string>;
  /** Prompt snippets offered via Ctrl+Shift+P → "Insert prompt…". */
  promptSnippets: PromptSnippet[];
  /**
   * Enable the local-only HTTP control API (127.0.0.1). Requires a restart to
   * take effect because the listener is started during app boot.
   */
  apiEnabled: boolean;
  /** Loopback port for the control API (default 4777). Restart to apply. */
  apiPort: number;
}

export const DEFAULT_SETTINGS: AppSettings = {
  schemaVersion: SETTINGS_SCHEMA_VERSION,
  fontFamily: "Maple Mono",
  fontSize: 14,
  lineHeight: 1,
  letterSpacing: 0,
  fontWeight: "normal",
  fontWeightBold: "bold",
  unicodeVersion: "11",
  minimumContrastRatio: 1,
  cursorBlink: true,
  fontLigatures: true,
  theme: DEFAULT_THEME_ID,
  backgroundOpacity: 1,
  reduceMotion: false,
  alwaysShowFocus: false,
  reduceTransparency: false,
  specialKeysBar: true,
  persistentSessions: false,
  updateSource: "stable",
  worktreeBaseDir: "/tmp",
  desktopNotifications: true,
  terminalBellSound: true,
  copyOnSelect: true,
  pasteWithMiddleClick: true,
  terminalBellNotify: true,
  ntfyEnabled: false,
  ntfyServer: "https://ntfy.sh",
  ntfyTopic: "",
  ntfyToken: "",
  visibleAgents: AGENTS.map((a) => a.id),
  // Matches the historical DEFAULT_MODE (the first built-in agent), so
  // existing behavior is preserved until the user picks something else.
  defaultMode: AGENTS[0].id,
  customAgents: [],
  agentProfiles: {},
  appProfiles: [],
  activeProfile: "",
  environmentProfiles: [],
  defaultEnvironment: LOCAL_ENVIRONMENT_ID,
  agentEnvironments: {},
  keybinds: { ...DEFAULT_KEYBINDS },
  promptSnippets: DEFAULT_PROMPT_SNIPPETS,
  apiEnabled: true,
  apiPort: 4777,
};

/**
 * Bounds for numeric settings, shared by validation (normalize) and every
 * UI control that clamps input (settings page number fields, zoomBy).
 */
export const FONT_SIZE_MIN = 6;
export const FONT_SIZE_MAX = 48;
export const LINE_HEIGHT_MIN = 0.5;
export const LINE_HEIGHT_MAX = 3;
export const LETTER_SPACING_MIN = -2;
export const LETTER_SPACING_MAX = 8;
export const CONTRAST_RATIO_MIN = 1;
export const CONTRAST_RATIO_MAX = 21;
export const OPACITY_MIN = 0.25;
export const OPACITY_MAX = 1;

const STORAGE_KEY = "hivefield.settings";

let current: AppSettings = { ...DEFAULT_SETTINGS };
const listeners = new Set<(settings: AppSettings) => void>();

/**
 * The most recent error from the backend `settings_set` write, or undefined
 * when the last write succeeded (or none was attempted). The frontend applies
 * and localStorage-caches every change regardless, so a failing backend write
 * would silently leave the disk copy stale — this state exposes that so the
 * UI can tell the user instead of letting frontend and disk diverge.
 */
let lastPersistError: string | undefined;
const persistErrorListeners = new Set<(err: string | undefined) => void>();

export function getPersistError(): string | undefined {
  return lastPersistError;
}

/** Subscribe to backend-persistence failures (Settings UI shows a status row). */
export function subscribePersistError(listener: (err: string | undefined) => void): () => void {
  persistErrorListeners.add(listener);
  listener(lastPersistError);
  return () => persistErrorListeners.delete(listener);
}

function setPersistError(err: string | undefined): void {
  if (err === lastPersistError) return;
  lastPersistError = err;
  for (const l of persistErrorListeners) l(err);
}

export function getSettings(): AppSettings {
  return current;
}

export function subscribe(listener: (settings: AppSettings) => void): () => void {
  listeners.add(listener);
  listener(current);
  return () => listeners.delete(listener);
}

function normalize(value: unknown): AppSettings {
  if (!value || typeof value !== "object") return { ...DEFAULT_SETTINGS };
  const v = value as Record<string, unknown>;
  const pickStr = (key: string, fallback: string): string =>
    typeof v[key] === "string" && (v[key] as string).trim() !== "" ? (v[key] as string) : fallback;
  const pickNum = (key: string, fallback: number): number =>
    typeof v[key] === "number" && Number.isFinite(v[key] as number) ? (v[key] as number) : fallback;
  const pickBool = (key: string, fallback: boolean): boolean =>
    typeof v[key] === "boolean" ? (v[key] as boolean) : fallback;
  /**
   * Parse user-defined agents from stored settings. Invalid entries (empty
   * id/label/command, or a mode id colliding with a built-in) are dropped.
   * Used both for the `customAgents` setting itself and to know which custom
   * ids are valid when filtering `visibleAgents`.
   */
  const pickCustomAgents = (value: unknown): CustomAgentDef[] => {
    if (!Array.isArray(value)) return [];
    const out: CustomAgentDef[] = [];
    const taken = new Set<string>([...AGENT_MODES, RAW_MODE]);
    for (const item of value) {
      if (!item || typeof item !== "object") continue;
      const o = item as Record<string, unknown>;
      const id = typeof o.id === "string" ? o.id.trim() : "";
      const label = typeof o.label === "string" ? o.label.trim() : "";
      const command = typeof o.command === "string" ? o.command.trim() : "";
      if (!id || !label || !command || taken.has(id)) continue;
      taken.add(id);
      out.push({
        id,
        label,
        command,
        icon: typeof o.icon === "string" && o.icon.trim() !== "" ? o.icon.trim() : "✦",
      });
    }
    return out;
  };
  const pickAgents = (
    key: string,
    fallback: string[],
    customAgents: CustomAgentDef[],
  ): string[] => {
    // Missing key (older settings files) → fall back to "all agents". An
    // explicit array is kept as-is (even empty = hide every agent), only
    // dropping ids that are no longer in the registry.
    if (!Array.isArray(v[key])) return fallback;
    const known = new Set<string>([...AGENT_MODES, ...customAgents.map((a) => a.id)]);
    return (v[key] as unknown[]).filter((x): x is string => typeof x === "string" && known.has(x));
  };
  const pickKeybinds = (value: unknown): Record<KeybindAction, string> => {
    const out: Record<KeybindAction, string> = { ...DEFAULT_KEYBINDS };
    if (value && typeof value === "object") {
      const src = value as Record<string, unknown>;
      for (const def of KEYBIND_ACTIONS) {
        const raw = src[def.id];
        if (typeof raw !== "string") continue;
        const trimmed = raw.trim();
        // Empty string is a valid "unbound" value; anything else must parse.
        if (trimmed === "") out[def.id] = "";
        else if (parseKeybind(trimmed)) out[def.id] = trimmed;
      }
    }
    return out;
  };

  const pickSnippets = (key: string, fallback: PromptSnippet[]): PromptSnippet[] => {
    // Missing key (older settings files) → default snippets. Explicit arrays
    // are kept as-is (even empty = no snippets offered), preserving each
    // entry's name/content verbatim (a blank name shows as "(unnamed)").
    if (!Array.isArray(v[key])) return fallback;
    const out: PromptSnippet[] = [];
    for (const item of v[key] as unknown[]) {
      if (typeof item !== "object" || item === null) continue;
      const o = item as Record<string, unknown>;
      const name = typeof o.name === "string" ? o.name : "";
      const content = typeof o.content === "string" ? o.content : "";
      out.push({ name, content });
    }
    return out;
  };

  const customAgents = pickCustomAgents(v.customAgents);
  const environmentProfiles = normalizeEnvironmentProfiles(v.environmentProfiles);
  // A stored default environment that no longer exists (profile deleted or
  // renamed) falls back to local instead of pointing a session at nothing.
  const defaultEnvironment =
    typeof v.defaultEnvironment === "string" &&
    (v.defaultEnvironment === LOCAL_ENVIRONMENT_ID ||
      environmentProfiles.some((p) => p.id === v.defaultEnvironment))
      ? v.defaultEnvironment
      : LOCAL_ENVIRONMENT_ID;
  const agentEnvironments = normalizeAgentEnvironments(v.agentEnvironments, environmentProfiles);
  // The "all agents" fallback for older settings files must include custom
  // agents, otherwise they would be hidden until the user re-checks them.
  const allDefaultVisible = [...DEFAULT_SETTINGS.visibleAgents, ...customAgents.map((a) => a.id)];
  // Profiles apply to built-in and custom agents alike. Raw/todotxt are not
  // command-running agents, so they are not profile targets.
  const profileIds = new Set<string>([
    ...AGENT_MODES.filter((id) => id !== "todotxt"),
    ...customAgents.map((a) => a.id),
  ]);
  const agentProfiles = normalizeAgentProfiles(v.agentProfiles, profileIds);
  /**
   * App profiles bundle a subset of settings. Only entries with an id and a
   * name survive; the nested bundle must not contain profile/schema metadata
   * (that would recurse or let a profile rewrite the profile list).
   */
  const pickAppProfiles = (value: unknown): AppProfile[] => {
    if (!Array.isArray(value)) return [];
    const out: AppProfile[] = [];
    const taken = new Set<string>();
    for (const item of value) {
      if (!item || typeof item !== "object") continue;
      const o = item as Record<string, unknown>;
      const id = typeof o.id === "string" ? o.id.trim() : "";
      const name = typeof o.name === "string" ? o.name.trim() : "";
      if (!id || !name || taken.has(id)) continue;
      taken.add(id);
      const rawSettings =
        o.settings && typeof o.settings === "object" && !Array.isArray(o.settings)
          ? (o.settings as Record<string, unknown>)
          : {};
      const { schemaVersion: _v, appProfiles: _p, activeProfile: _a, ...settings } = rawSettings;
      out.push({ id, name, settings: settings as AppProfileSettings });
    }
    return out;
  };
  const appProfiles = pickAppProfiles(v.appProfiles);
  const activeProfile =
    typeof v.activeProfile === "string" && appProfiles.some((p) => p.id === v.activeProfile)
      ? (v.activeProfile as string)
      : "";
  // The default session mode must be a known mode id (built-in or custom
  // agent, or the raw shell) or the empty string ("nothing"). A stale id
  // whose agent was removed falls back to the first built-in agent.
  const defaultKnown = new Set([...AGENT_MODES, RAW_MODE, ...customAgents.map((a) => a.id)]);
  const defaultMode =
    typeof v.defaultMode === "string" && (v.defaultMode === "" || defaultKnown.has(v.defaultMode))
      ? v.defaultMode
      : DEFAULT_SETTINGS.defaultMode;

  // The document's own schema version: keep what the file says (a newer
  // version means an older app loaded a newer document — it must not stamp
  // the file as its own older version, or the backend's downgrade guard
  // would not fire).
  const schemaVersion =
    typeof v.schemaVersion === "number" && Number.isFinite(v.schemaVersion) && v.schemaVersion >= 1
      ? Math.floor(v.schemaVersion)
      : SETTINGS_SCHEMA_VERSION;

  const known: AppSettings = {
    schemaVersion,
    fontFamily: pickStr("fontFamily", DEFAULT_SETTINGS.fontFamily),
    fontSize: Math.max(
      FONT_SIZE_MIN,
      Math.min(FONT_SIZE_MAX, pickNum("fontSize", DEFAULT_SETTINGS.fontSize)),
    ),
    lineHeight: Math.max(
      LINE_HEIGHT_MIN,
      Math.min(LINE_HEIGHT_MAX, pickNum("lineHeight", DEFAULT_SETTINGS.lineHeight)),
    ),
    letterSpacing: Math.max(
      LETTER_SPACING_MIN,
      Math.min(LETTER_SPACING_MAX, pickNum("letterSpacing", DEFAULT_SETTINGS.letterSpacing)),
    ),
    fontWeight: v.fontWeight === "bold" ? "bold" : "normal",
    fontWeightBold: v.fontWeightBold === "bold" ? "bold" : "normal",
    unicodeVersion: v.unicodeVersion === "6" ? "6" : "11",
    minimumContrastRatio: Math.max(
      CONTRAST_RATIO_MIN,
      Math.min(
        CONTRAST_RATIO_MAX,
        pickNum("minimumContrastRatio", DEFAULT_SETTINGS.minimumContrastRatio),
      ),
    ),
    cursorBlink: pickBool("cursorBlink", DEFAULT_SETTINGS.cursorBlink),
    fontLigatures: pickBool("fontLigatures", DEFAULT_SETTINGS.fontLigatures),
    theme: getTheme(typeof v.theme === "string" ? (v.theme as string) : undefined).id,
    backgroundOpacity: Math.max(
      OPACITY_MIN,
      Math.min(OPACITY_MAX, pickNum("backgroundOpacity", DEFAULT_SETTINGS.backgroundOpacity)),
    ),
    reduceMotion: pickBool("reduceMotion", DEFAULT_SETTINGS.reduceMotion),
    alwaysShowFocus: pickBool("alwaysShowFocus", DEFAULT_SETTINGS.alwaysShowFocus),
    reduceTransparency: pickBool("reduceTransparency", DEFAULT_SETTINGS.reduceTransparency),
    specialKeysBar: pickBool("specialKeysBar", DEFAULT_SETTINGS.specialKeysBar),
    persistentSessions: pickBool("persistentSessions", DEFAULT_SETTINGS.persistentSessions),
    updateSource: v.updateSource === "dev" ? "dev" : "stable",
    worktreeBaseDir: pickStr("worktreeBaseDir", DEFAULT_SETTINGS.worktreeBaseDir),
    desktopNotifications: pickBool("desktopNotifications", DEFAULT_SETTINGS.desktopNotifications),
    terminalBellSound: pickBool("terminalBellSound", DEFAULT_SETTINGS.terminalBellSound),
    copyOnSelect: pickBool("copyOnSelect", DEFAULT_SETTINGS.copyOnSelect),
    pasteWithMiddleClick: pickBool("pasteWithMiddleClick", DEFAULT_SETTINGS.pasteWithMiddleClick),
    terminalBellNotify: pickBool("terminalBellNotify", DEFAULT_SETTINGS.terminalBellNotify),
    ntfyEnabled: pickBool("ntfyEnabled", DEFAULT_SETTINGS.ntfyEnabled),
    ntfyServer: pickStr("ntfyServer", DEFAULT_SETTINGS.ntfyServer),
    ntfyTopic: pickStr("ntfyTopic", DEFAULT_SETTINGS.ntfyTopic),
    ntfyToken: pickStr("ntfyToken", DEFAULT_SETTINGS.ntfyToken),
    visibleAgents: pickAgents("visibleAgents", allDefaultVisible, customAgents),
    defaultMode,
    customAgents,
    agentProfiles,
    appProfiles,
    activeProfile,
    environmentProfiles,
    defaultEnvironment,
    agentEnvironments,
    keybinds: pickKeybinds(v.keybinds),
    promptSnippets: pickSnippets("promptSnippets", DEFAULT_SETTINGS.promptSnippets),
    apiEnabled: pickBool("apiEnabled", DEFAULT_SETTINGS.apiEnabled),
    apiPort: Math.max(
      1024,
      Math.min(65535, Math.floor(pickNum("apiPort", DEFAULT_SETTINGS.apiPort))),
    ),
  };
  // Preserve unknown keys from the stored document so fields written by a
  // *newer* app survive a round-trip through this version (the backend stores
  // the document verbatim; dropping unknowns would corrupt newer settings).
  return { ...v, ...known } as AppSettings;
}

function fromLocalStorage(): AppSettings {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    return raw ? normalize(JSON.parse(raw)) : { ...DEFAULT_SETTINGS };
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

/**
 * Load settings from the backend (falling back to localStorage), notify
 * listeners, and return the merged result. Await this once at startup.
 */
export async function loadSettings(): Promise<AppSettings> {
  let merged: AppSettings;
  try {
    const stored = (await invoke<unknown>("settings_get")) ?? {};
    merged = normalize(stored);
  } catch {
    merged = fromLocalStorage();
  }
  current = merged;
  for (const listener of listeners) listener(current);
  return current;
}

/**
 * Apply new settings: update the in-memory value, notify listeners, persist to
 * localStorage (cache) and the backend (source of truth).
 */
export async function updateSettings(patch: Partial<AppSettings>): Promise<AppSettings> {
  const next: AppSettings = normalize({ ...current, ...patch });
  current = next;
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // ignore quota/availability errors
  }
  for (const listener of listeners) listener(next);
  try {
    await invoke("settings_set", { settings: next });
    setPersistError(undefined);
  } catch (err) {
    // The in-memory and localStorage copies stay in sync, but the backend's
    // on-disk settings.json is now stale. Surface the failure instead of
    // swallowing it: a silent diverge is exactly the bug this guard exists for.
    setPersistError(String(err));
    console.error("failed to persist settings to disk", err);
  }
  return next;
}

export function resetSettings(): Promise<AppSettings> {
  return updateSettings({ ...DEFAULT_SETTINGS });
}

/* ---------------------------------------------------------------------------
 * Application profiles (named settings bundles).
 * ------------------------------------------------------------------------- */

/** Mint a stable id for a new app profile from its name. */
export function makeAppProfileId(name: string, existing: readonly AppProfile[]): string {
  const slug =
    name
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "") || "profile";
  const taken = new Set(existing.map((p) => p.id));
  let id = slug;
  let n = 2;
  while (taken.has(id)) id = `${slug}-${n++}`;
  return id;
}

/** The current settings as a profile bundle (metadata stripped). */
export function snapshotAppProfileSettings(): AppProfileSettings {
  const { schemaVersion: _v, appProfiles: _p, activeProfile: _a, ...rest } = current;
  return rest;
}

/**
 * Save the current settings as a named app profile. Saving an existing name
 * updates that profile in place; otherwise a new profile is appended.
 */
export async function saveAppProfile(name: string): Promise<AppProfile | undefined> {
  const trimmed = name.trim();
  if (!trimmed) return undefined;
  const existing = current.appProfiles;
  const byName = existing.find((p) => p.name.toLowerCase() === trimmed.toLowerCase());
  const profile: AppProfile = byName
    ? { ...byName, name: trimmed, settings: snapshotAppProfileSettings() }
    : {
        id: makeAppProfileId(trimmed, existing),
        name: trimmed,
        settings: snapshotAppProfileSettings(),
      };
  const appProfiles = byName
    ? existing.map((p) => (p.id === byName.id ? profile : p))
    : [...existing, profile];
  await updateSettings({ appProfiles, activeProfile: profile.id });
  return profile;
}

/** Apply an app profile: patch settings with its bundle and mark it active. */
export async function applyAppProfile(id: string): Promise<AppSettings> {
  const profile = current.appProfiles.find((p) => p.id === id);
  if (!profile) return current;
  return updateSettings({ ...profile.settings, activeProfile: profile.id });
}

/** Delete an app profile (its settings stay as they currently are). */
export async function deleteAppProfile(id: string): Promise<AppSettings> {
  return updateSettings({
    appProfiles: current.appProfiles.filter((p) => p.id !== id),
    activeProfile: current.activeProfile === id ? "" : current.activeProfile,
  });
}
