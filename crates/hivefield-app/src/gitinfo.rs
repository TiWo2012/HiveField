//! Lightweight git status for the status bar and the changes overlay, parsed
//! from `git status --porcelain=v2 --branch`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    Staged,
    Unstaged,
    Untracked,
    Conflicted,
    Renamed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    /// Porcelain X (index) and Y (worktree) status characters.
    pub index: char,
    pub worktree: char,
    pub state: FileState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStat {
    pub path: String,
    pub insertions: u32,
    pub deletions: u32,
}

/// Parse `git diff --numstat` output. Binary entries (`-\t-\tpath`) and
/// malformed lines contribute no line counts but still keep the file entry.
pub fn parse_numstat(text: &str) -> Vec<FileStat> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let mut parts = line.splitn(3, '\t');
        let (Some(ins), Some(del), Some(raw_path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let insertions = ins.parse::<u32>().unwrap_or(0);
        let deletions = del.parse::<u32>().unwrap_or(0);
        let path = numstat_destination(raw_path);
        if !path.is_empty() {
            out.push(FileStat {
                path,
                insertions,
                deletions,
            });
        }
    }
    out
}

/// Extract the destination path from a numstat path field, which may contain
/// rename notation such as `old => new` or `dir/{old => new}.rs`.
pub fn numstat_destination(raw: &str) -> String {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('"') {
        // Quoted paths are tab-delimited in numstat; unescape basic escapes.
        if let Some(end) = rest.rfind('"') {
            let inner = &rest[..end];
            return unquote(&format!("\"{inner}\""));
        }
    }
    if let Some((_, new)) = raw.split_once(" => ") {
        // `dir/{old => new}.rs` -> `dir/new.rs`.
        if let Some(open) = raw.find('{') {
            if let Some(close) = raw.find('}') {
                if open < close {
                    let prefix = &raw[..open];
                    let suffix = &raw[close + 1..];
                    let inside = &raw[open + 1..close];
                    let new_inside = inside
                        .split_once(" => ")
                        .map(|(_, n)| n.trim())
                        .unwrap_or(inside);
                    return format!("{prefix}{new_inside}{suffix}");
                }
            }
        }
        return new.to_string();
    }
    unquote(raw)
}

/// Read `git diff --numstat HEAD` for the repository containing `dir`.
pub fn diff_numstat(dir: &Path) -> Vec<FileStat> {
    let Ok(repo) = require_repo(dir) else {
        return Vec::new();
    };
    if let Ok(out) = git_run(&repo, &["diff", "--numstat", "HEAD"]) {
        return parse_numstat(&out);
    }
    // Unborn branch (or a repo without HEAD): fall back to the index diff.
    git_run(&repo, &["diff", "--numstat", "--cached"])
        .map(|out| parse_numstat(&out))
        .unwrap_or_default()
}

