/**
 * Right sidebar: git operations + visual commit graph + a workspace file
 * explorer.
 *
 * Git work is intentionally shelling out through the `git_*` IPC commands
 * (see src-tauri/src/git.rs); this module only owns presentation and the
 * action flow. The commit graph layout lives in git-graph.ts (pure and
 * unit-tested), while every mutation (stage, commit, rollback, checkout,
 * branch switch, fetch/pull/push) re-reads the status/history from the
 * repository so the sidebar always reflects real git state.
 *
 * The file explorer is scoped to the window's launch directory by the backend
 * `file_list` command; clicking a file types its shell-quoted path into the
 * active terminal, matching the OS file-drop behavior.
 */

import { invoke } from "@tauri-apps/api/core";
import { shellQuote } from "./file-drop";
import { edgePath, GRAPH_COLORS, layoutCommitGraph } from "./git-graph";
import { openConfirmModal, openPromptModal } from "./modal";
import { getApi, panelToSession } from "./state";

interface GitFile {
  path: string;
  status: string;
}

interface GitStatus {
  root: string | null;
  branch: string | null;
  detached: boolean;
  upstream: string | null;
  ahead: number;
  behind: number;
  staged: GitFile[];
  unstaged: GitFile[];
  untracked: GitFile[];
  conflicted: GitFile[];
}

interface GitCommit {
  hash: string;
  shortHash: string;
  parents: string[];
  author: string;
  email: string;
  time: number;
  subject: string;
  refs: string[];
}

interface GitBranch {
  name: string;
  upstream: string | null;
  current: boolean;
}

interface GitBranches {
  current: string | null;
  local: GitBranch[];
  remote: GitBranch[];
}

interface FileEntry {
  name: string;
  path: string;
  isDir: boolean;
  isSymlink: boolean;
  hidden: boolean;
}

type TabId = "git" | "files";

/** How often the git pane re-reads status/history while visible. */
const GIT_POLL_MS = 5000;
/** Commit rows / graph geometry (must match styles.css row height). */
const ROW_HEIGHT = 26;
const LANE_WIDTH = 12;

let rootEl: HTMLElement | null = null;
let collapseEl: HTMLButtonElement | null = null;
let gitPaneEl: HTMLElement | null = null;
let filesPaneEl: HTMLElement | null = null;
let messageEl: HTMLElement | null = null;
let branchEl: HTMLElement | null = null;
let actionsEl: HTMLElement | null = null;
let commitInput: HTMLTextAreaElement | null = null;
let stageAllInput: HTMLInputElement | null = null;
let amendInput: HTMLInputElement | null = null;
let changesEl: HTMLElement | null = null;
let branchesEl: HTMLElement | null = null;
let historyEl: HTMLElement | null = null;
let filesEl: HTMLElement | null = null;

let activeTab: TabId = "git";
let status: GitStatus | null = null;
let commits: GitCommit[] = [];
let branches: GitBranches | null = null;
let selectedCommit: string | null = null;
let refreshing = false;
let pollTimer: ReturnType<typeof setInterval> | undefined;
let messageTimer: ReturnType<typeof setTimeout> | undefined;

let fileRoot: string | undefined;
const fileCache = new Map<string, FileEntry[]>();
const fileLoading = new Set<string>();
const expandedDirs = new Set<string>();
let showHiddenFiles = false;

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function setMessage(text: string, kind: "ok" | "error" | "busy" = "ok"): void {
  if (!messageEl) return;
  clearTimeout(messageTimer);
  messageEl.textContent = text;
  messageEl.className = `rs-message ${kind}`;
  messageEl.hidden = !text;
  if (kind !== "busy") {
    messageTimer = setTimeout(() => {
      if (messageEl) {
        messageEl.textContent = "";
        messageEl.hidden = true;
      }
    }, 6000);
  }
}

