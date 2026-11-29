//! Git worktree integration.
//!
//! Provides discovery, creation, and removal of git worktrees for the repo the
//! app was launched from. Everything shells out to the `git` binary — there are
//! no extra crates. All discovery is best-effort: a launch directory that is
//! not inside a git repository yields an empty worktree list rather than an
//! error, so the UI can render nothing and no one has to special-case it.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::Unpoisoned;

/// How long a cached worktree listing stays fresh. The frontend refreshes
/// workspace info on every session change (debounced to ~250 ms); without a
/// cache each refresh spawns fresh `git` processes, so misses are cheap and
/// hits must be the common case.
const WORKTREES_TTL: Duration = Duration::from_secs(5);

/// How long a cached diff summary stays fresh. Diffs change as the user edits,
/// but the sidebar / report only needs coarse, infrequent updates.
const DIFF_TTL: Duration = Duration::from_secs(10);

/// Cache key for a diff summary: the repository/worktree path plus the base
/// revision the diff is taken against.
type DiffCacheKey = (String, String);

/// A cached diff summary and the instant it was captured.
type DiffCacheEntry = (Instant, Option<DiffSummary>);

/// TTL cache for expensive git queries (each of which shells out to the `git`
/// binary). Managed as Tauri state so the hot IPC paths — worktree listing and
/// diff summaries — are served from memory most of the time. Mutating
/// operations (worktree create/remove) invalidate the affected entries.
pub struct GitCache {
    worktrees: Mutex<HashMap<String, (Instant, WorktreesInfo)>>,
    diffs: Mutex<HashMap<DiffCacheKey, DiffCacheEntry>>,
}

impl Default for GitCache {
    fn default() -> Self {
        Self {
            worktrees: Mutex::new(HashMap::new()),
            diffs: Mutex::new(HashMap::new()),
        }
    }
}

impl GitCache {
    /// Worktree listing for the repo containing `dir`, cached per query dir
    /// for [`WORKTREES_TTL`]. Cache misses run the real git queries.
    pub fn cached_worktrees(&self, dir: &Path) -> WorktreesInfo {
        let key = dir.to_string_lossy().into_owned();
        if let Some((at, info)) = self.worktrees.lock_unpoisoned().get(&key) {
            if at.elapsed() < WORKTREES_TTL {
                return info.clone();
            }
        }
        let info = list(dir);
        self.worktrees
            .lock_unpoisoned()
            .insert(key, (Instant::now(), info.clone()));
        info
    }

    /// Diff summary of the repo containing `dir` against `base`, cached for
    /// [`DIFF_TTL`]. `launch_root` gates the result: the diff is only reported
    /// while `dir` resolves to the repo the app launched from (matching the
    /// `git_diff_report` semantics). A cached `None` (not that repo, bad
    /// base, git unavailable) is stored too, so a flaky git call is not
    /// retried on every poll.
    pub fn cached_diff_summary(
        &self,
        dir: &Path,
        launch_root: &Path,
        base: &str,
    ) -> Option<DiffSummary> {
        let key = (dir.to_string_lossy().into_owned(), base.to_string());
        if let Some((at, summary)) = self.diffs.lock_unpoisoned().get(&key) {
            if at.elapsed() < DIFF_TTL {
                return summary.clone();
            }
        }
        let root = repo_root(dir)?;
        let summary = if root == launch_root {
            diff_summary(&root, base)
        } else {
            None
        };
        self.diffs
            .lock_unpoisoned()
            .insert(key, (Instant::now(), summary.clone()));
        summary
    }

    /// Drop cached entries keyed by `dir` after a mutating git operation
    /// (worktree create/remove) so the next query observes the new state.
    pub fn invalidate(&self, dir: &Path) {
        let key = dir.to_string_lossy().into_owned();
        self.worktrees.lock_unpoisoned().remove(&key);
        self.diffs.lock_unpoisoned().retain(|(d, _), _| d != &key);
    }
}

/// A single worktree as reported by `git worktree list --porcelain`.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    /// Absolute path to the worktree directory.
    pub path: String,
    /// Branch name (without the `refs/heads/` prefix), or `None` when HEAD is
    /// detached or the worktree is bare.
    pub branch: Option<String>,
    /// True when this is a bare repository.
    pub bare: bool,
    /// True when HEAD is not on a branch (e.g. a commit was checked out).
    pub detached: bool,
    /// True for the worktree the app was launched from.
    pub current: bool,
}

/// Payload of the `git_worktrees` IPC command.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreesInfo {
    /// Canonical top-level of the worktree the app was launched from, or
    /// `None` when the launch dir is not inside a git repository.
    pub root: Option<String>,
    /// All worktrees of that repo (empty when not in a repository).
    pub worktrees: Vec<Worktree>,
}

/// Run `git -C <dir> <args>` and return stdout on success (exit code 0).
fn git_stdout(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Resolve the top-level directory of the git worktree containing `dir`.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    let out = git_stdout(dir, &["rev-parse", "--show-toplevel"])?;
    let root = out.trim();
    if root.is_empty() {
        return None;
    }
    Some(PathBuf::from(root))
}

/// A summary of the changes between a base commit and the current working
/// tree: how many files were touched, plus the total added/deleted lines.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiffSummary {
    /// Number of files that changed (modified, added, deleted, renamed).
    pub changed: u64,
    /// Total inserted lines.
    pub insertions: u64,
    /// Total deleted lines.
    pub deletions: u64,
}

