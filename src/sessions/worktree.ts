import { invoke } from "@tauri-apps/api/core";

import { agentUsesWorktreeAll, isAgentModeAll } from "../agents";
import type { EnvironmentKind } from "../environments";
import { customs, type Mode } from "../modes";
import { getSettings } from "../settings";
import { getWorkspaceCwd } from "../workspace";

/** Result of the `git_worktree_auto_create` IPC command. */
interface AutoWorktree {
  path: string;
  branch: string;
  repo: string;
}

/** Random-ish codename used to label a fresh opencode session's worktree. */
const ADJECTIVES = [
  "swift",
  "bright",
  "calm",
  "crisp",
  "lucky",
  "mellow",
  "quick",
  "silent",
  "summer",
  "autumn",
  "bold",
  "gentle",
  "golden",
  "quiet",
  "rustic",
  "velvet",
  "amber",
  "azure",
  "cobalt",
  "ember",
] as const;
const NOUNS = [
  "otter",
  "falcon",
  "bison",
  "heron",
  "lynx",
  "newt",
  "oriole",
  "puma",
  "quail",
  "rook",
  "seal",
  "tiger",
  "wren",
  "badger",
  "crane",
  "dove",
  "elk",
  "fox",
  "gecko",
  "hawk",
  "ibis",
  "jaguar",
  "koala",
  "llama",
] as const;

/** A short kebab-case name for a new session's worktree (e.g. "swift-otter"). */
export function generateSessionName(): string {
  const buf = new Uint32Array(2);
  crypto.getRandomValues(buf);
  const a = ADJECTIVES[buf[0] % ADJECTIVES.length];
  const n = NOUNS[buf[1] % NOUNS.length];
  return `${a}-${n}`;
}

/**
 * Resolve the directory an agent session should spawn in. When no cwd is
 * given (a fresh session), a throwaway worktree is auto-created under the
 * configured base dir. Sessions restored from a saved layout with a still-
 * existing cwd reuse it (and are not deleted on close); a stale cwd falls
 * through to a fresh worktree. Falls back to no cwd (launch dir) when the
 * launch directory is not a git repository.
 */
export async function resolveWorktree(
  mode: Mode,
  cwd: string | undefined,
  name: string | undefined,
  environmentKind?: EnvironmentKind,
): Promise<{ cwd?: string; name?: string; created: boolean; repo?: string }> {
  // A remote SSH session cannot mount a local throwaway checkout, so run in
  // the host's configured remote directory instead of creating one here.
  if (environmentKind === "ssh") return { cwd: undefined, created: false };
  if (!isAgentModeAll(mode, customs())) return { cwd, created: false };
  // Agents that opt out of worktrees (the Editor) run in the launch dir:
  // an editor edits real files, and a throwaway checkout would swallow them.
  if (!agentUsesWorktreeAll(mode, customs())) return { cwd, created: false };
  if (cwd) {
    // Restored layout: reuse the saved worktree when it still exists.
    try {
      if (await invoke<boolean>("dir_exists", { path: cwd })) {
        return { cwd, created: false };
      }
    } catch {
      return { cwd, created: false };
    }
    // Fall through: the saved worktree is gone, mint a fresh one.
  }
  const baseDir = getSettings().worktreeBaseDir.trim() || "/tmp";
  const sessionName = name?.trim() || generateSessionName();
  try {
    const created = await invoke<AutoWorktree>("git_worktree_auto_create", {
      name: sessionName,
      baseDir,
      // Create the worktree in the project this window is scoped to, even if
      // a project switch is still settling in the backend.
      ...(getWorkspaceCwd() ? { cwd: getWorkspaceCwd() } : {}),
    });
    return { cwd: created.path, name: sessionName, created: true, repo: created.repo };
  } catch {
    // Not inside a git repo (or git unavailable): run in the launch dir.
    return { cwd: undefined, name: undefined, created: false };
  }
}
