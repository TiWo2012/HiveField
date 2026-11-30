import { invoke } from "@tauri-apps/api/core";

import { edgePath, GRAPH_COLORS, layoutCommitGraph } from "../git-graph";
import { openConfirmModal, openPromptModal } from "../modal";

import { el, relativeTime, setMessage, shortOutput } from "./dom";
import { refreshFileTree } from "./files";
import { LANE_WIDTH, ROW_HEIGHT, rs } from "./state";
import type { GitBranches, GitCommit, GitFile, GitStatus } from "./types";

/** Run an action, report errors in the sidebar, then refresh git state. */
export async function runAction(
  busy: string,
  action: () => Promise<string | undefined>,
): Promise<void> {
  setMessage(busy, "busy");
  try {
    const out = await action();
    setMessage(typeof out === "string" ? shortOutput(out) : "Done", "ok");
  } catch (err) {
    setMessage(String(err), "error");
  } finally {
    await refreshGitSidebar();
    if (rs.activeTab === "files") await refreshFileTree(true);
  }
}
export async function refreshGitSidebar(): Promise<void> {
  if (rs.refreshing) return;
  rs.refreshing = true;
  try {
    const [nextStatus, nextCommits, nextBranches] = await Promise.all([
      invoke<GitStatus>("git_status"),
      invoke<GitCommit[]>("git_log", { limit: 120 }),
      invoke<GitBranches>("git_branches"),
    ]);
    rs.status = nextStatus;
    rs.commits = nextCommits;
    rs.branches = nextBranches;
    if (rs.selectedCommit && !rs.commits.some((c) => c.hash === rs.selectedCommit)) {
      rs.selectedCommit = null;
    }
    renderGit();
  } catch (err) {
    setMessage(String(err), "error");
  } finally {
    rs.refreshing = false;
  }
}

/** Last successfully rendered git state, so the 5s poll can skip no-op DOM work. */
let renderedGitSignature = "";
let renderedGitRoot: HTMLElement | null = null;

function renderGit(): void {
  // A rebuilt shell has fresh (empty) panes even if the data is unchanged.
  if (renderedGitRoot !== rs.rootEl) {
    renderedGitRoot = rs.rootEl;
    renderedGitSignature = "";
  }
  const signature = JSON.stringify([rs.status, rs.commits, rs.branches]);
  if (signature === renderedGitSignature) return;
  renderedGitSignature = signature;
  renderHead();
  renderChanges();
  renderBranches();
  renderHistory();
}

function renderHead(): void {
  if (!rs.branchEl || !rs.actionsEl) return;
  rs.branchEl.replaceChildren();
  const hasRepo = !!rs.status?.root;
  rs.actionsEl.querySelectorAll<HTMLButtonElement>("button").forEach((button) => {
    button.disabled = !hasRepo;
  });
  if (rs.commitInput) rs.commitInput.disabled = !hasRepo;

  if (!hasRepo) {
    rs.branchEl.append(
      el("span", "rs-branch-icon", "⑂"),
      el("span", "rs-branch-name", "Not a git repository"),
    );
    return;
  }

  const name = rs.status?.detached ? "detached HEAD" : (rs.status?.branch ?? "unborn branch");
  const title = el("div", "rs-branch-title");
  title.append(el("span", "rs-branch-icon", "⑂"), el("span", "rs-branch-name", name));

  const meta = el("div", "rs-branch-meta");
  if (rs.status?.upstream) {
    const sync = el(
      "span",
      "rs-sync",
      `${rs.status.upstream} · ↑${rs.status.ahead} ↓${rs.status.behind}`,
    );
    sync.title = `${rs.status.ahead} ahead, ${rs.status.behind} behind ${rs.status.upstream}`;
    meta.appendChild(sync);
  } else {
    meta.appendChild(el("span", "rs-muted", "no upstream"));
  }
  const changed = rs.status
    ? rs.status.staged.length +
      rs.status.unstaged.length +
      rs.status.untracked.length +
      rs.status.conflicted.length
    : 0;
  if (changed > 0) meta.appendChild(el("span", "rs-count", `${changed} changed`));
  rs.branchEl.append(title, meta);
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
  if (!rs.changesEl) return;
  rs.changesEl.replaceChildren();
  if (!rs.status?.root) return;
  const hasChanges =
    rs.status.staged.length +
      rs.status.unstaged.length +
      rs.status.untracked.length +
      rs.status.conflicted.length >
    0;
  if (!hasChanges) {
    rs.changesEl.appendChild(el("div", "rs-empty", "Working tree clean"));
    return;
  }

  const groups = [
    changeGroup("Staged", rs.status.staged, "unstage"),
    changeGroup("Changes", rs.status.unstaged, "stage"),
    changeGroup("Untracked", rs.status.untracked, "stage", true),
    changeGroup("Conflicts", rs.status.conflicted, "stage"),
  ];
  for (const group of groups) if (group) rs.changesEl.appendChild(group);
}

