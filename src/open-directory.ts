/**
 * "Open Directory…": pick a folder with the native dialog and re-scope the
 * window to it. Used by the File menu, the Ctrl+Shift+O keybind, the command
 * palette, and the splash's recent-projects list.
 *
 * Opening a directory is the same as launching hiveField from a terminal
 * inside it: the folder becomes the window's project, its saved workspace is
 * restored (or the default agent starts there), and every later pane spawns
 * in that directory with agent sessions getting their own throwaway git
 * worktree in that repository.
 */

import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { RAW_MODE } from "./agents";
import { offerBootstrapIfEmpty } from "./bootstrap";
import { defaultMode } from "./modes";
import { emitPluginEvent } from "./plugins";
import { refreshRightSidebar } from "./right-sidebar";
import { addPanelWithMode, killParkedSession } from "./sessions";
import { bumpPanelCounter, getApi, parkedSessions } from "./state";
import { getWorkspaceCwd, switchProject } from "./workspace";

/**
 * Switch this window to `path` as its project and mark it recent. Split out
 * from the picker so other callers (the splash, a dropped folder) reuse the
 * exact same behavior.
 */
export async function openDirectoryAt(path: string): Promise<void> {
  let cwd: string;
  try {
    // Tell the backend first: pty_spawn, worktree creation, git status, the
    // file explorer and workspace persistence all resolve the window's cwd.
    cwd = await invoke<string>("window_set_cwd", { cwd: path });
  } catch (err) {
    console.error("failed to open directory", err);
    return;
  }

  const sameProject = cwd === getWorkspaceCwd();
  let restored = false;
  if (!sameProject) {
    // Parked sessions belong to the outgoing project; this window is moving
    // on, so stop them (closing its worktrees in their original repo).
    for (const sessionId of [...parkedSessions.keys()]) killParkedSession(sessionId);
    restored = await switchProject(getApi(), cwd);
    // Restored panels carry serialized ids like `panel-1`, so bump the panel
    // counter past them before any new panel is added (avoids duplicate ids).
    if (restored) {
      for (const panel of getApi().panels) {
        const m = /^panel-(\d+)$/.exec(panel.id);
        if (m) bumpPanelCounter(parseInt(m[1], 10));
      }
    }
  }

  // A project with no saved layout starts like a fresh launch: the configured
  // default agent, else a plain shell, in the chosen directory.
  if (!restored) addPanelWithMode(defaultMode() ?? RAW_MODE);

  void invoke("project_touch", { cwd }).catch((err) =>
    console.error("failed to mark project recent", err),
  );
  // Git status/graph and the file explorer now point at another repo.
  refreshRightSidebar();
  emitPluginEvent("workspace:changed", { cwd });
  // A blank folder gets an offer to seed it with agent instructions, a
  // README, a license and a git repository. Non-blocking: the shell is
  // already usable if the user dismisses the dialog.
  void offerBootstrapIfEmpty(cwd);
}

/**
 * Show the native folder picker and open the chosen directory. Cancelling the
 * dialog (or a picker error) is a no-op, so the shortcut never leaves the app
 * in a broken state.
 */
export async function openDirectory(): Promise<void> {
  try {
    const selected = await openDialog({
      directory: true,
      multiple: false,
      title: "Open Directory",
      defaultPath: getWorkspaceCwd(),
    });
    if (typeof selected === "string" && selected) await openDirectoryAt(selected);
  } catch (err) {
    console.error("failed to open directory picker", err);
  }
}