/** Human-friendly git remote output (git writes progress to stderr). */
function shortOutput(out: string): string {
  const lines = out
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  if (lines.length === 0) return "Done";
  return lines.slice(-3).join(" · ");
}

function relativeTime(seconds: number): string {
  if (!seconds) return "unknown";
  const diff = Math.max(0, Date.now() / 1000 - seconds);
  if (diff < 60) return "just now";
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
  if (diff < 86400 * 30) return `${Math.floor(diff / 86400)}d ago`;
  if (diff < 86400 * 365) return `${Math.floor(diff / (86400 * 30))}mo ago`;
  return `${Math.floor(diff / (86400 * 365))}y ago`;
}

/** Run an action, report errors in the sidebar, then refresh git state. */
async function runAction(busy: string, action: () => Promise<string | undefined>): Promise<void> {
  setMessage(busy, "busy");
  try {
    const out = await action();
    setMessage(typeof out === "string" ? shortOutput(out) : "Done", "ok");
  } catch (err) {
    setMessage(String(err), "error");
  } finally {
    await refreshGitSidebar();
    if (activeTab === "files") await refreshFileTree(true);
  }
}

function tabButton(id: TabId, label: string): HTMLButtonElement {
  const button = el("button", "rs-tab", label);
  button.type = "button";
  button.dataset.tab = id;
  button.addEventListener("click", () => selectTab(id));
  return button;
}

function selectTab(id: TabId): void {
  activeTab = id;
  rootEl?.querySelectorAll<HTMLElement>(".rs-tab").forEach((tab) => {
    tab.classList.toggle("active", tab.dataset.tab === id);
  });
  if (gitPaneEl) gitPaneEl.hidden = id !== "git";
  if (filesPaneEl) filesPaneEl.hidden = id !== "files";
  if (id === "git") void refreshGitSidebar();
  else void refreshFileTree();
}

function buildShell(): void {
  const aside = document.getElementById("right-sidebar");
  if (!aside) return;
  rootEl = aside;
  aside.replaceChildren();

  const tabs = el("div", "rs-tabs");
  tabs.append(tabButton("git", "Git"), tabButton("files", "Files"));
  const spacer = el("span", "rs-tabs-spacer");
  const collapse = el("button", "rs-icon-button", "»");
  collapse.type = "button";
  collapse.title = "Hide right sidebar";
  collapse.setAttribute("aria-label", "Hide right sidebar");
  collapse.addEventListener("click", toggleRightSidebar);
  collapseEl = collapse;
  tabs.append(spacer, collapse);

  messageEl = el("div", "rs-message");
  messageEl.hidden = true;

  gitPaneEl = el("section", "rs-pane rs-git-pane");
  filesPaneEl = el("section", "rs-pane rs-files-pane");
  filesPaneEl.hidden = true;

  const body = el("div", "rs-body");
  body.append(gitPaneEl, filesPaneEl);
  aside.append(tabs, messageEl, body);

  buildGitPane(gitPaneEl);
  buildFilesPane(filesPaneEl);
  selectTab("git");
}