/// Resolve the commit the repo's HEAD currently points at (full hash).
/// Returns `None` when `dir` is not inside a repository or git is unavailable.
pub fn head_commit(dir: &Path) -> Option<String> {
    let out = git_stdout(dir, &["rev-parse", "HEAD"])?;
    let hash = out.trim();
    if hash.is_empty() {
        return None;
    }
    Some(hash.to_string())
}

/// Diff summary between the `base` commit and the current working tree of the
/// repo containing `dir`. `git diff <base>` compares the commit against the
/// index plus the working tree, so it catches both commits made since `base`
/// and uncommitted edits — exactly the "how much has the repo moved since
/// launch" question. Binary files count toward `changed` but contribute 0
/// lines (`git` reports `-` for them in numstat). Returns `None` when the
/// diff cannot be produced (not a repo, bad base, git unavailable).
pub fn diff_summary(dir: &Path, base: &str) -> Option<DiffSummary> {
    let numstat = git_stdout(dir, &["diff", "--numstat", base])?;
    Some(parse_numstat(&numstat))
}

/// Sum `git diff --numstat` output into a [`DiffSummary`]. Each non-empty
/// line is `\`<added>\t<deleted>\t<path>``; binary files report `-` for their
/// counts and are only counted in `changed`.
fn parse_numstat(numstat: &str) -> DiffSummary {
    let mut summary = DiffSummary {
        changed: 0,
        insertions: 0,
        deletions: 0,
    };
    for line in numstat.lines() {
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(3, '\t');
        let Some(add) = parts.next() else { continue };
        let Some(del) = parts.next() else { continue };
        summary.changed += 1;
        summary.insertions += add.parse::<u64>().unwrap_or(0);
        summary.deletions += del.parse::<u64>().unwrap_or(0);
    }
    summary
}

/// List the worktrees of the repo containing `dir`. Returns an empty
/// `WorktreesInfo` (never an error) when `dir` is not inside a repository or
/// git is unavailable.
pub fn list(dir: &Path) -> WorktreesInfo {
    let root = match repo_root(dir) {
        Some(root) => root,
        None => {
            return WorktreesInfo {
                root: None,
                worktrees: Vec::new(),
            }
        }
    };

    let porcelain = match git_stdout(&root, &["worktree", "list", "--porcelain"]) {
        Some(text) => text,
        None => {
            return WorktreesInfo {
                root: Some(root.to_string_lossy().into_owned()),
                worktrees: Vec::new(),
            }
        }
    };
    let mut worktrees = parse_porcelain(&porcelain);
    mark_current(&mut worktrees, &root);

    WorktreesInfo {
        root: Some(root.to_string_lossy().into_owned()),
        worktrees,
    }
}

/// Parse `git worktree list --porcelain` output into [`Worktree`] records.
///
/// Porcelain format is newline-separated key/value pairs per worktree, blank
/// line separated. Only the keys we care about are kept; the rest (`HEAD`,
/// `locked`, `prunable` …) is ignored.
fn parse_porcelain(porcelain: &str) -> Vec<Worktree> {
    let mut worktrees = Vec::new();
    for block in porcelain.split("\n\n") {
        let block = block.trim();
        if block.is_empty() {
            continue;
        }
        let mut wt = Worktree {
            path: String::new(),
            branch: None,
            bare: false,
            detached: false,
            current: false,
        };
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                wt.path = p.to_string();
            } else if let Some(b) = line.strip_prefix("branch refs/heads/") {
                wt.branch = Some(b.to_string());
            } else if line == "bare" {
                wt.bare = true;
            } else if line == "detached" {
                wt.detached = true;
            }
        }
        if !wt.path.is_empty() {
            worktrees.push(wt);
        }
    }
    worktrees
}

/// Flag the worktree whose (canonical) path equals `current` — the worktree
/// the app was launched from. Comparison falls back to the raw path when
/// canonicalization fails (e.g. nonexistent paths in tests).
fn mark_current(worktrees: &mut [Worktree], current: &Path) {
    let canon_current = current
        .canonicalize()
        .unwrap_or_else(|_| current.to_path_buf());
    for wt in worktrees.iter_mut() {
        let p = Path::new(&wt.path);
        let canon = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        if canon == canon_current {
            wt.current = true;
        }
    }
}

/// Create a worktree on a new branch `branch` in the repo containing `dir`.
///
/// When `path` is omitted the worktree lands in a sibling directory named
/// `<repo dir>-<branch>` (e.g. `~/proj/hiveField` → `~/proj/hiveField-feature`).
/// Returns the absolute path of the new worktree.
pub fn create(dir: &Path, branch: &str, path: Option<&str>) -> Result<PathBuf, String> {
    let root = repo_root(dir).ok_or_else(|| "not inside a git repository".to_string())?;
    let branch = branch.trim();
    if branch.is_empty() {
        return Err("branch name must not be empty".to_string());
    }

    let target = match path {
        Some(p) if !p.trim().is_empty() => PathBuf::from(p.trim()),
        _ => {
            let parent = root
                .parent()
                .ok_or_else(|| "unable to resolve repository parent directory".to_string())?;
            let name = root.file_name().and_then(|n| n.to_str()).unwrap_or("repo");
            parent.join(format!("{name}-{branch}"))
        }
    };

    let status = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["worktree", "add", "-b", branch])
        .arg(&target)
        .status()
        .map_err(|e| format!("failed to run git worktree add: {e}"))?;
    if !status.success() {
        return Err(format!("git worktree add failed for branch '{branch}'"));
    }
    Ok(target)
}

