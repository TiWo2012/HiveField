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
        let (Some(ins), Some(del), Some(raw_path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let insertions = ins.parse::<u32>().unwrap_or(0);
        let deletions = del.parse::<u32>().unwrap_or(0);
        let path = numstat_destination(raw_path);
        if !path.is_empty() {
            out.push(FileStat { path, insertions, deletions });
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
                    let new_inside = inside.split_once(" => ").map(|(_, n)| n.trim()).unwrap_or(inside);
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
    let Ok(repo) = require_repo(dir) else { return Vec::new() };
    if let Ok(out) = git_run(&repo, &["diff", "--numstat", "HEAD"]) {
        return parse_numstat(&out);
    }
    // Unborn branch (or a repo without HEAD): fall back to the index diff.
    git_run(&repo, &["diff", "--numstat", "--cached"]).map(|out| parse_numstat(&out)).unwrap_or_default()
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
                "branch.oid" => {
                    if value == "(initial)" {
                        s.detached = false;
                    }
                }
                _ => {}
            }
            continue;
        }
        if let Some(path) = line.strip_prefix("? ") {
            s.untracked += 1;
            s.files.push(ChangedFile { path: unquote(path), index: '?', worktree: '?', state: FileState::Untracked });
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
                s.files.push(ChangedFile { path, index: x, worktree: y, state: FileState::Conflicted });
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
                s.files.push(ChangedFile { path, index: x, worktree: y, state });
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
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(if !err.is_empty() { err } else if !out.is_empty() { out } else { format!("git {} failed", args.join(" ")) })
    }
}

fn require_repo(dir: &Path) -> Result<PathBuf, String> {
    find_repo_dir(dir).ok_or_else(|| "not inside a git repository".to_string())
}

/// `git add -A` in the repository containing `dir`.
pub fn stage_all(dir: &Path) -> Result<(), String> {
    let repo = require_repo(dir)?;
    git_run(&repo, &["add", "-A"]).map(|_| ())
}

/// Stage everything and commit with `message`.
pub fn commit_all(dir: &Path, message: &str) -> Result<String, String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("commit message is empty".into());
    }
    let repo = require_repo(dir)?;
    git_run(&repo, &["add", "-A"])?;
    let out = git_run(&repo, &["commit", "-m", message])?;
    Ok(out.lines().next().unwrap_or("committed").to_string())
}

/// Discard tracked working-tree and index changes (`git reset --hard HEAD`).
/// Untracked files are left alone on purpose.
pub fn discard_tracked_changes(dir: &Path) -> Result<(), String> {
    let repo = require_repo(dir)?;
    git_run(&repo, &["reset", "--hard", "HEAD"]).map(|_| ())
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
        assert_eq!((s.staged, s.unstaged, s.untracked, s.conflicted), (4, 2, 1, 1));
        assert_eq!(s.changes(), 8);
        // `both.txt` counts once as staged and once as unstaged, so there are
        // 7 distinct files.
        assert_eq!(s.files.len(), 7);
        assert_eq!(s.files[0], ChangedFile { path: "src/main.rs".into(), index: 'M', worktree: '.', state: FileState::Staged });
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
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(&root).args(args).stdout(Stdio::null()).stderr(Stdio::null()).status();
        let Ok(init) = git(&["init", "-q", "-b", "main"]) else { return };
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
        let outside = std::env::temp_dir().join(format!("hivefield-git-none-{}", std::process::id()));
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
        let root = std::env::temp_dir().join(format!("hivefield-git-actions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let run = |args: &[&str]| Command::new("git").arg("-C").arg(&root).args(args).stdout(Stdio::null()).stderr(Stdio::null()).status();
        let Ok(init) = run(&["init", "-q", "-b", "main"]) else { return };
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
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "two\n");
        assert!(root.join("untracked.txt").exists());
        // Outside a repository the actions report an error.
        let outside = std::env::temp_dir().join(format!("hivefield-git-actions-none-{}", std::process::id()));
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
        assert_eq!(stats[0], FileStat { path: "src/main.rs".into(), insertions: 12, deletions: 3 });
        assert_eq!(stats[1], FileStat { path: "assets/logo.png".into(), insertions: 0, deletions: 0 });
        assert_eq!(stats[2].path, "dir/new.rs");
        assert_eq!(stats[3].path, "new name.txt");
        assert_eq!(numstat_destination("a/{b => c}/d.txt"), "a/c/d.txt");
    }
}