function buildGitPane(pane: HTMLElement): void {
  branchEl = el("div", "rs-git-head");
  pane.appendChild(branchEl);

  actionsEl = el("div", "rs-git-actions");
  const makeButton = (label: string, title: string, fn: () => void): HTMLButtonElement => {
    const button = el("button", "rs-button", label);
    button.type = "button";
    button.title = title;
    button.addEventListener("click", fn);
    return button;
  };
  actionsEl.append(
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
  pane.appendChild(actionsEl);

  // Commit box.
  const commitBox = el("div", "rs-commit-box");
  commitInput = document.createElement("textarea");
  commitInput.className = "rs-commit-input";
  commitInput.placeholder = "Commit message";
  commitInput.rows = 2;
  commitInput.spellcheck = false;

  const commitOptions = el("div", "rs-commit-options");
  const stageAllLabel = el("label", "rs-check");
  stageAllInput = document.createElement("input");
  stageAllInput.type = "checkbox";
  stageAllInput.checked = true;
  stageAllLabel.append(stageAllInput, document.createTextNode(" Stage all"));
  const amendLabel = el("label", "rs-check");
  amendInput = document.createElement("input");
  amendInput.type = "checkbox";
  amendLabel.append(amendInput, document.createTextNode(" Amend"));
  commitOptions.append(stageAllLabel, amendLabel);

  const commitButton = el("button", "rs-button primary", "Commit");
  commitButton.type = "button";
  commitButton.addEventListener("click", () => void commitChanges());
  commitInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      void commitChanges();
    }
  });

  const commitRow = el("div", "rs-commit-bar");
  commitRow.append(commitOptions, commitButton);
  commitBox.append(commitInput, commitRow);
  pane.appendChild(commitBox);

  changesEl = el("div", "rs-section rs-changes");
  pane.appendChild(changesEl);

  branchesEl = el("div", "rs-section rs-branches");
  pane.appendChild(branchesEl);

  historyEl = el("div", "rs-section rs-history");
  pane.appendChild(historyEl);
}

function buildFilesPane(pane: HTMLElement): void {
  const header = el("div", "rs-files-header");
  const title = el("span", "rs-section-title", "Workspace");
  const hiddenLabel = el("label", "rs-check small");
  const hidden = document.createElement("input");
  hidden.type = "checkbox";
  hidden.checked = showHiddenFiles;
  hidden.addEventListener("change", () => {
    showHiddenFiles = hidden.checked;
    renderFileTree();
  });
  hiddenLabel.append(hidden, document.createTextNode(" hidden"));
  const refresh = el("button", "rs-icon-button", "↻");
  refresh.type = "button";
  refresh.title = "Refresh file tree";
  refresh.addEventListener("click", () => void refreshFileTree(true));
  header.append(title, hiddenLabel, refresh);
  pane.appendChild(header);

  filesEl = el("div", "rs-files-tree");
  pane.appendChild(filesEl);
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
  rootEl?.classList.toggle("collapsed", collapsed);
  if (collapseEl) {
    collapseEl.textContent = collapsed ? "«" : "»";
    collapseEl.title = collapsed ? "Show right sidebar" : "Hide right sidebar";
    collapseEl.setAttribute("aria-label", collapseEl.title);
  }
}

export function toggleRightSidebar(): void {
  if (!rootEl) initRightSidebar();
  setSidebarCollapsed(!rootEl?.classList.contains("collapsed"));
}

export function isRightSidebarVisible(): boolean {
  return !!rootEl && !rootEl.classList.contains("collapsed");
}

/* ---------------------------------------------------------------------------
 * Git pane
 * --------------------------------------------------------------------------- */

async function refreshGitSidebar(): Promise<void> {
  if (refreshing) return;
  refreshing = true;
  try {
    const [nextStatus, nextCommits, nextBranches] = await Promise.all([
      invoke<GitStatus>("git_status"),
      invoke<GitCommit[]>("git_log", { limit: 120 }),
      invoke<GitBranches>("git_branches"),
    ]);
    status = nextStatus;
    commits = nextCommits;
    branches = nextBranches;
    if (selectedCommit && !commits.some((c) => c.hash === selectedCommit)) {
      selectedCommit = null;
    }
    renderGit();
  } catch (err) {
    setMessage(String(err), "error");
  } finally {
    refreshing = false;
  }
}

function renderGit(): void {
  renderHead();
  renderChanges();
  renderBranches();
  renderHistory();
}

