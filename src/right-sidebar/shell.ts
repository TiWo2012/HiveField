import { invoke } from "@tauri-apps/api/core";

import { el } from "./dom";
import { refreshFileTree, renderFileTree } from "./files";
import { commitChanges, createBranch, refreshGitSidebar, runAction } from "./git";
import { GIT_POLL_MS, rs } from "./state";
import type { TabId } from "./types";

function tabButton(id: TabId, label: string): HTMLButtonElement {
  const button = el("button", "rs-tab", label);
  button.type = "button";
  button.dataset.tab = id;
  button.addEventListener("click", () => selectTab(id));
  return button;
}

function selectTab(id: TabId): void {
  rs.activeTab = id;
  rs.rootEl?.querySelectorAll<HTMLElement>(".rs-tab").forEach((tab) => {
    tab.classList.toggle("active", tab.dataset.tab === id);
  });
  if (rs.gitPaneEl) rs.gitPaneEl.hidden = id !== "git";
  if (rs.filesPaneEl) rs.filesPaneEl.hidden = id !== "files";
  if (id === "git") void refreshGitSidebar();
  else void refreshFileTree();
}

function buildShell(): void {
  const aside = document.getElementById("right-sidebar");
  if (!aside) return;
  rs.rootEl = aside;
  aside.replaceChildren();

  const tabs = el("div", "rs-tabs");
  tabs.append(tabButton("git", "Git"), tabButton("files", "Files"));
  const spacer = el("span", "rs-tabs-spacer");
  const collapse = el("button", "rs-icon-button", "»");
  collapse.type = "button";
  collapse.title = "Hide right sidebar";
  collapse.setAttribute("aria-label", "Hide right sidebar");
  collapse.addEventListener("click", toggleRightSidebar);
  rs.collapseEl = collapse;
  tabs.append(spacer, collapse);

  rs.messageEl = el("div", "rs-message");
  rs.messageEl.hidden = true;

  rs.gitPaneEl = el("section", "rs-pane rs-git-pane");
  rs.filesPaneEl = el("section", "rs-pane rs-files-pane");
  rs.filesPaneEl.hidden = true;

  const body = el("div", "rs-body");
  body.append(rs.gitPaneEl, rs.filesPaneEl);
  aside.append(tabs, rs.messageEl, body);

  buildGitPane(rs.gitPaneEl);
  buildFilesPane(rs.filesPaneEl);
  selectTab("git");
}

function buildGitPane(pane: HTMLElement): void {
  rs.branchEl = el("div", "rs-git-head");
  pane.appendChild(rs.branchEl);

  rs.actionsEl = el("div", "rs-git-actions");
  const makeButton = (label: string, title: string, fn: () => void): HTMLButtonElement => {
    const button = el("button", "rs-button", label);
    button.type = "button";
    button.title = title;
    button.addEventListener("click", fn);
    return button;
  };
  rs.actionsEl.append(
    makeButton("Fetch", "git fetch --all --prune", () => {
      void runAction("Fetching…", () => invoke<string>("git_remote", { action: "fetch" }));
    }),
    makeButton("Pull", "git pull --ff-only", () => {
      void runAction("Pulling…", () => invoke<string>("git_remote", { action: "pull" }));
    }),
    makeButton("Push", "git push (sets upstream on first push)", () => {
      void runAction("Pushing…", () => invoke<string>("git_remote", { action: "push" }));
    }),
    makeButton("+ Branch", "Create and check out a new branch", () => {
      void createBranch();
    }),
  );
  pane.appendChild(rs.actionsEl);

  // Commit box.
  const commitBox = el("div", "rs-commit-box");
  rs.commitInput = document.createElement("textarea");
  rs.commitInput.className = "rs-commit-input";
  rs.commitInput.placeholder = "Commit message";
  rs.commitInput.rows = 2;
  rs.commitInput.spellcheck = false;

  const commitOptions = el("div", "rs-commit-options");
  const stageAllLabel = el("label", "rs-check");
  rs.stageAllInput = document.createElement("input");
  rs.stageAllInput.type = "checkbox";
  rs.stageAllInput.checked = true;
  stageAllLabel.append(rs.stageAllInput, document.createTextNode(" Stage all"));
  const amendLabel = el("label", "rs-check");
  rs.amendInput = document.createElement("input");
  rs.amendInput.type = "checkbox";
  amendLabel.append(rs.amendInput, document.createTextNode(" Amend"));
  commitOptions.append(stageAllLabel, amendLabel);

  const commitButton = el("button", "rs-button primary", "Commit");
  commitButton.type = "button";
  commitButton.addEventListener("click", () => void commitChanges());
  rs.commitInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      void commitChanges();
    }
  });

  const commitRow = el("div", "rs-commit-bar");
  commitRow.append(commitOptions, commitButton);
  commitBox.append(rs.commitInput, commitRow);
  pane.appendChild(commitBox);

  rs.changesEl = el("div", "rs-section rs-changes");
  pane.appendChild(rs.changesEl);

  rs.branchesEl = el("div", "rs-section rs-branches");
  pane.appendChild(rs.branchesEl);

  rs.historyEl = el("div", "rs-section rs-history");
  pane.appendChild(rs.historyEl);
}

