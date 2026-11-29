import { getSettings, subscribe } from "../settings";
import { toggleSettings } from "../settings-ui";

import { buildSidebarSources } from "./sources";
import { sidebarState } from "./state";
import { renderWorkspaceStrip } from "./workspaces";

/** Short uppercase section header ("RUNNING", "WORKSPACE"). */
function sidebarSectionTitle(text: string): HTMLElement {
  const t = document.createElement("div");
  t.className = "sidebar-section-title";
  t.textContent = text;
  return t;
}
export function buildSidebar() {
  const sidebar = document.getElementById("sidebar")!;

  // Drag sources live in their own container so the visible-agent setting can
  // rebuild just this section (see buildSidebarSources).
  const sourcesSection = document.createElement("div");
  sourcesSection.className = "sidebar-sources";
  sidebar.appendChild(sourcesSection);
  sidebarState.sourcesEl = sourcesSection;
  buildSidebarSources();

  // Live list of running sessions (rebuilds as panes come and go).
  const runningSection = document.createElement("div");
  runningSection.className = "sidebar-section running";
  runningSection.appendChild(sidebarSectionTitle("Running"));
  const runningList = document.createElement("div");
  runningList.className = "sidebar-running-list";
  runningSection.appendChild(runningList);
  sidebarState.runningEl = runningList;
  sidebar.appendChild(runningSection);

  // Workspace switcher: ten slots, Ctrl+1…Ctrl+0 to jump. Click a row to
  // switch (empty slots start a fresh workspace), double-click to rename.
  const wsStripSection = document.createElement("div");
  wsStripSection.className = "sidebar-section workspaces";
  wsStripSection.appendChild(sidebarSectionTitle("Workspaces"));
  const wsStrip = document.createElement("div");
  wsStrip.className = "sidebar-workspace-strip";
  wsStripSection.appendChild(wsStrip);
  sidebar.appendChild(wsStripSection);
  sidebarState.workspacesEl = wsStrip;
  renderWorkspaceStrip();

  // Workspace info: launch dir, git branch/worktrees, session count.
  const wsSection = document.createElement("div");
  wsSection.className = "sidebar-section workspace";
  wsSection.appendChild(sidebarSectionTitle("Workspace"));
  const wsBody = document.createElement("div");
  wsBody.className = "sidebar-workspace-body";
  wsSection.appendChild(wsBody);
  sidebarState.workspaceEl = wsBody;
  sidebar.appendChild(wsSection);

  // Handy shortcut reminders (live: they follow the configured keybinds).
  const shortcuts = document.createElement("div");
  shortcuts.className = "sidebar-shortcuts";
  const shortcutRows: Array<{ kbd: HTMLElement; label: string }> = [];
  const renderShortcuts = () => {
    const kb = getSettings().keybinds;
    const entries: Array<[string, string]> = [
      [kb.newTab, "new tab"],
      [kb.palette, "palette"],
      [kb.find, "find"],
      [`${kb.workspace1}…${kb.workspace10}`, "workspaces"],
    ];
    entries.forEach(([keys, label], i) => {
      if (!shortcutRows[i]) {
        const row = document.createElement("div");
        const k = document.createElement("kbd");
        k.textContent = keys;
        row.appendChild(k);
        row.appendChild(document.createTextNode(` ${label}`));
        shortcuts.appendChild(row);
        shortcutRows.push({ kbd: k, label });
      } else {
        shortcutRows[i].kbd.textContent = keys;
      }
    });
  };
  renderShortcuts();
  subscribe(() => renderShortcuts());
  sidebar.appendChild(shortcuts);
  const settingsBtn = document.createElement("button");
  settingsBtn.className = "sidebar-settings";
  settingsBtn.type = "button";
  settingsBtn.textContent = "⚙";
  settingsBtn.addEventListener("click", toggleSettings);
  sidebar.appendChild(settingsBtn);
}