function renderHead(): void {
  if (!branchEl || !actionsEl) return;
  branchEl.replaceChildren();
  const hasRepo = !!status?.root;
  actionsEl.querySelectorAll<HTMLButtonElement>("button").forEach((button) => {
    button.disabled = !hasRepo;
  });
  if (commitInput) commitInput.disabled = !hasRepo;

  if (!hasRepo) {
    branchEl.append(
      el("span", "rs-branch-icon", "⑂"),
      el("span", "rs-branch-name", "Not a git repository"),
    );
    return;
  }

  const name = status?.detached ? "detached HEAD" : (status?.branch ?? "unborn branch");
  const title = el("div", "rs-branch-title");
  title.append(el("span", "rs-branch-icon", "⑂"), el("span", "rs-branch-name", name));

  const meta = el("div", "rs-branch-meta");
  if (status?.upstream) {
    const sync = el("span", "rs-sync", `${status.upstream} · ↑${status.ahead} ↓${status.behind}`);
    sync.title = `${status.ahead} ahead, ${status.behind} behind ${status.upstream}`;
    meta.appendChild(sync);
  } else {
    meta.appendChild(el("span", "rs-muted", "no upstream"));
  }
  const changed = status
    ? status.staged.length +
      status.unstaged.length +
      status.untracked.length +
      status.conflicted.length
    : 0;
  if (changed > 0) meta.appendChild(el("span", "rs-count", `${changed} changed`));
  branchEl.append(title, meta);
}

function changeGroup(
  label: string,
  files: GitFile[],
  action: "stage" | "unstage" | "discard",
  untracked = false,
): HTMLElement | null {
  if (files.length === 0) return null;
  const group = el("div", "rs-change-group");
  const header = el("div", "rs-change-header");
  header.append(el("span", "rs-section-title", `${label} (${files.length})`));
  const bulkLabel = action === "stage" ? "Stage all" : action === "unstage" ? "Unstage all" : "";
  if (action !== "discard") {
    const bulk = el("button", "rs-link", bulkLabel);
    bulk.type = "button";
    bulk.addEventListener("click", () => void bulkAction(action, files));
    header.appendChild(bulk);
  }
  group.appendChild(header);

  for (const file of files) {
    const row = el("div", "rs-change-row");
    row.title = file.path;
    const badge = el("span", "rs-file-status", file.status.trim() || file.status);
    const name = el("span", "rs-file-name", file.path);
    const actions = el("span", "rs-file-actions");

    if (action !== "discard") {
      const run = el("button", "rs-mini", action === "stage" ? "+" : "−");
      run.type = "button";
      run.title = action === "stage" ? "Stage" : "Unstage";
      run.addEventListener(
        "click",
        () =>
          void runAction(action === "stage" ? "Staging…" : "Unstaging…", () =>
            invoke(action === "stage" ? "git_stage" : "git_unstage", { paths: [file.path] }),
          ),
      );
      actions.appendChild(run);
    }

    const discard = el("button", "rs-mini danger", "↺");
    discard.type = "button";
    discard.title = untracked ? "Delete untracked file" : "Discard changes";
    discard.addEventListener("click", () => void discardPath(file.path, untracked));
    actions.appendChild(discard);

    row.append(badge, name, actions);
    group.appendChild(row);
  }
  return group;
}

async function bulkAction(action: "stage" | "unstage", files: GitFile[]): Promise<void> {
  const paths = files.map((file) => file.path);
  await runAction(action === "stage" ? "Staging all…" : "Unstaging all…", () =>
    invoke(action === "stage" ? "git_stage" : "git_unstage", { paths }),
  );
}

function discardPath(path: string, untracked: boolean): void {
  void openConfirmModal({
    title: untracked ? "Delete untracked file?" : "Discard changes?",
    body: untracked
      ? `Delete ${path}? This cannot be undone.`
      : `Discard all uncommitted changes to ${path}? This cannot be undone.`,
    confirmText: untracked ? "Delete" : "Discard",
    danger: true,
  }).then((confirmed) => {
    if (!confirmed) return;
    void runAction("Discarding…", () => invoke("git_discard", { paths: [path], untracked }));
  });
}

