/**
 * Persistent (tmux-backed) sessions: the frontend half of the optional
 * background-session feature.
 *
 * Every terminal panel gets a stable random `sessionKey` that is stored in
 * its serialized dockview params. When persistence is enabled the backend
 * runs the session as a tmux client named `hivefield-<key>`, so the shell and
 * agent survive the window closing or the app crashing. A restored layout
 * passes the same key back to `pty_spawn`, which re-attaches instead of
 * starting a fresh session.
 *
 * The palette can also list tmux sessions that are no longer attached to a
 * pane (crashed before the layout was saved, or closed from another window)
 * and re-attach or kill them here.
 */

import { invoke } from "@tauri-apps/api/core";
import { addPanelWithMode } from "./sessions/actions";
import { getSettings } from "./settings";

/** A hiveField-owned tmux session as reported by the backend. */
export interface PersistentSessionInfo {
  key: string;
  name: string;
  /** Agent mode id recorded on creation (`raw` for a plain shell). */
  mode: string;
  title?: string;
  cwd?: string;
  /** Whether a tmux client (this app or another) is currently attached. */
  attached: boolean;
  /** Creation time, epoch seconds. */
  createdAt: number;
}

/** Whether the user opted into persistent sessions. */
export function persistenceEnabled(): boolean {
  return getSettings().persistentSessions;
}

/**
 * Generate a key for a new panel. UUIDs already satisfy the backend's
 * session-name charset; the fallback covers webviews without `randomUUID`.
 */
export function newSessionKey(): string {
  const uuid = globalThis.crypto?.randomUUID?.();
  if (uuid) return uuid;
  return `s${Date.now().toString(36)}${Math.random().toString(36).slice(2, 10)}`;
}

/** List every live persistent session (attached and detached). */
export async function listPersistentSessions(): Promise<PersistentSessionInfo[]> {
  try {
    return await invoke<PersistentSessionInfo[]>("tmux_sessions");
  } catch {
    return [];
  }
}

/** Sessions that no pane is currently attached to. */
export function detachedSessions(
  sessions: readonly PersistentSessionInfo[],
): PersistentSessionInfo[] {
  return sessions.filter((s) => !s.attached);
}

/** Kill a persistent session and everything running inside it. */
export async function killPersistentSession(key: string): Promise<void> {
  await invoke("tmux_kill", { key }).catch(() => {});
}

/**
 * Open a pane attached to an existing persistent session. The panel carries
 * the session's key, so its terminal component re-attaches to the running
 * tmux session instead of spawning a new shell.
 */
export function reattachPersistentSession(session: PersistentSessionInfo): void {
  addPanelWithMode(session.mode, undefined, session.cwd, session.title, {
    sessionKey: session.key,
  });
}