function renderBranches(): void {
  if (!rs.branchesEl) return;
  rs.branchesEl.replaceChildren();
  if (!rs.status?.root || !rs.branches) return;

  const header = el("div", "rs-section-header");
  header.appendChild(el("span", "rs-section-title", "Branches"));
  const add = el("button", "rs-link", "+ New");
  add.type = "button";
  add.addEventListener("click", () => void createBranch());
  header.appendChild(add);
  rs.branchesEl.appendChild(header);

  for (const branch of rs.branches.local) {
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
    rs.branchesEl.appendChild(row);
  }

  if (rs.branches.remote.length > 0) {
    const remoteTitle = el("div", "rs-section-title rs-subtitle", "Remote");
    rs.branchesEl.appendChild(remoteTitle);
    for (const branch of rs.branches.remote.slice(0, 12)) {
      const row = el("div", "rs-branch-row remote");
      const name = el("button", "rs-branch-switch", branch.name);
      name.type = "button";
      name.title = "Check out a local tracking branch";
      name.addEventListener("click", () => void checkoutBranch(branch.name));
      row.appendChild(name);
      rs.branchesEl.appendChild(row);
    }
  }
}

export async function createBranch(): Promise<void> {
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
    body: `This deletes the local branch ${name}. Unmerged rs.commits on it will be lost (git is asked to force the delete).`,
    confirmText: "Delete branch",
    danger: true,
  });
  if (!ok) return;
  await runAction(`Deleting ${name}…`, () => invoke("git_branch_delete", { name, force: true }));
}

export async function commitChanges(): Promise<void> {
  const message = rs.commitInput?.value.trim() ?? "";
  if (!message) {
    setMessage("Commit message is empty", "error");
    rs.commitInput?.focus();
    return;
  }
  const stageAll = rs.stageAllInput?.checked ?? true;
  const amend = rs.amendInput?.checked ?? false;
  await runAction(amend ? "Amending commit…" : "Committing…", () =>
    invoke<string>("git_commit", { message, amend, stageAll }),
  );
  if (rs.commitInput) rs.commitInput.value = "";
  if (rs.amendInput) rs.amendInput.checked = false;
}

function renderHistory(): void {
  if (!rs.historyEl) return;
  rs.historyEl.replaceChildren();

  const header = el("div", "rs-section-header");
  header.appendChild(el("span", "rs-section-title", "History"));
  if (rs.commits.length > 0) {
    header.appendChild(el("span", "rs-muted small", `${rs.commits.length} commits`));
  }
  rs.historyEl.appendChild(header);

  if (!rs.status?.root) {
    rs.historyEl.appendChild(el("div", "rs-empty", "No repository"));
    return;
  }
  if (rs.commits.length === 0) {
    rs.historyEl.appendChild(el("div", "rs-empty", "No commits yet"));
    return;
  }

  const layout = layoutCommitGraph(rs.commits);
  const graphWidth = layout.laneCount * LANE_WIDTH + 4;

  const selected = rs.selectedCommit
    ? rs.commits.find((commit) => commit.hash === rs.selectedCommit)
    : undefined;
  if (selected) rs.historyEl.appendChild(commitDetailBar(selected));

  const list = el("div", "rs-commit-list");
  list.style.setProperty("--rs-graph-width", `${graphWidth}px`);
  list.style.height = `${rs.commits.length * ROW_HEIGHT}px`;

  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("class", "rs-graph-svg");
  svg.setAttribute("width", String(graphWidth));
  svg.setAttribute("height", String(rs.commits.length * ROW_HEIGHT));
  svg.setAttribute("viewBox", `0 0 ${graphWidth} ${rs.commits.length * ROW_HEIGHT}`);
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
    circle.setAttribute("r", row.hash === rs.selectedCommit ? "5" : "3.5");
    circle.setAttribute("fill", GRAPH_COLORS[row.color]);
    circle.setAttribute("stroke", "var(--hf-mantle)");
    circle.setAttribute("stroke-width", "1.5");
    svg.appendChild(circle);
  }
  list.appendChild(svg);

  rs.commits.forEach((commit, index) => {
    const row = el("div", "rs-commit-row");
    row.style.top = `${index * ROW_HEIGHT}px`;
    row.dataset.hash = commit.hash;
    if (commit.hash === rs.selectedCommit) row.classList.add("selected");
    row.title = `${commit.shortHash} · ${commit.author}\n${commit.subject}`;
    row.addEventListener("click", () => {
      rs.selectedCommit = rs.selectedCommit === commit.hash ? null : commit.hash;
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

  rs.historyEl.appendChild(list);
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
  rs.selectedCommit = null;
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
  rs.selectedCommit = null;
}