/// Remove the worktree at `path` from the repo containing `dir`.
///
/// Plain removal: a worktree with untracked or modified files is refused by
/// git, and that error is surfaced to the caller (the UI shows it). When
/// `force` is true, `git worktree remove --force` is used, which also deletes
/// the working tree — this is what auto-created throwaway session worktrees
/// get on close.
pub fn remove(dir: &Path, path: &str, force: bool) -> Result<(), String> {
    let root = repo_root(dir).ok_or_else(|| "not inside a git repository".to_string())?;
    if path.trim().is_empty() {
        return Err("worktree path must not be empty".to_string());
    }
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(&root).arg("worktree").arg("remove");
    if force {
        cmd.arg("--force");
    }
    cmd.arg(path.trim());
    let status = cmd
        .status()
        .map_err(|e| format!("failed to run git worktree remove: {e}"))?;
    if !status.success() {
        return Err(format!("git worktree remove failed for '{path}'"));
    }
    Ok(())
}

/// A freshly auto-created throwaway worktree.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoWorktree {
    /// Absolute path of the new checkout.
    pub path: String,
    /// Branch it was checked out on (sanitized name + timestamp suffix).
    pub branch: String,
    /// Root of the repository the worktree was created from. Sessions keep it
    /// so the checkout can still be removed after the window switches to a
    /// different project (git must run in the original repo).
    pub repo: String,
}

/// Create a throwaway worktree under `base_dir` on a fresh branch derived from
/// `name`.
///
/// `name` is sanitized into a valid git branch name (lowercased, invalid
/// characters collapsed to `-`, leading/trailing separators trimmed), then a
/// timestamp suffix is appended so repeated sessions never collide. The
/// checkout lands at `<base_dir>/<repo>-<sanitized>-<suffix>`; the returned
/// path is what a session should be spawned with as its `cwd`. If the branch
/// or directory already exists, a numeric counter is appended.
pub fn auto_create(dir: &Path, name: &str, base_dir: &str) -> Result<AutoWorktree, String> {
    let root = repo_root(dir).ok_or_else(|| "not inside a git repository".to_string())?;
    let base = sanitize_branch_name(name);
    let repo_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .map(sanitize_branch_name)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "repo".to_string());

    let base_dir = expand_home(base_dir);
    fs::create_dir_all(&base_dir).map_err(|e| {
        format!(
            "failed to create worktree base dir '{}': {e}",
            base_dir.display()
        )
    })?;

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    // Find a branch + directory pair that does not collide yet. Branch names
    // and paths live in different namespaces, so both must be checked.
    let mut counter: u64 = 0;
    let (branch, path) = loop {
        let suffix = if counter == 0 {
            ts.to_string()
        } else {
            format!("{ts}-{counter}")
        };
        let branch = format!("{base}-{suffix}");
        let path = base_dir.join(format!("{repo_name}-{base}-{suffix}"));
        let branch_taken = git_stdout(
            &root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ],
        )
        .is_some();
        if !branch_taken && !path.exists() {
            break (branch, path);
        }
        counter += 1;
    };

    let status = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["worktree", "add", "-b", &branch])
        .arg(&path)
        .status()
        .map_err(|e| format!("failed to run git worktree add: {e}"))?;
    if !status.success() {
        return Err(format!("git worktree add failed for branch '{branch}'"));
    }
    Ok(AutoWorktree {
        path: path.to_string_lossy().into_owned(),
        branch,
        repo: root.to_string_lossy().into_owned(),
    })
}

// ---------------------------------------------------------------------------
// Repository status / history / branches (right sidebar)
// ---------------------------------------------------------------------------

/// One changed path as reported by `git status --porcelain`.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GitFile {
    /// Path relative to the repository root.
    pub path: String,
    /// Two-letter porcelain status (`M `, ` M`, `??`, `UU`, …).
    pub status: String,
}

/// A snapshot of the repository state shown in the right sidebar.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    /// Repository root, or `None` when the launch dir is not a repo.
    pub root: Option<String>,
    /// Current branch, or `None` when HEAD is detached / the repo is unborn.
    pub branch: Option<String>,
    /// True when HEAD is not on a branch.
    pub detached: bool,
    /// Upstream branch (`origin/dev`), when one is configured.
    pub upstream: Option<String>,
    /// Commits ahead of the upstream branch.
    pub ahead: u64,
    /// Commits behind the upstream branch.
    pub behind: u64,
    /// Paths with changes staged for the next commit.
    pub staged: Vec<GitFile>,
    /// Paths with unstaged working-tree changes.
    pub unstaged: Vec<GitFile>,
    /// Untracked paths.
    pub untracked: Vec<GitFile>,
    /// Paths with unresolved merge/rebase conflicts.
    pub conflicted: Vec<GitFile>,
}

impl GitStatus {
    fn empty() -> Self {
        Self {
            root: None,
            branch: None,
            detached: false,
            upstream: None,
            ahead: 0,
            behind: 0,
            staged: Vec::new(),
            unstaged: Vec::new(),
            untracked: Vec::new(),
            conflicted: Vec::new(),
        }
    }
}