impl ChangedFile {
    pub fn is_untracked(&self) -> bool {
        self.index == '?' && self.worktree == '?'
    }
    pub fn is_conflicted(&self) -> bool {
        self.state == FileState::Conflicted
    }
    /// Path has staged content in the index (including a file with both
    /// staged and unstaged edits).
    pub fn is_staged(&self) -> bool {
        !self.is_conflicted() && !self.is_untracked() && self.index != '.'
    }
    /// Path has unstaged changes in the working tree.
    pub fn is_unstaged(&self) -> bool {
        !self.is_conflicted() && !self.is_untracked() && self.worktree != '.'
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitSummary {
    pub branch: Option<String>,
    pub detached: bool,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub conflicted: u32,
    pub files: Vec<ChangedFile>,
    /// Directory the status was read for (the pane cwd or repo root).
    pub dir: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitCommit {
    /// Full commit hash.
    pub hash: String,
    /// Abbreviated hash (7+ characters).
    pub short_hash: String,
    /// Parent hashes (two or more for a merge commit).
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    /// Committer timestamp, seconds since the Unix epoch.
    pub time: i64,
    pub subject: String,
    /// Decorations such as branch names, tags, and `HEAD`.
    pub refs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitBranch {
    pub name: String,
    pub upstream: Option<String>,
    pub current: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitBranches {
    pub current: Option<String>,
    pub local: Vec<GitBranch>,
    pub remote: Vec<GitBranch>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitDetails {
    pub commits: Vec<GitCommit>,
    pub branches: GitBranches,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteAction {
    Fetch,
    Pull,
    Push,
}

impl RemoteAction {
    pub fn label(self) -> &'static str {
        match self {
            RemoteAction::Fetch => "Fetch",
            RemoteAction::Pull => "Pull",
            RemoteAction::Push => "Push",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

impl ResetMode {
    pub fn flag(self) -> &'static str {
        match self {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            ResetMode::Soft => "soft",
            ResetMode::Mixed => "mixed",
            ResetMode::Hard => "hard",
        }
    }
}

impl GitSummary {
    pub fn changes(&self) -> u32 {
        self.staged + self.unstaged + self.untracked + self.conflicted
    }

    /// Compact label for the status bar, e.g. `main ↑1 ↓2 ±3` or `HEAD (detached)`.
    pub fn label(&self) -> String {
        let mut out = match (&self.branch, self.detached) {
            (Some(b), _) => b.clone(),
            (None, true) => "HEAD (detached)".to_string(),
            (None, false) => "(no branch)".to_string(),
        };
        if self.ahead > 0 {
            out.push_str(&format!(" ↑{}", self.ahead));
        }
        if self.behind > 0 {
            out.push_str(&format!(" ↓{}", self.behind));
        }
        let changes = self.changes();
        if changes > 0 {
            out.push_str(&format!(" ±{changes}"));
        }
        out
    }
}

/// Parse `git status --porcelain=v2 --branch` output.
pub fn parse_status_v2(text: &str) -> GitSummary {
    let mut s = GitSummary::default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# ") {
            let mut parts = rest.splitn(2, ' ');
            let key = parts.next().unwrap_or("");
            let value = parts.next().unwrap_or("").trim();
            match key {
                "branch.head" => {
                    if value == "(detached)" {
                        s.detached = true;
                        s.branch = None;
                    } else if !value.is_empty() {
                        s.branch = Some(value.to_string());
                    }
                }
                "branch.upstream" => {
                    if !value.is_empty() {
                        s.upstream = Some(value.to_string());
                    }
                }
                "branch.ab" => {
                    for token in value.split_whitespace() {
                        if let Some(n) = token.strip_prefix('+') {
                            s.ahead = n.parse().unwrap_or(0);
                        } else if let Some(n) = token.strip_prefix('-') {
                            s.behind = n.parse().unwrap_or(0);
                        }
                    }
                }
                "branch.oid" if value == "(initial)" => {
                    s.detached = false;
                }
                "branch.oid" => {}
                _ => {}
            }
            continue;
        }
        if let Some(path) = line.strip_prefix("? ") {
            s.untracked += 1;
            s.files.push(ChangedFile {
                path: unquote(path),
                index: '?',
                worktree: '?',
                state: FileState::Untracked,
            });
            continue;
        }
        if let Some(path) = line.strip_prefix("! ") {
            let _ = path; // ignored entries are not requested, but tolerate them
            continue;
        }
        let kind = line.chars().next();
        if matches!(kind, Some('1') | Some('2') | Some('u')) {
            let Some(rest) = line.get(2..) else { continue };
            // `1`: XY sub mH mI mW hH hI path  (8 fields, path is last)
            // `2`: XY sub mH mI mW hH hI Xscore path\torigPath (9 fields)
            // `u`: XY sub m1 m2 m3 mW h1 h2 h3 path (9 fields, path last)
            let limit = match kind {
                Some('1') => 8,
                _ => 9,
            };
            let parts: Vec<&str> = rest.splitn(limit, ' ').collect();
            if parts.len() < limit {
                continue;
            }
            let xy = parts[0];
            let mut xy_chars = xy.chars();
            let x = xy_chars.next().unwrap_or('.');
            let y = xy_chars.next().unwrap_or('.');
            let raw_path = parts[limit - 1];
            let path = match kind {
                Some('2') => raw_path.split('\t').next().unwrap_or(raw_path),
                _ => raw_path,
            };
            let path = unquote(path);
            if kind == Some('u') {
                s.conflicted += 1;
                s.files.push(ChangedFile {
                    path,
                    index: x,
                    worktree: y,
                    state: FileState::Conflicted,
                });
                continue;
            }
            let mut any = false;
            if x != '.' {
                s.staged += 1;
                any = true;
            }
            if y != '.' {
                s.unstaged += 1;
                any = true;
            }
            let state = if kind == Some('2') {
                FileState::Renamed
            } else if x != '.' && y == '.' {
                FileState::Staged
            } else if x == '.' && y != '.' {
                FileState::Unstaged
            } else {
                FileState::Staged
            };
            if any {
                s.files.push(ChangedFile {
                    path,
                    index: x,
                    worktree: y,
                    state,
                });
            }
        }
    }
    s
}

fn unquote(path: &str) -> String {
    let p = path.trim();
    if p.len() >= 2 && p.starts_with('"') && p.ends_with('"') {
        let inner = &p[1..p.len() - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('t') => out.push('\t'),
                    Some('n') => out.push('\n'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => out.push(other),
                    None => {}
                }
            } else {
                out.push(c);
            }
        }
        out
    } else {
        p.to_string()
    }
}

/// The directory `git status` should run in for a shell sitting in `dir`: the
/// nearest ancestor that contains a `.git` entry, if any.
pub fn find_repo_dir(dir: &Path) -> Option<PathBuf> {
    let mut cur = Some(dir);
    while let Some(d) = cur {
        if d.join(".git").exists() {
            return Some(d.to_path_buf());
        }
        cur = d.parent();
    }
    None
}

fn git_run(repo: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let out = stdout.trim();
        let err = stderr.trim();
        Ok(match (out.is_empty(), err.is_empty()) {
            (true, true) => String::new(),
            (false, true) => out.to_string(),
            (true, false) => err.to_string(),
            (false, false) => format!("{out}\n{err}"),
        })
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(if !err.is_empty() {
            err
        } else if !out.is_empty() {
            out
        } else {
            format!("git {} failed", args.join(" "))
        })
    }
}

fn require_repo(dir: &Path) -> Result<PathBuf, String> {
    find_repo_dir(dir).ok_or_else(|| "not inside a git repository".to_string())
}

/// Validate a revision or branch name before passing it to git as an argument.
/// Rejects option-looking values and whitespace/control characters so a path
/// or commit string can never become a flag.
pub fn validate_ref(value: &str) -> Result<&str, String> {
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

/// `git add -A` in the repository containing `dir`.
pub fn stage_all(dir: &Path) -> Result<(), String> {
    let repo = require_repo(dir)?;
    git_run(&repo, &["add", "-A"]).map(|_| ())
}

/// Stage the given repo-relative paths.
pub fn stage(dir: &Path, paths: &[String]) -> Result<(), String> {
    validate_paths(paths)?;
    let repo = require_repo(dir)?;
    let mut args = vec!["add", "--"];
    args.extend(paths.iter().map(String::as_str));
    git_run(&repo, &args).map(|_| ())
}

/// Unstage the given repo-relative paths (leaving working-tree changes).
pub fn unstage(dir: &Path, paths: &[String]) -> Result<(), String> {
    validate_paths(paths)?;
    let repo = require_repo(dir)?;
    let mut args = vec!["reset", "HEAD", "--"];
    args.extend(paths.iter().map(String::as_str));
    git_run(&repo, &args).map(|_| ())
}

/// Discard changes to the given paths. Untracked paths are removed with
/// `git clean`; tracked paths are restored from HEAD in both index and working
/// tree (or removed if they did not exist in HEAD). Destructive — callers must
/// confirm first.
pub fn discard(dir: &Path, paths: &[String], untracked: bool) -> Result<(), String> {
    validate_paths(paths)?;
    let repo = require_repo(dir)?;
    if untracked {
        let mut args = vec!["clean", "-fd", "--"];
        args.extend(paths.iter().map(String::as_str));
        return git_run(&repo, &args).map(|_| ());
    }
    let mut args = vec!["restore", "--source=HEAD", "--staged", "--worktree", "--"];
    args.extend(paths.iter().map(String::as_str));
    if git_run(&repo, &args).is_ok() {
        return Ok(());
    }
    // A path that does not exist in HEAD (newly added/staged) cannot be
    // restored: unstage it and remove the working-tree copy instead.
    let mut reset = vec!["reset", "HEAD", "--"];
    reset.extend(paths.iter().map(String::as_str));
    let _ = git_run(&repo, &reset);
    let mut clean = vec!["clean", "-fd", "--"];
    clean.extend(paths.iter().map(String::as_str));
    git_run(&repo, &clean).map(|_| ())
}

/// Stage everything and commit with `message`.
pub fn commit_all(dir: &Path, message: &str) -> Result<String, String> {
    commit(dir, message, true)
}

/// Commit the index, optionally staging every change first.
pub fn commit(dir: &Path, message: &str, stage_all_first: bool) -> Result<String, String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("commit message is empty".into());
    }
    let repo = require_repo(dir)?;
    if stage_all_first {
        git_run(&repo, &["add", "-A"])?;
    }
    let out = git_run(&repo, &["commit", "-m", message])?;
    Ok(out.lines().next().unwrap_or("committed").to_string())
}

/// Discard tracked working-tree and index changes (`git reset --hard HEAD`).
/// Untracked files are left alone on purpose.
pub fn discard_tracked_changes(dir: &Path) -> Result<(), String> {
    let repo = require_repo(dir)?;
    git_run(&repo, &["reset", "--hard", "HEAD"]).map(|_| ())
}

/// Move the current branch to `commit` with `git reset --<mode>`.
pub fn rollback(dir: &Path, commit: &str, mode: ResetMode) -> Result<String, String> {
    let commit = validate_ref(commit)?;
    let repo = require_repo(dir)?;
    git_run(&repo, &["reset", mode.flag(), commit])
}

/// Check out `target`. With `create` a new branch is created (`-b`).
pub fn checkout(dir: &Path, target: &str, create: bool) -> Result<String, String> {
    let target = validate_ref(target)?;
    let repo = require_repo(dir)?;
    if create {
        git_run(&repo, &["checkout", "-b", target])
    } else {
        git_run(&repo, &["checkout", target])
    }
}

/// Check out a remote branch (for example `origin/feature`), creating a local
/// tracking branch when one does not exist yet.
pub fn checkout_remote(dir: &Path, remote_name: &str) -> Result<String, String> {
    let remote = validate_ref(remote_name)?;
    let repo = require_repo(dir)?;
    let local = remote
        .split_once('/')
        .map(|(_, rest)| rest)
        .unwrap_or(remote);
    let local = validate_ref(local)?;
    let local_ref = format!("refs/heads/{local}");
    let exists = git_run(&repo, &["rev-parse", "--verify", "--quiet", &local_ref]).is_ok();
    if exists {
        git_run(&repo, &["checkout", local])
    } else {
        git_run(&repo, &["checkout", "-b", local, "--track", remote])
    }
}

/// Run a network operation (`fetch`, `pull`, or `push`) and return git's
/// output. Pull is fast-forward-only so a diverged branch fails cleanly rather
/// than creating a conflicted merge.
pub fn remote(dir: &Path, action: RemoteAction) -> Result<String, String> {
    let repo = require_repo(dir)?;
    match action {
        RemoteAction::Fetch => git_run(&repo, &["fetch", "--all", "--prune"]),
        RemoteAction::Pull => git_run(&repo, &["pull", "--ff-only"]),
        RemoteAction::Push => {
            let has_upstream = git_run(
                &repo,
                &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
            )
            .is_ok();
            if has_upstream {
                git_run(&repo, &["push"])
            } else {
                let branch = git_run(&repo, &["symbolic-ref", "--short", "-q", "HEAD"])?;
                let branch = branch.trim();
                if branch.is_empty() {
                    return Err("cannot push a detached HEAD".to_string());
                }
                let branch = validate_ref(branch)?.to_string();
                git_run(&repo, &["push", "-u", "origin", &branch])
            }
        }
    }
}

/// Parse `git log` output produced with the `%x1f`/`%x1e` format used by
/// [`read_details`].
pub fn parse_log(out: &str) -> Vec<GitCommit> {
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
        let parents = fields[1].split_whitespace().map(str::to_string).collect();
        let refs = fields[5]
            .split(", ")
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_string)
            .collect();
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

/// Parse `git for-each-ref` output (`full\tshort\tupstream\tHEAD`).
pub fn parse_branches(out: &str, current: Option<String>) -> GitBranches {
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

/// Read recent commits and branch lists for the git panel. Blocking; call
/// from a worker thread.
pub fn read_details(dir: &Path) -> GitDetails {
    let Some(repo) = find_repo_dir(dir) else {
        return GitDetails::default();
    };
    let log_format = "--format=%H%x1f%P%x1f%an%x1f%ae%x1f%ct%x1f%D%x1f%s%x1e";
    let commits = git_run(
        &repo,
        &[
            "log",
            "--date-order",
            "--max-count=150",
            log_format,
            "--all",
        ],
    )
    .map(|out| parse_log(&out))
    .unwrap_or_default();
    let current = git_run(&repo, &["symbolic-ref", "--short", "-q", "HEAD"])
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let branches = git_run(
        &repo,
        &[
            "for-each-ref",
            "--format=%(refname)\t%(refname:short)\t%(upstream:short)\t%(HEAD)",
            "refs/heads",
            "refs/remotes",
        ],
    )
    .map(|out| parse_branches(&out, current.clone()))
    .unwrap_or(GitBranches {
        current,
        local: Vec::new(),
        remote: Vec::new(),
    });
    GitDetails { commits, branches }
}

/// Run `git status` for `dir` (blocking; call from a worker thread). Returns
/// `None` when the directory is not inside a git repository or git fails.
pub fn read_status(dir: &Path) -> Option<GitSummary> {
    let repo = find_repo_dir(dir)?;
    let output = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["status", "--porcelain=v2", "--branch"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut summary = parse_status_v2(&text);
    if summary.branch.is_none() && !summary.detached {
        // Unborn branch: porcelain v2 reports `branch.head <name>` with an
        // initial oid, so reaching here means something unusual; treat the
        // directory as a repo with no branch name rather than "not a repo".
        summary.branch = None;
    }
    summary.dir = Some(repo);
    Some(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# branch.oid 1234567890abcdef1234567890abcdef12345678
# branch.head feature/native
# branch.upstream origin/feature/native
# branch.ab +2 -1
1 M. N... 100644 100644 100644 aaaa bbbb src/main.rs
1 .M N... 100644 100644 100644 aaaa bbbb src/lib.rs
1 MM N... 100644 100644 100644 aaaa bbbb both.txt
1 A. N... 000000 100644 100644 0000 cccc new file.txt
2 R. N... 100755 100644 100644 aaaa bbbb R100 renamed file.rs\told name.rs
? untracked.txt
u UU N... 100644 100644 100644 100644 aaaa bbbb cccc conflict.txt
";

    #[test]
    fn parses_branch_counts_and_files() {
        let s = parse_status_v2(SAMPLE);
        assert_eq!(s.branch.as_deref(), Some("feature/native"));
        assert!(!s.detached);
        assert_eq!(s.upstream.as_deref(), Some("origin/feature/native"));
        assert_eq!((s.ahead, s.behind), (2, 1));
        // staged: M., MM, A., R. = 4 ; unstaged: .M, MM = 2 ; untracked 1 ; conflicted 1
        assert_eq!(
            (s.staged, s.unstaged, s.untracked, s.conflicted),
            (4, 2, 1, 1)
        );
        assert_eq!(s.changes(), 8);
        // `both.txt` counts once as staged and once as unstaged, so there are
        // 7 distinct files.
        assert_eq!(s.files.len(), 7);
        assert_eq!(
            s.files[0],
            ChangedFile {
                path: "src/main.rs".into(),
                index: 'M',
                worktree: '.',
                state: FileState::Staged
            }
        );
        assert_eq!(s.files[1].state, FileState::Unstaged);
        // Paths with spaces survive.
        assert_eq!(s.files[3].path, "new file.txt");
        assert_eq!(s.files[4].path, "renamed file.rs");
        assert_eq!(s.files[4].state, FileState::Renamed);
        assert_eq!(s.files[5].state, FileState::Untracked);
        assert_eq!(s.files[6].state, FileState::Conflicted);
    }

    #[test]
    fn label_formats_branch_ahead_behind_and_changes() {
        let s = parse_status_v2(SAMPLE);
        assert_eq!(s.label(), "feature/native ↑2 ↓1 ±8");
        let clean = parse_status_v2("# branch.head main\n");
        assert_eq!(clean.label(), "main");
        assert_eq!(clean.changes(), 0);
    }

    #[test]
    fn detached_and_empty_outputs() {
        let s = parse_status_v2("# branch.oid abc\n# branch.head (detached)\n");
        assert!(s.detached);
        assert_eq!(s.branch, None);
        assert_eq!(s.label(), "HEAD (detached)");
        // Empty repo with an unborn branch.
        let s = parse_status_v2("# branch.oid (initial)\n# branch.head main\n");
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert!(!s.detached);
        // Garbage and ignored lines are tolerated.
        let s = parse_status_v2("! ignored.txt\nnot a status line\n# branch.weird x\n");
        assert_eq!(s.files.len(), 0);
        assert_eq!(s.changes(), 0);
    }

    #[test]
    fn quoted_paths_are_unescaped() {
        let s = parse_status_v2("? \"tab\\there.txt\"\n");
        assert_eq!(s.files[0].path, "tab\there.txt");
    }

    #[test]
    fn find_repo_dir_walks_up_to_git() {
        let root = std::env::temp_dir().join(format!("hivefield-git-test-{}", std::process::id()));
        let nested = root.join("a").join("b");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&nested).unwrap();
        assert_eq!(find_repo_dir(&nested), None);
        std::fs::create_dir_all(root.join(".git")).unwrap();
        assert_eq!(find_repo_dir(&nested), Some(root.clone()));
        assert_eq!(find_repo_dir(&root), Some(root.clone()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_status_from_a_real_repository_when_git_is_installed() {
        let root = std::env::temp_dir().join(format!("hivefield-git-real-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
        };
        let Ok(init) = git(&["init", "-q", "-b", "main"]) else {
            return;
        };
        if !init.success() {
            return;
        }
        let _ = git(&["config", "user.email", "test@example.com"]);
        let _ = git(&["config", "user.name", "Test"]);
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        assert_eq!(read_status(&root).unwrap().changes(), 1, "untracked file");
        let _ = git(&["add", "a.txt"]);
        let s = read_status(&root).unwrap();
        assert_eq!(s.staged, 1);
        assert_eq!(s.files[0].path, "a.txt");
        let _ = git(&["commit", "-q", "-m", "init"]);
        std::fs::write(root.join("a.txt"), "two\n").unwrap();
        let s = read_status(&root).unwrap();
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.unstaged, 1);
        assert_eq!(s.files[0].state, FileState::Unstaged);
        // Non-repo directories return None.
        let outside =
            std::env::temp_dir().join(format!("hivefield-git-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&outside).unwrap();
        // (Only assert when the temp dir isn't itself inside a repository.)
        if find_repo_dir(&outside).is_none() {
            assert!(read_status(&outside).is_none());
        }
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn git_actions_stage_commit_and_discard_in_a_real_repository() {
        let root =
            std::env::temp_dir().join(format!("hivefield-git-actions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let run = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
        };
        let Ok(init) = run(&["init", "-q", "-b", "main"]) else {
            return;
        };
        if !init.success() {
            return;
        }
        let _ = run(&["config", "user.email", "test@example.com"]);
        let _ = run(&["config", "user.name", "Test"]);
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        assert!(commit_all(&root, "   ").is_err(), "empty message rejected");
        let summary = commit_all(&root, "initial commit").unwrap();
        assert!(summary.contains("initial") || !summary.is_empty());
        assert_eq!(read_status(&root).unwrap().changes(), 0);
        // Modify a tracked file, stage it, then commit again.
        std::fs::write(root.join("a.txt"), "two\n").unwrap();
        stage_all(&root).unwrap();
        let s = read_status(&root).unwrap();
        assert_eq!((s.staged, s.unstaged), (1, 0));
        commit_all(&root, "second").unwrap();
        // Modify and discard -> file back to committed content; untracked kept.
        std::fs::write(root.join("a.txt"), "three\n").unwrap();
        std::fs::write(root.join("untracked.txt"), "keep\n").unwrap();
        discard_tracked_changes(&root).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).unwrap(),
            "two\n"
        );
        assert!(root.join("untracked.txt").exists());
        // Outside a repository the actions report an error.
        let outside =
            std::env::temp_dir().join(format!("hivefield-git-actions-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&outside).unwrap();
        if find_repo_dir(&outside).is_none() {
            assert!(stage_all(&outside).is_err());
            assert!(commit_all(&outside, "x").is_err());
        }
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn parses_numstat_entries_and_rename_paths() {
        let text = "12\t3\tsrc/main.rs\n-\t-\tassets/logo.png\n5\t0\tdir/{old => new}.rs\n2\t1\told name.txt => new name.txt\n";
        let stats = parse_numstat(text);
        assert_eq!(stats.len(), 4);
        assert_eq!(
            stats[0],
            FileStat {
                path: "src/main.rs".into(),
                insertions: 12,
                deletions: 3
            }
        );
        assert_eq!(
            stats[1],
            FileStat {
                path: "assets/logo.png".into(),
                insertions: 0,
                deletions: 0
            }
        );
        assert_eq!(stats[2].path, "dir/new.rs");
        assert_eq!(stats[3].path, "new name.txt");
        assert_eq!(numstat_destination("a/{b => c}/d.txt"), "a/c/d.txt");
    }

    #[test]
    fn parses_log_and_branches() {
        let log = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\x1fbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\x1fAda\x1fada@example.com\x1f1700000000\x1fHEAD -> main, tag: v1\x1fMerge thing\x1ebbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\x1f\x1fAda\x1fada@example.com\x1f1699990000\x1f\x1fInitial\x1e";
        let commits = parse_log(log);
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].short_hash, "aaaaaaa");
        assert_eq!(
            commits[0].parents,
            vec!["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"]
        );
        assert_eq!(commits[0].refs, vec!["HEAD -> main", "tag: v1"]);
        assert_eq!(commits[0].subject, "Merge thing");
        assert!(commits[1].parents.is_empty());
        let branches = parse_branches(
            "refs/heads/main\tmain\torigin/main\t*\nrefs/heads/feature/x\tfeature/x\t\t \nrefs/remotes/origin/HEAD\torigin/HEAD\t\t \nrefs/remotes/origin/main\torigin/main\t\t \n",
            Some("main".into()),
        );
        assert_eq!(branches.current.as_deref(), Some("main"));
        assert_eq!(branches.local.len(), 2);
        assert!(branches.local[0].current);
        assert_eq!(branches.local[0].upstream.as_deref(), Some("origin/main"));
        assert_eq!(branches.remote.len(), 1);
        assert_eq!(branches.remote[0].name, "origin/main");
    }

    #[test]
    fn validates_refs_and_paths() {
        assert!(validate_ref("feature/x").is_ok());
        assert!(validate_ref("--force").is_err());
        assert!(validate_ref("a..b").is_err());
        assert!(validate_ref("bad name").is_err());
        assert!(validate_paths(&[]).is_err());
        assert!(validate_paths(&["a.txt".into()]).is_ok());
        assert!(validate_paths(&["a\nb".into()]).is_err());
    }

    #[test]
    fn per_file_branch_rollback_and_remote_actions_in_a_real_repository() {
        let base = std::env::temp_dir().join(format!("hivefield-git-ops-{}", std::process::id()));
        let root = base.join("repo");
        let remote_dir = base.join("remote.git");
        let other = base.join("other");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&root).unwrap();
        let run_in = |dir: &std::path::Path, args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .output()
        };
        let Ok(init) = run_in(&root, &["init", "-q", "-b", "main"]) else {
            return;
        };
        if !init.status.success() {
            return;
        }
        let _ = run_in(&root, &["config", "user.email", "test@example.com"]);
        let _ = run_in(&root, &["config", "user.name", "Test"]);
        std::fs::write(root.join("a.txt"), "a1\n").unwrap();
        std::fs::write(root.join("b.txt"), "b1\n").unwrap();
        commit_all(&root, "init").unwrap();
        let first = String::from_utf8_lossy(&run_in(&root, &["rev-parse", "HEAD"]).unwrap().stdout)
            .trim()
            .to_string();
        let details = read_details(&root);
        assert_eq!(details.commits.len(), 1);
        assert_eq!(details.branches.local.len(), 1);
        assert!(details.branches.local[0].current);

        std::fs::write(root.join("a.txt"), "a2\n").unwrap();
        std::fs::write(root.join("b.txt"), "b2\n").unwrap();
        stage(&root, &["a.txt".into()]).unwrap();
        let s = read_status(&root).unwrap();
        assert_eq!((s.staged, s.unstaged), (1, 1));
        unstage(&root, &["a.txt".into()]).unwrap();
        let s = read_status(&root).unwrap();
        assert_eq!((s.staged, s.unstaged), (0, 2));
        discard(&root, &["a.txt".into()], false).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "a1\n");
        assert_eq!(std::fs::read_to_string(root.join("b.txt")).unwrap(), "b2\n");
        std::fs::write(root.join("new.txt"), "x\n").unwrap();
        discard(&root, &["new.txt".into()], true).unwrap();
        assert!(!root.join("new.txt").exists());

        checkout(&root, "feature", true).unwrap();
        assert_eq!(
            read_status(&root).unwrap().branch.as_deref(),
            Some("feature")
        );
        checkout(&root, "main", false).unwrap();
        commit_all(&root, "second").unwrap();
        let second =
            String::from_utf8_lossy(&run_in(&root, &["rev-parse", "HEAD"]).unwrap().stdout)
                .trim()
                .to_string();
        assert_ne!(second, first);
        rollback(&root, &first, ResetMode::Soft).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("b.txt")).unwrap(), "b2\n");
        rollback(&root, &first, ResetMode::Hard).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("b.txt")).unwrap(), "b1\n");
        let head = String::from_utf8_lossy(&run_in(&root, &["rev-parse", "HEAD"]).unwrap().stdout)
            .trim()
            .to_string();
        assert_eq!(head, first);

        std::fs::create_dir_all(&remote_dir).unwrap();
        if !run_in(&remote_dir, &["init", "--bare", "-q"])
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            let _ = std::fs::remove_dir_all(&base);
            return;
        }
        let _ = run_in(&remote_dir, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        let remote_path = remote_dir.to_string_lossy().into_owned();
        let _ = run_in(&root, &["remote", "add", "origin", &remote_path]);
        remote(&root, RemoteAction::Push).unwrap();
        let push_ref = run_in(&remote_dir, &["rev-parse", "--verify", "refs/heads/main"]).unwrap();
        assert!(push_ref.status.success(), "first push publishes the branch");

        let Ok(clone) = run_in(
            &base,
            &[
                "clone",
                "-q",
                &remote_path,
                other.to_string_lossy().as_ref(),
            ],
        ) else {
            let _ = std::fs::remove_dir_all(&base);
            return;
        };
        if clone.status.success() {
            let _ = run_in(&other, &["config", "user.email", "test@example.com"]);
            let _ = run_in(&other, &["config", "user.name", "Test"]);
            std::fs::write(other.join("b.txt"), "from-other\n").unwrap();
            let _ = run_in(&other, &["commit", "-q", "-am", "remote change"]);
            let _ = run_in(&other, &["push", "-q", "origin", "main"]);
            remote(&root, RemoteAction::Fetch).unwrap();
            let s = read_status(&root).unwrap();
            assert!(s.behind >= 1);
            remote(&root, RemoteAction::Pull).unwrap();
            assert_eq!(
                std::fs::read_to_string(root.join("b.txt")).unwrap(),
                "from-other\n"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
