import { invoke } from "@tauri-apps/api/core";

import { shortLabel } from "../sessions";
import { getApi, parkedSessions } from "../state";

import { sidebarState } from "./state";

/** Cached workspace info shown in the sidebar's Workspace section. */
let launchCwd: string | undefined;
let gitRoot: string | undefined;
let gitBranch: string | undefined;
let gitWorktreeCount = 0;

/** Debounce re-fetching git/workspace info when several sessions change at once. */
let workspaceRefreshTimer: ReturnType<typeof setTimeout> | undefined;
export function scheduleWorkspaceRefresh(): void {
  if (workspaceRefreshTimer !== undefined) clearTimeout(workspaceRefreshTimer);
  workspaceRefreshTimer = setTimeout(() => {
    workspaceRefreshTimer = undefined;
    void refreshWorkspaceInfo();
  }, 250);
}

/**
 * Fetch the launch directory + git worktree info and re-render the Workspace
 * section. Best-effort: on backend errors the section keeps its placeholders.
 */
export async function refreshWorkspaceInfo(): Promise<void> {
  try {
    if (launchCwd === undefined) {
      launchCwd = await invoke<string>("workspace_cwd");
    }
    const info = await invoke<{
      root: string | null;
      worktrees: Array<{ branch: string | null; current: boolean }>;
    }>("git_worktrees");
    gitRoot = info.root ?? undefined;
    gitBranch = info.worktrees.find((w) => w.current)?.branch ?? undefined;
    gitWorktreeCount = info.worktrees.length;
  } catch {
    // Backend unavailable — keep whatever we rendered before.
  }
  renderWorkspaceSection();
}

/** Last rendered Workspace-section state, so debounced refreshes can be no-ops. */
let infoContainer: HTMLElement | null = null;
let infoSignature = "";

/** Re-render the cached workspace info into the sidebar. */
function renderWorkspaceSection(): void {
  const container = sidebarState.workspaceEl;
  if (!container) return;
  const sessionCount = (getApi()?.panels.length ?? 0) + parkedSessions.size;
  const signature = [
    launchCwd ?? "",
    gitRoot ?? "",
    gitBranch ?? "",
    gitWorktreeCount,
    sessionCount,
  ].join("\u0000");
  if (container === infoContainer && signature === infoSignature) return;
  infoContainer = container;
  infoSignature = signature;

  container.replaceChildren();

  const addRow = (label: string, value: string | undefined, title?: string) => {
    const row = document.createElement("div");
    row.className = "workspace-row";
    const lab = document.createElement("span");
    lab.className = "workspace-row-label";
    lab.textContent = label;
    const val = document.createElement("span");
    val.className = "workspace-row-value";
    val.textContent = value ?? "—";
    if (title) val.title = title;
    row.append(lab, val);
    container.appendChild(row);
  };

  addRow("Directory", launchCwd ? shortLabel(launchCwd) : "…", launchCwd);
  // "—" while the fetch is pending or when the launch dir isn't a git repo.
  addRow("Branch", gitRoot === undefined ? undefined : (gitBranch ?? "detached"));
  if (gitRoot !== undefined) addRow("Worktrees", String(gitWorktreeCount));
  addRow("Sessions", String(sessionCount));
}