/// One commit in the right sidebar's history graph.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GitCommit {
    /// Full commit hash.
    pub hash: String,
    /// Abbreviated hash (7+ characters).
    pub short_hash: String,
    /// Parent hashes (two or more for a merge commit).
    pub parents: Vec<String>,
    /// Author display name.
    pub author: String,
    /// Author email.
    pub email: String,
    /// Committer timestamp, seconds since the Unix epoch.
    pub time: i64,
    /// First line of the commit message.
    pub subject: String,
    /// Decorations such as branch names, tags, and `HEAD`.
    pub refs: Vec<String>,
}

/// A local or remote branch.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GitBranch {
    pub name: String,
    /// Upstream tracking branch, when configured.
    pub upstream: Option<String>,
    /// True for the checked-out branch.
    pub current: bool,
}

/// Branch listing for the sidebar's branch switcher.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GitBranches {
    pub current: Option<String>,
    pub local: Vec<GitBranch>,
    pub remote: Vec<GitBranch>,
}

/// Read the working tree status of the repo containing `dir`. Never errors:
/// not being in a repo yields an empty [`GitStatus`].
pub fn status(dir: &Path) -> GitStatus {
    let Some(root) = repo_root(dir) else {
        return GitStatus::empty();
    };
    let mut out = GitStatus {
        root: Some(root.to_string_lossy().into_owned()),
        ..GitStatus::empty()
    };

    if let Some(branch) = git_stdout(&root, &["symbolic-ref", "--short", "-q", "HEAD"]) {
        let branch = branch.trim();
        if !branch.is_empty() {
            out.branch = Some(branch.to_string());
        }
    }
    if out.branch.is_none() {
        out.detached = head_commit(&root).is_some();
    }

    if let Some(upstream) = git_stdout(
        &root,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    ) {
        let upstream = upstream.trim();
        if !upstream.is_empty() {
            out.upstream = Some(upstream.to_string());
        }
    }
    if out.upstream.is_some() {
        if let Some(counts) = git_stdout(
            &root,
            &["rev-list", "--left-right", "--count", "HEAD...@{u}"],
        ) {
            let mut parts = counts.split_whitespace();
            out.ahead = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            out.behind = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        }
    }

    if let Some(porcelain) = git_stdout(&root, &["status", "--porcelain=v1", "-z"]) {
        let parsed = parse_status(&porcelain);
        out.staged = parsed.staged;
        out.unstaged = parsed.unstaged;
        out.untracked = parsed.untracked;
        out.conflicted = parsed.conflicted;
    }
    out
}

struct ParsedStatus {
    staged: Vec<GitFile>,
    unstaged: Vec<GitFile>,
    untracked: Vec<GitFile>,
    conflicted: Vec<GitFile>,
}

/// Split `git status --porcelain=v1 -z` output into the sidebar's groups.
///
/// The NUL-delimited format avoids git's path quoting: renames/copies emit the
/// new path first followed by a second NUL-delimited original path, which is
/// consumed here so it isn't mistaken for a separate entry.
fn parse_status(porcelain: &str) -> ParsedStatus {
    let mut parsed = ParsedStatus {
        staged: Vec::new(),
        unstaged: Vec::new(),
        untracked: Vec::new(),
        conflicted: Vec::new(),
    };
    let mut entries = porcelain.split('\0');
    while let Some(entry) = entries.next() {
        if entry.is_empty() {
            continue;
        }
        let Some(status) = entry.get(..2) else {
            continue;
        };
        let Some(path) = entry.get(3..) else {
            continue;
        };
        if path.is_empty() {
            continue;
        }
        if status.contains('R') || status.contains('C') {
            // Consume the original path that follows a rename/copy entry.
            let _ = entries.next();
        }

        let file = GitFile {
            path: path.to_string(),
            status: status.to_string(),
        };
        if status == "??" {
            parsed.untracked.push(file);
        } else if is_conflict(status) {
            parsed.conflicted.push(file);
        } else {
            let mut chars = status.chars();
            let x = chars.next().unwrap_or(' ');
            let y = chars.next().unwrap_or(' ');
            if x != ' ' && x != '?' {
                parsed.staged.push(file.clone());
            }
            if y != ' ' && y != '?' {
                parsed.unstaged.push(file);
            }
        }
    }
    parsed
}

/// Porcelain unmerged/conflict pairs (`DD`, `AU`, `UD`, `UA`, `DU`, `AA`, `UU`).
fn is_conflict(status: &str) -> bool {
    matches!(status, "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU")
}

/// Read the most recent commits for the graph, newest first.
pub fn log(dir: &Path, limit: usize) -> Vec<GitCommit> {
    let Some(root) = repo_root(dir) else {
        return Vec::new();
    };
    let limit = limit.clamp(1, 500);
    let max = format!("--max-count={limit}");
    let format = "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%ct%x1f%D%x1f%s%x1e";
    let Some(out) = git_stdout(&root, &["log", "--date-order", &max, format, "--all"]) else {
        // Empty repositories have no commits; that's not an error for the UI.
        return Vec::new();
    };
    parse_log(&out)
}

