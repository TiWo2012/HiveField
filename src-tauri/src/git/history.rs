use std::path::Path;

use serde::Serialize;

use super::git_stdout;
use super::worktrees::repo_root;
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
/// Read the most recent commits for the graph, newest first.
pub(crate) fn log(dir: &Path, limit: usize) -> Vec<GitCommit> {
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

pub(crate) fn parse_log(out: &str) -> Vec<GitCommit> {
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
pub(crate) fn branches(dir: &Path) -> GitBranches {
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
