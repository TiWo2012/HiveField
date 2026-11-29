use std::path::Path;

use serde::Serialize;

use super::git_stdout;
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
pub(crate) fn head_commit(dir: &Path) -> Option<String> {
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
pub(crate) fn diff_summary(dir: &Path, base: &str) -> Option<DiffSummary> {
    let numstat = git_stdout(dir, &["diff", "--numstat", base])?;
    Some(parse_numstat(&numstat))
}

/// Sum `git diff --numstat` output into a [`DiffSummary`]. Each non-empty
/// line is `\`<added>\t<deleted>\t<path>``; binary files report `-` for their
/// counts and are only counted in `changed`.
pub(crate) fn parse_numstat(numstat: &str) -> DiffSummary {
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
