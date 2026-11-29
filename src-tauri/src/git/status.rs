use std::path::Path;

use serde::Serialize;

use super::diff::head_commit;
use super::git_stdout;
use super::worktrees::repo_root;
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
/// Read the working tree status of the repo containing `dir`. Never errors:
/// not being in a repo yields an empty [`GitStatus`].
pub(crate) fn status(dir: &Path) -> GitStatus {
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

pub(crate) struct ParsedStatus {
    pub(crate) staged: Vec<GitFile>,
    pub(crate) unstaged: Vec<GitFile>,
    pub(crate) untracked: Vec<GitFile>,
    pub(crate) conflicted: Vec<GitFile>,
}

/// Split `git status --porcelain=v1 -z` output into the sidebar's groups.
///
/// The NUL-delimited format avoids git's path quoting: renames/copies emit the
/// new path first followed by a second NUL-delimited original path, which is
/// consumed here so it isn't mistaken for a separate entry.
pub(crate) fn parse_status(porcelain: &str) -> ParsedStatus {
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
pub(crate) fn is_conflict(status: &str) -> bool {
    matches!(status, "DD" | "AU" | "UD" | "UA" | "DU" | "AA" | "UU")
}