function buildFilesPane(pane: HTMLElement): void {
  const header = el("div", "rs-files-header");
  const title = el("span", "rs-section-title", "Workspace");
  const hiddenLabel = el("label", "rs-check small");
  const hidden = document.createElement("input");
  hidden.type = "checkbox";
  hidden.checked = rs.showHiddenFiles;
  hidden.addEventListener("change", () => {
    rs.showHiddenFiles = hidden.checked;
    renderFileTree();
  });
  hiddenLabel.append(hidden, document.createTextNode(" hidden"));
  const refresh = el("button", "rs-icon-button", "↻");
  refresh.type = "button";
  refresh.title = "Refresh file tree";
  refresh.addEventListener("click", () => void refreshFileTree(true));
  header.append(title, hiddenLabel, refresh);
  pane.appendChild(header);

  rs.filesEl = el("div", "rs-files-tree");
  pane.appendChild(rs.filesEl);
}

/** Show the right sidebar (used by the toggle keybind / palette). */
export function showRightSidebar(): void {
  setSidebarCollapsed(false);
}

/** Collapse the right sidebar to a thin strip (click » to hide). */
export function hideRightSidebar(): void {
  setSidebarCollapsed(true);
}

function setSidebarCollapsed(collapsed: boolean): void {
  rs.rootEl?.classList.toggle("collapsed", collapsed);
  if (rs.collapseEl) {
    rs.collapseEl.textContent = collapsed ? "«" : "»";
    rs.collapseEl.title = collapsed ? "Show right sidebar" : "Hide right sidebar";
    rs.collapseEl.setAttribute("aria-label", rs.collapseEl.title);
  }
}

export function toggleRightSidebar(): void {
  if (!rs.rootEl) initRightSidebar();
  setSidebarCollapsed(!rs.rootEl?.classList.contains("collapsed"));
}

export function isRightSidebarVisible(): boolean {
  return !!rs.rootEl && !rs.rootEl.classList.contains("collapsed");
}
/* ---------------------------------------------------------------------------
 * Init
 * --------------------------------------------------------------------------- */

/**
 * Build the right sidebar and start polling git state. Safe to call once from
 * init; the poll only reads rs.status/history (cheap, cached git calls) and
 * stops updating while the window is hidden.
 */
export function initRightSidebar(): void {
  buildShell();
  // `buildShell` selects the Git tab, which already refreshes git state. The
  // file tree is loaded lazily the first time the Files tab is opened; walking
  // a large workspace for a hidden pane just slowed startup.
  if (rs.pollTimer !== undefined) clearInterval(rs.pollTimer);
  rs.pollTimer = setInterval(() => {
    if (document.visibilityState === "hidden") return;
    if (rs.activeTab === "git") void refreshGitSidebar();
  }, GIT_POLL_MS);
}

/**
 * Re-read git state and the file tree from scratch. Called after the window
 * switches projects ("Open Directory…"), so the sidebar stops showing the
 * previous repo and root directory. The cached file-tree root is discarded
 * because `file_list` now resolves against the new window cwd.
 */
export function refreshRightSidebar(): void {
  rs.fileRoot = undefined;
  void refreshGitSidebar();
  void refreshFileTree(true);
}