function renderChanges(): void {
  if (!changesEl) return;
  changesEl.replaceChildren();
  if (!status?.root) return;
  const hasChanges =
    status.staged.length +
      status.unstaged.length +
      status.untracked.length +
      status.conflicted.length >
    0;
  if (!hasChanges) {
    changesEl.appendChild(el("div", "rs-empty", "Working tree clean"));
    return;
  }

  const groups = [
    changeGroup("Staged", status.staged, "unstage"),
    changeGroup("Changes", status.unstaged, "stage"),
    changeGroup("Untracked", status.untracked, "stage", true),
    changeGroup("Conflicts", status.conflicted, "stage"),
  ];
  for (const group of groups) if (group) changesEl.appendChild(group);
}

function renderBranches(): void {
  if (!branchesEl) return;
  branchesEl.replaceChildren();
  if (!status?.root || !branches) return;

  const header = el("div", "rs-section-header");
  header.appendChild(el("span", "rs-section-title", "Branches"));
  const add = el("button", "rs-link", "+ New");
  add.type = "button";
  add.addEventListener("click", () => void createBranch());
  header.appendChild(add);
  branchesEl.appendChild(header);

  for (const branch of branches.local) {
    const row = el("div", `rs-branch-row${branch.current ? " current" : ""}`);
    const name = el("button", "rs-branch-switch", `${branch.current ? "✓ " : ""}${branch.name}`);
    name.type = "button";
    name.title = branch.upstream ? `Tracking ${branch.upstream}` : "Local branch";
    if (!branch.current) {
      name.addEventListener("click", () => void checkoutBranch(branch.name));
    }
    row.appendChild(name);
    if (!branch.current) {
      const del = el("button", "rs-mini danger", "×");
      del.type = "button";
      del.title = `Delete branch ${branch.name}`;
      del.addEventListener("click", () => void deleteBranch(branch.name));
      row.appendChild(del);
    }
    branchesEl.appendChild(row);
  }

  if (branches.remote.length > 0) {
    const remoteTitle = el("div", "rs-section-title rs-subtitle", "Remote");
    branchesEl.appendChild(remoteTitle);
    for (const branch of branches.remote.slice(0, 12)) {
      const row = el("div", "rs-branch-row remote");
      const name = el("button", "rs-branch-switch", branch.name);
      name.type = "button";
      name.title = "Check out a local tracking branch";
      name.addEventListener("click", () => void checkoutBranch(branch.name));
      row.appendChild(name);
      branchesEl.appendChild(row);
    }
  }
}

async function createBranch(): Promise<void> {
  const name = await openPromptModal({
    title: "New branch",
    label: "Branch name",
    placeholder: "feature/my-change",
    confirmText: "Create",
  });
  if (!name) return;
  await runAction(`Creating ${name}…`, () =>
    invoke<string>("git_checkout", { target: name, create: true }),
  );
}

async function checkoutBranch(name: string): Promise<void> {
  await runAction(`Checking out ${name}…`, () =>
    invoke<string>("git_checkout", { target: name, create: false }),
  );
}

async function deleteBranch(name: string): Promise<void> {
  const ok = await openConfirmModal({
    title: `Delete branch ${name}?`,
    body: `This deletes the local branch ${name}. Unmerged commits on it will be lost (git is asked to force the delete).`,
    confirmText: "Delete branch",
    danger: true,
  });
  if (!ok) return;
  await runAction(`Deleting ${name}…`, () => invoke("git_branch_delete", { name, force: true }));
}

async function commitChanges(): Promise<void> {
  const message = commitInput?.value.trim() ?? "";
  if (!message) {
    setMessage("Commit message is empty", "error");
    commitInput?.focus();
    return;
  }
  const stageAll = stageAllInput?.checked ?? true;
  const amend = amendInput?.checked ?? false;
  await runAction(amend ? "Amending commit…" : "Committing…", () =>
    invoke<string>("git_commit", { message, amend, stageAll }),
  );
  if (commitInput) commitInput.value = "";
  if (amendInput) amendInput.checked = false;
}