fn parse_log(out: &str) -> Vec<GitCommit> {
    let mut commits = Vec::new();
    for record in out.split('\x1e') {
        let record = record.trim_matches(['\n', '\r']);
        if record.is_empty() {
            continue;
        }
        let fields: Vec<&str> = record.split('\x1f').collect();
        if fields.len() < 7 {
            continue;
        }
        let hash = fields[0].to_string();
        let parents = fields[1]
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>();
        let refs = fields[5]
            .split(", ")
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        commits.push(GitCommit {
            short_hash: hash.chars().take(7).collect(),
            hash,
            parents,
            author: fields[2].to_string(),
            email: fields[3].to_string(),
            time: fields[4].parse().unwrap_or(0),
            subject: fields[6].to_string(),
            refs,
        });
    }
    commits
}

/// List local and remote branches with the current branch flagged.
pub fn branches(dir: &Path) -> GitBranches {
    let Some(root) = repo_root(dir) else {
        return GitBranches {
            current: None,
            local: Vec::new(),
            remote: Vec::new(),
        };
    };
    let current = git_stdout(&root, &["symbolic-ref", "--short", "-q", "HEAD"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let Some(out) = git_stdout(
        &root,
        &[
            "for-each-ref",
            "--format=%(refname)\t%(refname:short)\t%(upstream:short)\t%(HEAD)",
            "refs/heads",
            "refs/remotes",
        ],
    ) else {
        return GitBranches {
            current,
            local: Vec::new(),
            remote: Vec::new(),
        };
    };

    let mut local = Vec::new();
    let mut remote = Vec::new();
    for line in out.lines() {
        let mut fields = line.splitn(4, '\t');
        let Some(full) = fields.next() else { continue };
        let Some(name) = fields.next() else { continue };
        let upstream = fields.next().unwrap_or("").trim();
        let head = fields.next().unwrap_or("").trim() == "*";
        if name.is_empty() || name.ends_with("/HEAD") {
            continue;
        }
        let branch = GitBranch {
            name: name.to_string(),
            upstream: (!upstream.is_empty()).then(|| upstream.to_string()),
            current: head,
        };
        if full.starts_with("refs/heads/") {
            local.push(branch);
        } else if full.starts_with("refs/remotes/") {
            remote.push(branch);
        }
    }
    GitBranches {
        current,
        local,
        remote,
    }
}

/// Run a mutating git command in the repo containing `dir`, returning stdout
/// on success and git's stderr (or the exit status) as the error otherwise.
fn run_git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let root = repo_root(dir).ok_or_else(|| "not inside a git repository".to_string())?;
    let out = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(args)
        .output()
        .map_err(|e| format!("failed to run git: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stderr = stderr.trim();
        if stderr.is_empty() {
            return Err(format!(
                "git {} failed",
                args.first().copied().unwrap_or("")
            ));
        }
        return Err(stderr.to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Validate a revision / branch name before passing it to git as its own
/// argument. Rejects option-looking values and whitespace/control characters
/// so a malicious path or commit string can never become a flag.
fn validate_ref(value: &str) -> Result<&str, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("reference must not be empty".to_string());
    }
    if value.starts_with('-') || value.contains("..") {
        return Err(format!("invalid reference: {value}"));
    }
    if value.chars().any(|c| {
        c.is_whitespace()
            || c.is_control()
            || !(c.is_ascii_alphanumeric() || "-_./~^@{}=+:".contains(c))
    }) {
        return Err(format!("invalid reference: {value}"));
    }
    Ok(value)
}

/// Validate repo-relative pathspecs (NUL and newline-free, non-empty).
fn validate_paths(paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("no paths given".to_string());
    }
    for path in paths {
        if path.is_empty() || path.contains('\0') || path.contains('\n') {
            return Err("invalid path".to_string());
        }
    }
    Ok(())
}

/// Stage the given repo-relative paths.
pub fn stage(dir: &Path, paths: &[String]) -> Result<(), String> {
    validate_paths(paths)?;
    let mut args = vec!["add", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git(dir, &args).map(|_| ())
}

/// Unstage the given repo-relative paths (leaving working-tree changes).
pub fn unstage(dir: &Path, paths: &[String]) -> Result<(), String> {
    validate_paths(paths)?;
    let mut args = vec!["reset", "HEAD", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git(dir, &args).map(|_| ())
}

/// Discard changes to the given paths. Untracked paths are removed with
/// `git clean`; tracked paths are restored from HEAD in both the index and the
/// working tree. This is destructive, so the UI confirms first.
pub fn discard(dir: &Path, paths: &[String], untracked: bool) -> Result<(), String> {
    validate_paths(paths)?;
    if untracked {
        let mut args = vec!["clean", "-fd", "--"];
        args.extend(paths.iter().map(String::as_str));
        return run_git(dir, &args).map(|_| ());
    }
    let mut args = vec!["restore", "--source=HEAD", "--staged", "--worktree", "--"];
    args.extend(paths.iter().map(String::as_str));
    if run_git(dir, &args).is_ok() {
        return Ok(());
    }
    // A path that does not exist in HEAD (newly added/staged) cannot be
    // restored; unstage it and remove the working-tree copy instead.
    let mut reset = vec!["reset", "HEAD", "--"];
    reset.extend(paths.iter().map(String::as_str));
    let _ = run_git(dir, &reset);
    let mut clean = vec!["clean", "-fd", "--"];
    clean.extend(paths.iter().map(String::as_str));
    run_git(dir, &clean).map(|_| ())
}

/// Commit the index (optionally staging every change first). `amend` rewrites
/// the previous commit. Returns git's short summary output.
pub fn commit(dir: &Path, message: &str, amend: bool, stage_all: bool) -> Result<String, String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("commit message must not be empty".to_string());
    }
    if stage_all {
        run_git(dir, &["add", "-A"])?;
    }
    let mut args = vec!["commit", "-m", message];
    if amend {
        args.push("--amend");
    }
    run_git(dir, &args)
}

/// Move the current branch to `commit` with `git reset --<mode>`.
/// `mode` is one of `soft`, `mixed`, or `hard`; anything else is rejected.
pub fn rollback(dir: &Path, commit: &str, mode: &str) -> Result<String, String> {
    let commit = validate_ref(commit)?;
    let flag = match mode {
        "soft" => "--soft",
        "mixed" => "--mixed",
        "hard" => "--hard",
        _ => return Err(format!("invalid reset mode: {mode}")),
    };
    run_git(dir, &["reset", flag, commit])
}

/// Check out `target`. With `create` a new branch is created (`-b`).
pub fn checkout(dir: &Path, target: &str, create: bool) -> Result<String, String> {
    let target = validate_ref(target)?;
    if create {
        run_git(dir, &["checkout", "-b", target])
    } else {
        run_git(dir, &["checkout", target])
    }
}

/// Delete a local branch. `force` maps to `git branch -D`.
pub fn delete_branch(dir: &Path, name: &str, force: bool) -> Result<(), String> {
    let name = validate_ref(name)?;
    run_git(dir, &["branch", if force { "-D" } else { "-d" }, name]).map(|_| ())
}

/// Run a network operation (`fetch`, `pull`, or `push`) and return its output.
pub fn remote(dir: &Path, action: &str) -> Result<String, String> {
    match action {
        "fetch" => run_git(dir, &["fetch", "--all", "--prune"]),
        "pull" => run_git(dir, &["pull", "--ff-only"]),
        "push" => {
            // With no upstream configured, publish the current branch to
            // origin on the first push (the usual terminal workflow).
            let root = repo_root(dir).ok_or_else(|| "not inside a git repository".to_string())?;
            let has_upstream = git_stdout(
                &root,
                &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
            )
            .is_some();
            if has_upstream {
                run_git(dir, &["push"])
            } else {
                let branch = git_stdout(&root, &["symbolic-ref", "--short", "-q", "HEAD"])
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "cannot push a detached HEAD".to_string())?;
                let branch = validate_ref(&branch)?.to_string();
                run_git(dir, &["push", "-u", "origin", &branch])
            }
        }
        other => Err(format!("unknown git remote action: {other}")),
    }
}

/// Turn an arbitrary session name into a valid, normalized git branch name.
///
/// Lowercases the input, collapses any run of characters that are not
/// `[a-z0-9._-]` into a single `-`, trims leading/trailing separators and
/// dots, and neutralizes `..`. Falls back to `"worktree"` when nothing usable
/// remains.
fn sanitize_branch_name(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for ch in raw.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
            prev_sep = ch == '-' || ch == '.';
        } else if !prev_sep {
            // Runs of separators collapse into a single '-'; a leading run is
            // dropped entirely.
            if !out.is_empty() {
                out.push('-');
            }
            prev_sep = true;
        }
    }
    let mut out = out.trim_start_matches(['-', '.']).to_string();
    while out.ends_with('-') || out.ends_with('.') {
        out.pop();
    }
    // Git treats `..` as a range operator in some contexts — neutralize it.
    let out = out.replace("..", "-");
    if out.is_empty() {
        "worktree".to_string()
    } else {
        out
    }
}