function renderHistory(): void {
  if (!historyEl) return;
  historyEl.replaceChildren();

  const header = el("div", "rs-section-header");
  header.appendChild(el("span", "rs-section-title", "History"));
  if (commits.length > 0) {
    header.appendChild(el("span", "rs-muted small", `${commits.length} commits`));
  }
  historyEl.appendChild(header);

  if (!status?.root) {
    historyEl.appendChild(el("div", "rs-empty", "No repository"));
    return;
  }
  if (commits.length === 0) {
    historyEl.appendChild(el("div", "rs-empty", "No commits yet"));
    return;
  }

  const layout = layoutCommitGraph(commits);
  const graphWidth = layout.laneCount * LANE_WIDTH + 4;

  const selected = selectedCommit
    ? commits.find((commit) => commit.hash === selectedCommit)
    : undefined;
  if (selected) historyEl.appendChild(commitDetailBar(selected));

  const list = el("div", "rs-commit-list");
  list.style.setProperty("--rs-graph-width", `${graphWidth}px`);
  list.style.height = `${commits.length * ROW_HEIGHT}px`;

  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("class", "rs-graph-svg");
  svg.setAttribute("width", String(graphWidth));
  svg.setAttribute("height", String(commits.length * ROW_HEIGHT));
  svg.setAttribute("viewBox", `0 0 ${graphWidth} ${commits.length * ROW_HEIGHT}`);
  for (const edge of layout.edges) {
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", edgePath(edge, ROW_HEIGHT, LANE_WIDTH));
    path.setAttribute("stroke", GRAPH_COLORS[edge.color]);
    path.setAttribute("fill", "none");
    path.setAttribute("stroke-width", "1.5");
    path.setAttribute("stroke-opacity", "0.75");
    svg.appendChild(path);
  }
  for (let i = 0; i < layout.rows.length; i++) {
    const row = layout.rows[i];
    const circle = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    circle.setAttribute("cx", String(row.lane * LANE_WIDTH + LANE_WIDTH / 2));
    circle.setAttribute("cy", String(i * ROW_HEIGHT + ROW_HEIGHT / 2));
    circle.setAttribute("r", row.hash === selectedCommit ? "5" : "3.5");
    circle.setAttribute("fill", GRAPH_COLORS[row.color]);
    circle.setAttribute("stroke", "var(--hf-mantle)");
    circle.setAttribute("stroke-width", "1.5");
    svg.appendChild(circle);
  }
  list.appendChild(svg);

  commits.forEach((commit, index) => {
    const row = el("div", "rs-commit-row");
    row.style.top = `${index * ROW_HEIGHT}px`;
    row.dataset.hash = commit.hash;
    if (commit.hash === selectedCommit) row.classList.add("selected");
    row.title = `${commit.shortHash} · ${commit.author}\n${commit.subject}`;
    row.addEventListener("click", () => {
      selectedCommit = selectedCommit === commit.hash ? null : commit.hash;
      renderHistory();
    });

    const refs = el("span", "rs-commit-refs");
    for (const ref of commit.refs) {
      const badge = el("span", "rs-ref", ref.replace(/^HEAD -> /, ""));
      if (ref.startsWith("HEAD -> ")) badge.classList.add("head");
      if (ref.startsWith("tag: ")) badge.classList.add("tag");
      refs.appendChild(badge);
    }

    const subject = el("span", "rs-commit-subject", commit.subject || "(no subject)");
    const meta = el(
      "span",
      "rs-commit-meta",
      `${commit.shortHash} · ${commit.author} · ${relativeTime(commit.time)}`,
    );
    row.append(refs, subject, meta);
    list.appendChild(row);
  });

  historyEl.appendChild(list);
}

function commitDetailBar(commit: GitCommit): HTMLElement {
  const bar = el("div", "rs-commit-detail");
  const info = el("div", "rs-commit-detail-info");
  info.append(
    el("span", "rs-commit-detail-hash", commit.shortHash),
    el("span", "rs-commit-detail-subject", commit.subject || "(no subject)"),
  );
  const actions = el("div", "rs-commit-detail-actions");
  const reset = (mode: "hard" | "mixed" | "soft") => {
    const button = el("button", "rs-button", mode);
    button.type = "button";
    button.title = `git reset --${mode} ${commit.shortHash}`;
    button.addEventListener("click", () => void rollbackTo(commit, mode));
    actions.appendChild(button);
  };
  reset("hard");
  reset("mixed");
  reset("soft");
  const checkout = el("button", "rs-button", "checkout");
  checkout.type = "button";
  checkout.title = `Check out ${commit.shortHash} (detached HEAD)`;
  checkout.addEventListener("click", () => void checkoutCommit(commit));
  actions.appendChild(checkout);
  bar.append(info, actions);
  return bar;
}

async function rollbackTo(commit: GitCommit, mode: "hard" | "mixed" | "soft"): Promise<void> {
  const destructive =
    mode === "hard"
      ? "All uncommitted changes (tracked files) will be lost."
      : mode === "mixed"
        ? "The index is reset; working-tree changes are kept."
        : "The branch moves back; index and working tree are untouched.";
  const ok = await openConfirmModal({
    title: `Roll back to ${commit.shortHash}?`,
    body: `Move the current branch to "${commit.subject}" (${commit.shortHash}) with git reset --${mode}. ${destructive}`,
    confirmText: `Reset --${mode}`,
    danger: mode === "hard",
  });
  if (!ok) return;
  await runAction(`Resetting --${mode} to ${commit.shortHash}…`, () =>
    invoke<string>("git_rollback", { commit: commit.hash, mode }),
  );
  selectedCommit = null;
}

async function checkoutCommit(commit: GitCommit): Promise<void> {
  const ok = await openConfirmModal({
    title: `Check out ${commit.shortHash}?`,
    body: `This checks out commit "${commit.subject}" in detached HEAD state. Create a branch afterwards if you want to keep new commits.`,
    confirmText: "Check out",
  });
  if (!ok) return;
  await runAction(`Checking out ${commit.shortHash}…`, () =>
    invoke<string>("git_checkout", { target: commit.hash, create: false }),
  );
  selectedCommit = null;
}

/* ---------------------------------------------------------------------------
 * File explorer
 * --------------------------------------------------------------------------- */

async function loadDir(path: string): Promise<void> {
  if (fileLoading.has(path)) return;
  fileLoading.add(path);
  try {
    const entries = await invoke<FileEntry[]>("file_list", { path });
    fileCache.set(path, entries);
  } catch (err) {
    fileCache.set(path, []);
    setMessage(String(err), "error");
  } finally {
    fileLoading.delete(path);
  }
}

async function refreshFileTree(force = false): Promise<void> {
  if (!filesEl) return;
  if (fileRoot === undefined) {
    try {
      fileRoot = await invoke<string>("workspace_cwd");
    } catch {
      filesEl.replaceChildren(el("div", "rs-empty", "Workspace unavailable"));
      return;
    }
  }
  if (force) {
    fileCache.clear();
    fileLoading.clear();
  }
  if (fileRoot === undefined) return;
  const root = fileRoot;
  expandedDirs.add(root);
  await loadDir(root);
  renderFileTree();
}

function renderFileTree(): void {
  if (!filesEl || fileRoot === undefined) return;
  filesEl.replaceChildren();
  const rootName = fileRoot.split(/[\\/]/).filter(Boolean).pop() ?? fileRoot;
  filesEl.appendChild(fileRow(rootName, fileRoot, true, 0));
  renderChildren(fileRoot, 1);
}