/// Expand a leading `~` in a configured base dir to the user's home directory.
fn expand_home(path: &str) -> PathBuf {
    let trimmed = path.trim();
    let home = || {
        if cfg!(windows) {
            std::env::var("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("."))
        } else {
            std::env::var("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("."))
        }
    };
    if trimmed == "~" {
        return home();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home().join(rest);
    }
    PathBuf::from(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_porcelain_two_worktrees() {
        let porcelain = "\
worktree /home/u/proj/hiveField
HEAD 0123456789abcdef0123456789abcdef01234567
branch refs/heads/master

worktree /home/u/proj/hiveField-feature
HEAD 89abcdef0123456789abcdef0123456789abcdef
branch refs/heads/feature/x
";
        let wts = parse_porcelain(porcelain);
        assert_eq!(wts.len(), 2);
        assert_eq!(wts[0].path, "/home/u/proj/hiveField");
        assert_eq!(wts[0].branch.as_deref(), Some("master"));
        assert!(!wts[0].bare && !wts[0].detached && !wts[0].current);
        assert_eq!(wts[1].branch.as_deref(), Some("feature/x"));
    }

    #[test]
    fn parse_porcelain_detached() {
        let porcelain = "\
worktree /home/u/proj/hiveField
HEAD 0123456789abcdef0123456789abcdef01234567
detached
";
        let wts = parse_porcelain(porcelain);
        assert_eq!(wts.len(), 1);
        assert!(wts[0].detached, "detached worktree should be flagged");
        assert!(wts[0].branch.is_none());
    }

    #[test]
    fn parse_porcelain_bare_main_worktree() {
        let porcelain = "\
worktree /srv/git/hiveField.git
bare
";
        let wts = parse_porcelain(porcelain);
        assert_eq!(wts.len(), 1);
        assert!(wts[0].bare, "bare worktree should be flagged");
        assert!(wts[0].branch.is_none());
    }

    #[test]
    fn parse_porcelain_empty_or_whitespace() {
        assert!(parse_porcelain("").is_empty());
        assert!(parse_porcelain("   \n\n ").is_empty());
    }

    #[test]
    fn parse_porcelain_ignores_unknown_keys() {
        let porcelain = "\
worktree /home/u/proj/hiveField
HEAD 0123456789abcdef0123456789abcdef01234567
branch refs/heads/master
locked
prunable gitdir file
";
        let wts = parse_porcelain(porcelain);
        assert_eq!(wts.len(), 1);
        assert_eq!(wts[0].branch.as_deref(), Some("master"));
    }

    #[test]
    fn parse_porcelain_skips_empty_block_lines() {
        // A trailing blank line must not yield a bogus empty worktree.
        let porcelain = "worktree /a/b\nbranch refs/heads/main\n\n\n";
        let wts = parse_porcelain(porcelain);
        assert_eq!(wts.len(), 1);
        assert_eq!(wts[0].path, "/a/b");
    }

    #[test]
    fn mark_current_matches_by_canonical_path() {
        // Nonexistent fixture paths: falls back to raw-path comparison.
        let mut wts = parse_porcelain(
            "worktree /home/u/proj/hiveField\nbranch refs/heads/master\n\n\
             worktree /home/u/proj/hiveField-feature\nbranch refs/heads/feature\n",
        );
        mark_current(&mut wts, Path::new("/home/u/proj/hiveField"));
        assert!(wts[0].current, "first worktree is the launch-dir one");
        assert!(!wts[1].current);
    }

    // ---- parse_numstat ----

    #[test]
    fn numstat_counts_changed_files_and_lines() {
        let numstat = "42\t7\tsrc/main.rs\n1\t1\tREADME.md\n";
        let s = parse_numstat(numstat);
        assert_eq!(s.changed, 2);
        assert_eq!(s.insertions, 43);
        assert_eq!(s.deletions, 8);
    }

    #[test]
    fn numstat_handles_binary_files_as_zero_lines() {
        let numstat = "-\t-\tassets/logo.png\n3\t0\tsrc/git.rs\n";
        let s = parse_numstat(numstat);
        assert_eq!(s.changed, 2);
        assert_eq!(s.insertions, 3);
        assert_eq!(s.deletions, 0);
    }

    #[test]
    fn numstat_empty_input_yields_zeroes() {
        let s = parse_numstat("");
        assert_eq!(s.changed, 0);
        assert_eq!(s.insertions, 0);
        assert_eq!(s.deletions, 0);
    }

    #[test]
    fn numstat_tolerates_malformed_lines() {
        // A line without a tab separator can't yield both counts, so it is
        // skipped rather than counted or panicking.
        let numstat = "garbage\n2\t3\tsrc/x.rs\n";
        let s = parse_numstat(numstat);
        assert_eq!(s.changed, 1);
        assert_eq!(s.insertions, 2);
        assert_eq!(s.deletions, 3);
    }

    // ---- sanitize_branch_name ----

    #[test]
    fn sanitize_replaces_separators_and_spaces() {
        assert_eq!(sanitize_branch_name("My Feature!"), "my-feature");
        assert_eq!(sanitize_branch_name("feature/x fix"), "feature-x-fix");
    }

    #[test]
    fn sanitize_collapses_and_trims_separator_runs() {
        assert_eq!(sanitize_branch_name("---  leading  ---"), "leading");
        assert_eq!(sanitize_branch_name("trailing---..."), "trailing");
        assert_eq!(sanitize_branch_name("a   b\tc"), "a-b-c");
    }

    #[test]
    fn sanitize_keeps_valid_branch_chars() {
        assert_eq!(sanitize_branch_name("FEATURE_x.y"), "feature_x.y");
        assert_eq!(sanitize_branch_name("fix-123"), "fix-123");
    }

    #[test]
    fn sanitize_neutralizes_dotdot_and_non_ascii() {
        assert_eq!(sanitize_branch_name("a..b"), "a-b");
        assert_eq!(sanitize_branch_name("Ünïcode"), "n-code");
    }

    #[test]
    fn sanitize_falls_back_when_empty() {
        assert_eq!(sanitize_branch_name(""), "worktree");
        assert_eq!(sanitize_branch_name("   "), "worktree");
        assert_eq!(sanitize_branch_name("---"), "worktree");
        assert_eq!(sanitize_branch_name("..."), "worktree");
    }

    #[test]
    fn sanitize_never_starts_or_ends_with_separator() {
        for name in ["-x-", ".x.", "x-", "x.", ".x", "x---", "x..."] {
            let out = sanitize_branch_name(name);
            assert!(!out.starts_with(['-', '.']), "{name:?} -> {out:?}");
            assert!(!out.ends_with(['-', '.']), "{name:?} -> {out:?}");
            assert!(!out.is_empty(), "{name:?} must fall back, not stay empty");
        }
    }

    // ---- GitCache (TTL caching of git queries) ----

    #[test]
    fn cache_serves_identical_results_for_non_git_dir() {
        let cache = GitCache::default();
        let dir = Path::new("/definitely/not/a/git/repo");
        let a = cache.cached_worktrees(dir);
        let b = cache.cached_worktrees(dir);
        assert_eq!(a.root, None);
        assert!(a.worktrees.is_empty());
        assert_eq!(a.root, b.root);
        assert_eq!(a.worktrees.len(), b.worktrees.len());
    }

    #[test]
    fn cache_diff_summary_is_none_for_non_git_dir() {
        let cache = GitCache::default();
        let dir = Path::new("/definitely/not/a/git/repo");
        assert_eq!(cache.cached_diff_summary(dir, dir, "HEAD"), None);
    }

    #[test]
    fn invalidate_clears_worktree_entries() {
        let cache = GitCache::default();
        let dir = Path::new("/definitely/not/a/git/repo");
        cache.cached_worktrees(dir);
        assert_eq!(cache.worktrees.lock_unpoisoned().len(), 1);
        cache.invalidate(dir);
        assert_eq!(cache.worktrees.lock_unpoisoned().len(), 0);
    }

    // ---- auto_create naming (no git involved) ----

    // ---- status / log parsing ----

    #[test]
    fn parse_status_groups_staged_unstaged_and_untracked() {
        let porcelain = "M  src/a.rs\0 M src/b.rs\0?? new.txt\0";
        let parsed = parse_status(porcelain);
        assert_eq!(parsed.staged.len(), 1);
        assert_eq!(parsed.staged[0].path, "src/a.rs");
        assert_eq!(parsed.staged[0].status, "M ");
        assert_eq!(parsed.unstaged.len(), 1);
        assert_eq!(parsed.unstaged[0].path, "src/b.rs");
        assert_eq!(parsed.untracked.len(), 1);
        assert_eq!(parsed.untracked[0].path, "new.txt");
        assert!(parsed.conflicted.is_empty());
    }

    #[test]
    fn parse_status_handles_rename_original_path() {
        // `R  new\0old\0` must yield one entry, not two.
        let parsed = parse_status("R  src/new.rs\0src/old.rs\0");
        assert_eq!(parsed.staged.len(), 1);
        assert_eq!(parsed.staged[0].path, "src/new.rs");
        assert_eq!(parsed.staged[0].status, "R ");
        assert!(parsed.unstaged.is_empty());
        assert!(parsed.untracked.is_empty());
    }

    #[test]
    fn parse_status_flags_conflicts() {
        let parsed = parse_status("UU src/conflict.rs\0");
        assert_eq!(parsed.conflicted.len(), 1);
        assert_eq!(parsed.conflicted[0].path, "src/conflict.rs");
        assert!(parsed.staged.is_empty());
        assert!(parsed.unstaged.is_empty());
    }

    #[test]
    fn parse_status_ignores_malformed_entries() {
        let parsed = parse_status("M\0\0?? ok.txt\0");
        assert_eq!(parsed.untracked.len(), 1);
        assert!(parsed.staged.is_empty());
    }

    #[test]
    fn parse_log_reads_commits_and_refs() {
        let out = "abc123def4567890\x1fparent1 parent2\x1fAda\x1fada@example.com\x1f1700000000\x1fHEAD -> dev, tag: v1\x1fMerge work\x1e\
                   def456abc7890123\x1f\x1fBob\x1fbob@example.com\x1f1690000000\x1f\x1fInitial\x1e";
        let commits = parse_log(out);
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].hash, "abc123def4567890");
        assert_eq!(commits[0].short_hash, "abc123d");
        assert_eq!(commits[0].parents, vec!["parent1", "parent2"]);
        assert_eq!(commits[0].author, "Ada");
        assert_eq!(commits[0].time, 1_700_000_000);
        assert_eq!(commits[0].subject, "Merge work");
        assert_eq!(commits[0].refs, vec!["HEAD -> dev", "tag: v1"]);
        assert!(commits[1].parents.is_empty());
    }

    #[test]
    fn parse_log_skips_truncated_records() {
        assert!(parse_log("").is_empty());
        assert!(parse_log("only\x1fone\x1ffield\x1e").is_empty());
    }

    #[test]
    fn validate_ref_rejects_option_like_and_malformed_values() {
        assert!(validate_ref("dev").is_ok());
        assert!(validate_ref("feature/x-1").is_ok());
        assert!(validate_ref("--hard").is_err());
        assert!(validate_ref("a..b").is_err());
        assert!(validate_ref("bad name").is_err());
        assert!(validate_ref("").is_err());
    }

    #[test]
    fn validate_paths_rejects_empty_and_newline_paths() {
        assert!(validate_paths(&["src/main.rs".to_string()]).is_ok());
        assert!(validate_paths(&[]).is_err());
        assert!(validate_paths(&["".to_string()]).is_err());
        assert!(validate_paths(&["a\nb".to_string()]).is_err());
    }

    #[test]
    fn auto_create_candidate_names_are_sanitized_and_suffixed() {
        let base = sanitize_branch_name("My Feature");
        assert_eq!(base, "my-feature");
        // The branch is "<sanitized>-<ts>" and the dir embeds the repo name.
        let repo = sanitize_branch_name("hiveField");
        assert_eq!(repo, "hivefield");
        let dir = format!("{repo}-{base}-12345");
        assert_eq!(dir, "hivefield-my-feature-12345");
        assert_eq!(format!("{base}-12345"), "my-feature-12345");
    }
}