function renderChildren(dir: string, depth: number): void {
  if (!filesEl || !expandedDirs.has(dir)) return;
  const entries = fileCache.get(dir);
  if (!entries) {
    const loading = el("div", "rs-empty", "Loading…");
    loading.style.paddingLeft = `${depth * 12 + 8}px`;
    filesEl.appendChild(loading);
    void loadDir(dir).then(() => renderFileTree());
    return;
  }
  for (const entry of entries) {
    if (entry.hidden && !showHiddenFiles) continue;
    filesEl.appendChild(fileRow(entry.name, entry.path, entry.isDir, depth, entry));
    if (entry.isDir) renderChildren(entry.path, depth + 1);
  }
}

function fileRow(
  name: string,
  path: string,
  isDir: boolean,
  depth: number,
  entry?: FileEntry,
): HTMLElement {
  const row = el("div", `rs-file-row${isDir ? " dir" : ""}`);
  row.style.paddingLeft = `${depth * 12 + 6}px`;
  row.title = path;
  if (entry?.hidden) row.classList.add("hidden-file");
  if (entry?.isSymlink) row.classList.add("symlink");

  const expanded = expandedDirs.has(path);
  row.append(el("span", "rs-file-caret", isDir ? (expanded ? "▾" : "▸") : ""));
  row.append(el("span", "rs-file-icon", isDir ? "▦" : fileGlyph(name)));
  row.append(el("span", "rs-file-label", name));

  row.addEventListener("click", () => {
    if (isDir) {
      if (expandedDirs.has(path)) expandedDirs.delete(path);
      else expandedDirs.add(path);
      if (!fileCache.has(path)) void loadDir(path);
      renderFileTree();
      return;
    }
    insertPath(path);
  });
  return row;
}

function fileGlyph(name: string): string {
  const ext = name.includes(".") ? name.split(".").pop()?.toLowerCase() : "";
  switch (ext) {
    case "rs":
      return "◆";
    case "ts":
    case "tsx":
    case "js":
    case "jsx":
      return "◈";
    case "json":
    case "toml":
    case "yaml":
    case "yml":
      return "⚙";
    case "md":
      return "✎";
    case "css":
      return "◐";
    case "png":
    case "jpg":
    case "jpeg":
    case "svg":
    case "gif":
      return "▣";
    default:
      return "·";
  }
}

function insertPath(path: string): void {
  const panel = getApi()?.activePanel;
  const sessionId = panel ? panelToSession.get(panel.id) : undefined;
  if (sessionId === undefined) {
    setMessage("Open a terminal session first", "error");
    return;
  }
  invoke("pty_write", { sessionId, data: shellQuote(path) })
    .then(() => setMessage(`Inserted ${path}`, "ok"))
    .catch((err) => setMessage(String(err), "error"));
}

/* ---------------------------------------------------------------------------
 * Init
 * --------------------------------------------------------------------------- */

/**
 * Build the right sidebar and start polling git state. Safe to call once from
 * init; the poll only reads status/history (cheap, cached git calls) and
 * stops updating while the window is hidden.
 */
export function initRightSidebar(): void {
  buildShell();
  void refreshGitSidebar();
  void refreshFileTree();
  if (pollTimer !== undefined) clearInterval(pollTimer);
  pollTimer = setInterval(() => {
    if (document.visibilityState === "hidden") return;
    if (activeTab === "git") void refreshGitSidebar();
  }, GIT_POLL_MS);
}

/**
 * Re-read git state and the file tree from scratch. Called after the window
 * switches projects ("Open Directory…"), so the sidebar stops showing the
 * previous repo and root directory. The cached file-tree root is discarded
 * because `file_list` now resolves against the new window cwd.
 */
export function refreshRightSidebar(): void {
  fileRoot = undefined;
  void refreshGitSidebar();
  void refreshFileTree(true);
}
