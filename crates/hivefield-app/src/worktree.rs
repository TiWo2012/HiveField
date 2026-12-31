//! Throwaway git worktrees for isolated coding-agent sessions.
//!
//! When an agent with `worktree: true` is launched from a pane sitting inside
//! a git repository, a detached worktree is created directly under the base
//! dir (default `/tmp`) named `<repo-name>-<HHMM>-<DD>-<adjective>-<animal>`,
//! and the agent is spawned there. Existing paths are never reused or
//! overwritten; a fresh adjective/animal pair is picked until the path is free.
//!
//! On pane close the worktree is removed with `git worktree remove --force`.
//! If the worktree still had uncommitted changes they are discarded; the
//! removal reports that so the caller can toast/log it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::DEFAULT_WORKTREE_BASE_DIR;
use crate::gitinfo::{self, FileState};

/// Legacy subdirectories used by earlier builds.
const LEGACY_DIRS: [&str; 2] = ["hivefield-worktrees", "worktrees"];

const ADJECTIVES: [&str; 32] = [
    "amber", "brave", "calm", "clever", "crisp", "eager", "fancy", "gentle", "glad", "golden",
    "happy", "humble", "jolly", "keen", "lively", "lucky", "mellow", "merry", "misty", "nimble",
    "noble", "plucky", "proud", "quick", "quiet", "rapid", "shiny", "silent", "smooth", "sunny",
    "swift", "witty",
];
const ANIMALS: [&str; 32] = [
    "badger", "beaver", "crane", "deer", "dingo", "dolphin", "eagle", "falcon", "ferret", "fox",
    "gecko", "heron", "ibex", "koala", "lemur", "lynx", "marten", "moose", "otter", "owl", "panda",
    "puffin", "quail", "rabbit", "raven", "seal", "shark", "sloth", "sparrow", "tiger", "walrus",
    "wombat",
];

/// Sanitized directory name for a repository path, shared by worktree names
/// and collision checks.
fn is_managed_name(name: &str) -> bool {
    // `<repo>-<HHMM>-<DD>-<adjective>-<animal>` where repo itself may contain
    // hyphens, so match from the right.
    let mut parts: Vec<&str> = name.rsplitn(5, '-').collect();
    if parts.len() != 5 {
        return false;
    }
    let animal = parts.remove(0);
    let adjective = parts.remove(0);
    let day = parts.remove(0);
    let hm = parts.remove(0);
    let repo = parts.remove(0);
    !repo.is_empty()
        && hm.len() == 4
        && hm.bytes().all(|b| b.is_ascii_digit())
        && day.len() == 2
        && day.bytes().all(|b| b.is_ascii_digit())
        && ANIMALS.contains(&animal)
        && ADJECTIVES.contains(&adjective)
}

/// Safe directory component for a repository path.
pub fn repo_dir_name(repo: &Path) -> String {
    let raw = repo
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("repo");
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            out.push(c);
        } else {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "repo".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Resolve the configured worktree base directory, expanding `~` and falling
/// back to `/tmp` when blank.
pub fn resolve_base_dir(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return PathBuf::from(DEFAULT_WORKTREE_BASE_DIR);
    }
    if trimmed == "~" {
        return dirs::home_dir().unwrap_or_else(|| PathBuf::from(DEFAULT_WORKTREE_BASE_DIR));
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

static NAME_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Current local time as `HHMM-DD`, falling back to UTC if `date` is missing.
pub fn now_timestamp() -> String {
    if let Ok(output) = Command::new("date")
        .arg("+%H%M-%d")
        .stdin(Stdio::null())
        .output()
    {
        if output.status.success() {
            let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if s.len() == 7
                && s.as_bytes()[4] == b'-'
                && s.bytes().filter(|b| *b != b'-').all(|b| b.is_ascii_digit())
            {
                return s;
            }
        }
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (hh, mm) = (rem / 3600, (rem % 3600) / 60);
    // Civil-ish day-of-month approximation for the fallback only.
    let day = (days % 31) + 1;
    format!("{hh:02}{mm:02}-{day:02}")
}

/// Pure candidate path for a worktree, given timestamp and adjective/animal.
pub fn worktree_path(
    base_dir: &Path,
    repo: &Path,
    timestamp: &str,
    adjective: &str,
    animal: &str,
) -> PathBuf {
    base_dir.join(format!(
        "{}-{timestamp}-{adjective}-{animal}",
        repo_dir_name(repo)
    ))
}

/// Pick a fresh worktree path under `base_dir`, checking the filesystem and
/// re-rolling the adjective/animal pair until no existing path is reused.
pub fn allocate_worktree_path(base_dir: &Path, repo: &Path, timestamp: &str) -> PathBuf {
    // If launched from inside an existing worktree, name the new worktree
    // after the main repository rather than appending the worktree's own
    // generated name over and over.
    let resolved = resolve_main_repo(repo).unwrap_or_else(|| repo.to_path_buf());
    let repo = resolved.as_path();
    loop {
        let mut seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        seed ^= (std::process::id() as u64).rotate_left(17)
            ^ NAME_COUNTER
                .fetch_add(1, Ordering::Relaxed)
                .wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let adjective = ADJECTIVES[(seed as usize) % ADJECTIVES.len()];
        let animal = ANIMALS[((seed >> 32) as usize) % ANIMALS.len()];
        let path = worktree_path(base_dir, repo, timestamp, adjective, animal);
        if !path.exists() {
            return path;
        }
    }
}

/// Create a detached worktree of `repo` at `path` (`git worktree add --detach
/// <path> HEAD`). Refuses to overwrite an existing path.
pub fn create_worktree(repo: &Path, path: &Path) -> Result<(), String> {
    if path.exists() {
        return Err(format!("worktree path already exists: {}", path.display()));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["worktree", "add", "--detach"])
        .arg(path)
        .arg("HEAD")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr.trim();
        let msg = if msg.is_empty() {
            "git worktree add failed".to_string()
        } else {
            msg.lines().last().unwrap_or(msg).to_string()
        };
        cleanup_empty_parent(path);
        return Err(msg);
    }
    if !path.is_dir() {
        return Err(format!("git did not create {}", path.display()));
    }
    Ok(())
}

/// Resolve the main worktree root from any directory inside a repository,
/// including a linked worktree. Returns `None` outside git or when git fails.
fn main_repo_for(from: &Path) -> Option<PathBuf> {
    if !from.exists() {
        return None;
    }
    let output = Command::new("git")
        .arg("-C")
        .arg(from)
        .args(["rev-parse", "--git-common-dir"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        return None;
    }
    let raw = PathBuf::from(raw);
    let common = if raw.is_absolute() {
        raw
    } else {
        from.join(raw)
    };
    let common = common.canonicalize().unwrap_or(common);
    if common.file_name().and_then(|s| s.to_str()) != Some(".git") {
        return None;
    }
    let repo = common.parent()?.to_path_buf();
    repo.is_dir().then_some(repo)
}

/// Resolve the main repository root for a path inside the repository,
/// including a linked worktree. Returns `None` outside git or when git fails.
pub fn resolve_main_repo(from: &Path) -> Option<PathBuf> {
    main_repo_for(from)
}

/// Prefer the target worktree's own link to the main repository so a pane
/// whose parent worktree was already deleted can still be cleaned up.
fn resolve_repo(repo: &Path, path: &Path) -> PathBuf {
    main_repo_for(path)
        .or_else(|| main_repo_for(repo))
        .unwrap_or_else(|| repo.to_path_buf())
}

/// Only directories directly under one of our worktree roots may be
/// force-deleted, and never if they are really a main repository or contain
/// the process's current directory.
fn safe_to_force_delete(path: &Path, repo: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let parent_name = parent.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let legacy = LEGACY_DIRS.contains(&parent_name);
    if !legacy && !is_managed_name(name) {
        return false;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return false;
    }
    // A `.git` directory means this is a main repository, not a linked worktree.
    if path.join(".git").is_dir() {
        return false;
    }
    // Only a linked worktree may live directly in `/tmp` (or another base).
    if !legacy && !path.join(".git").is_file() {
        return false;
    }
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let repo_canonical = repo.canonicalize().unwrap_or_else(|_| repo.to_path_buf());
    if canonical == repo_canonical || repo_canonical.starts_with(&canonical) {
        return false;
    }
    if let Ok(cwd) = std::env::current_dir() {
        let cwd = cwd.canonicalize().unwrap_or(cwd);
        if cwd == canonical || cwd.starts_with(&canonical) {
            return false;
        }
    }
    true
}

/// Remove a worktree with `--force` and prune empty parent directories.
/// Returns `Ok(true)` when the worktree had uncommitted changes that were
/// discarded, `Ok(false)` when it was clean.
pub fn remove_worktree(repo: &Path, path: &Path) -> Result<bool, String> {
    let repo = resolve_repo(repo, path);
    if !path.exists() {
        let _ = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["worktree", "prune"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        cleanup_empty_parent(path);
        return Ok(false);
    }
    let dirty = worktree_is_dirty(path);
    let output = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["worktree", "remove", "--force"])
        .arg(path)
        .stdin(Stdio::null())
        .output();
    let removed = match output {
        Ok(o) if o.status.success() => true,
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
            log::warn!("git worktree remove {} failed: {stderr}", path.display());
            false
        }
        Err(e) => {
            log::warn!("could not run git worktree remove {}: {e}", path.display());
            false
        }
    };
    if !removed && path.exists() {
        if !safe_to_force_delete(path, &repo) {
            return Err(format!("refusing to force-delete {}", path.display()));
        }
        // Stale worktree directory (e.g. git bookkeeping was already pruned):
        // force-delete it, then let git prune its bookkeeping.
        std::fs::remove_dir_all(path)
            .map_err(|e| format!("could not remove {}: {e}", path.display()))?;
        let _ = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["worktree", "prune"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if path.exists() {
            return Err(format!("could not remove {}", path.display()));
        }
    }
    cleanup_empty_parent(path);
    Ok(dirty)
}

/// Whether a worktree has uncommitted tracked/untracked changes.
pub fn worktree_is_dirty(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["status", "--porcelain"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| o.status.success() && !o.stdout.iter().all(|b| b.is_ascii_whitespace()))
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Worktree review / land flow
// ---------------------------------------------------------------------------

/// One changed file inside a worktree, with its line delta when available.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeFile {
    /// Git status glyph: `M`, `A`, `D`, `R`, `?` or `U`.
    pub status: String,
    pub path: String,
    pub insertions: u32,
    pub deletions: u32,
}

/// Full review state for a throwaway worktree: cleanliness, changed files,
/// diff stats and how many commits it has ahead of the main checkout.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeStatus {
    pub path: PathBuf,
    pub repo: PathBuf,
    pub name: String,
    pub exists: bool,
    pub stale: bool,
    pub dirty: bool,
    pub kept: bool,
    pub files: Vec<WorktreeFile>,
    pub insertions: u32,
    pub deletions: u32,
    pub commits: u32,
    pub branch: Option<String>,
    pub head: Option<String>,
}

impl WorktreeStatus {
    pub fn file_count(&self) -> u32 {
        self.files.len() as u32
    }

    /// Compact diff summary, e.g. `+12 -3 · 2 files`.
    pub fn stats_label(&self) -> String {
        let files = self.file_count();
        let mut out = String::new();
        if self.insertions > 0 || self.deletions > 0 {
            out.push_str(&format!("+{} -{}", self.insertions, self.deletions));
        }
        if files > 0 {
            if !out.is_empty() {
                out.push_str(" · ");
            }
            out.push_str(&format!(
                "{files} file{}",
                if files == 1 { "" } else { "s" }
            ));
        }
        if out.is_empty() {
            if self.stale {
                "stale".to_string()
            } else if self.commits > 0 {
                format!(
                    "{} commit{}",
                    self.commits,
                    if self.commits == 1 { "" } else { "s" }
                )
            } else {
                "clean".to_string()
            }
        } else if self.commits > 0 {
            out.push_str(&format!(" · ↑{}", self.commits));
            out
        } else {
            out
        }
    }

    /// Short label rendered in the sidebar badge.
    pub fn badge_label(&self) -> String {
        let mut out = String::from("⎇ ");
        if self.stale {
            out.push_str("stale");
            return out;
        }
        out.push_str(&self.stats_label());
        if self.kept {
            out.push_str(" · kept");
        }
        out
    }

    /// Plain-text summary used by reviews, prompts and API responses.
    #[allow(dead_code)]
    pub fn review_summary(&self) -> String {
        let mut lines = Vec::new();
        lines.push(format!("Worktree: {}", self.name));
        lines.push(format!("Path: {}", self.path.display()));
        lines.push(format!("Repository: {}", self.repo.display()));
        if self.stale {
            lines.push("State: stale (directory missing or git metadata broken)".to_string());
        } else if self.dirty {
            lines.push(format!("State: dirty · {}", self.stats_label()));
        } else if self.commits > 0 {
            lines.push(format!("State: {} commit(s) ahead · clean", self.commits));
        } else {
            lines.push("State: clean".to_string());
        }
        if self.kept {
            lines.push("Kept: pane close will keep this worktree".to_string());
        }
        for f in &self.files {
            lines.push(format!(
                "  {} {} (+{} -{})",
                f.status, f.path, f.insertions, f.deletions
            ));
        }
        lines.join("\n")
    }
}

/// How a pane closed / worktree cleanup ended; included in close toasts and
/// API close responses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseOutcome {
    pub path: PathBuf,
    pub name: String,
    pub removed: bool,
    pub kept: bool,
    pub dirty: bool,
    pub stale: bool,
    pub discarded_changes: bool,
    pub reason: String,
}

impl CloseOutcome {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "path": self.path.display().to_string(),
            "name": self.name,
            "removed": self.removed,
            "kept": self.kept,
            "dirty": self.dirty,
            "stale": self.stale,
            "discarded_changes": self.discarded_changes,
            "reason": self.reason,
        })
    }
}

/// Result of landing a worktree's commits into the main checkout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LandResult {
    pub commits: u32,
    pub committed_dirty: bool,
    pub removed: bool,
    pub summary: String,
}

fn git_stdout(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("git {} failed", args.join(" "))
        } else {
            err
        })
    }
}

fn count_untracked_lines(path: &Path) -> u32 {
    let Ok(bytes) = std::fs::read(path) else {
        return 0;
    };
    if bytes.is_empty() {
        return 0;
    }
    if bytes.contains(&0) {
        return 0;
    }
    let newlines = bytes.iter().filter(|b| **b == b'\n').count() as u32;
    if bytes.last() == Some(&b'\n') {
        newlines
    } else {
        newlines + 1
    }
}

fn file_status_glyph(file: &gitinfo::ChangedFile) -> String {
    match file.state {
        FileState::Untracked => "?".to_string(),
        FileState::Conflicted => "U".to_string(),
        FileState::Renamed => "R".to_string(),
        FileState::Staged => file.index.to_string(),
        FileState::Unstaged => file.worktree.to_string(),
    }
}

/// Inspect a worktree synchronously (call from a worker thread when possible).
/// Missing directories, broken `.git` links and directories where git status
/// fails are reported as `stale` instead of erroring.
pub fn inspect_worktree(repo: &Path, path: &Path) -> WorktreeStatus {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("worktree")
        .to_string();
    let resolved_repo = resolve_repo(repo, path);
    let mut status = WorktreeStatus {
        path: path.to_path_buf(),
        repo: resolved_repo,
        name,
        ..Default::default()
    };
    if !path.is_dir() {
        status.exists = false;
        status.stale = true;
        return status;
    }
    status.exists = true;
    let inside = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["rev-parse", "--is-inside-work-tree"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !inside {
        status.stale = true;
        return status;
    }
    let Some(summary) = gitinfo::read_status(path) else {
        status.stale = true;
        return status;
    };
    status.branch = summary.branch.clone();
    status.dirty = summary.changes() > 0;

    let mut numstat: HashMap<String, (u32, u32)> = HashMap::new();
    for stat in gitinfo::diff_numstat(path) {
        numstat.insert(stat.path, (stat.insertions, stat.deletions));
    }
    for file in &summary.files {
        let (insertions, deletions) = if file.state == FileState::Untracked {
            (count_untracked_lines(&path.join(&file.path)), 0)
        } else {
            numstat.remove(&file.path).unwrap_or((0, 0))
        };
        status.insertions += insertions;
        status.deletions += deletions;
        status.files.push(WorktreeFile {
            status: file_status_glyph(file),
            path: file.path.clone(),
            insertions,
            deletions,
        });
    }
    if status.files.is_empty() {
        status.dirty = false;
    }
    status.head = git_stdout(path, &["rev-parse", "HEAD"]).ok();
    if let (Some(head), Ok(main_head)) = (
        &status.head,
        git_stdout(&status.repo, &["rev-parse", "HEAD"]),
    ) {
        if *head != main_head {
            if let Ok(count) = git_stdout(
                path,
                &["rev-list", "--count", &format!("{main_head}..{head}")],
            ) {
                status.commits = count.parse().unwrap_or(0);
            }
        }
    }
    status
}

/// Commit all changes in a worktree (`git add -A && git commit -m`).
pub fn commit_worktree(repo: &Path, path: &Path, message: &str) -> Result<String, String> {
    if !path.is_dir() {
        return Err(format!("worktree no longer exists: {}", path.display()));
    }
    let _ = resolve_repo(repo, path);
    gitinfo::commit_all(path, message)
}

/// Land a worktree's work in the main checkout by committing any dirty
/// changes and cherry-picking every commit the worktree has ahead of main,
/// then removing the clean worktree. On cherry-pick failure the main checkout
/// is left untouched (`cherry-pick --abort`).
pub fn land_worktree(
    repo: &Path,
    path: &Path,
    message: Option<&str>,
) -> Result<LandResult, String> {
    if !path.is_dir() {
        return Err(format!("worktree no longer exists: {}", path.display()));
    }
    let main = main_repo_for(path)
        .or_else(|| main_repo_for(repo))
        .unwrap_or_else(|| repo.to_path_buf());
    if main.canonicalize().ok() == Some(path.canonicalize().unwrap_or_else(|_| path.to_path_buf()))
    {
        return Err("refusing to land a worktree into itself".into());
    }
    let dirty = worktree_is_dirty(path);
    let mut committed_dirty = false;
    if dirty {
        let default_msg = format!(
            "Land changes from {}",
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("worktree")
        );
        let msg = message
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&default_msg);
        commit_worktree(&main, path, msg)?;
        committed_dirty = true;
    }
    let wt_head = git_stdout(path, &["rev-parse", "HEAD"])?;
    let main_head = git_stdout(&main, &["rev-parse", "HEAD"]).ok();
    let commits: Vec<String> = match main_head {
        Some(mh) if mh != wt_head => {
            let range = format!("{mh}..{wt_head}");
            git_stdout(path, &["rev-list", "--reverse", &range])?
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect()
        }
        _ => Vec::new(),
    };
    if commits.is_empty() {
        return Ok(LandResult {
            commits: 0,
            committed_dirty,
            removed: false,
            summary: "No new commits to land".to_string(),
        });
    }
    let mut args = vec!["cherry-pick"];
    args.extend(commits.iter().map(String::as_str));
    if let Err(e) = git_stdout(&main, &args) {
        let _ = Command::new("git")
            .arg("-C")
            .arg(&main)
            .args(["cherry-pick", "--abort"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return Err(format!("Could not land worktree into main checkout: {e}"));
    }
    let removed = remove_worktree(&main, path).is_ok();
    let n = commits.len() as u32;
    Ok(LandResult {
        commits: n,
        committed_dirty,
        removed,
        summary: format!(
            "Landed {n} commit{} into main checkout",
            if n == 1 { "" } else { "s" }
        ),
    })
}

/// Remove a worktree immediately, returning a structured outcome for toasts
/// and API responses.
pub fn remove_worktree_outcome(repo: &Path, path: &Path, kept: bool) -> CloseOutcome {
    let status = inspect_worktree(repo, path);
    if kept {
        return CloseOutcome {
            path: path.to_path_buf(),
            name: status.name,
            removed: false,
            kept: true,
            dirty: status.dirty,
            stale: status.stale,
            discarded_changes: false,
            reason: "kept".to_string(),
        };
    }
    match remove_worktree(repo, path) {
        Ok(discarded) => CloseOutcome {
            path: path.to_path_buf(),
            name: status.name,
            removed: !path.exists(),
            kept: false,
            dirty: status.dirty,
            stale: status.stale,
            discarded_changes: discarded,
            reason: if discarded {
                "discarded uncommitted changes"
            } else {
                "removed"
            }
            .to_string(),
        },
        Err(e) => CloseOutcome {
            path: path.to_path_buf(),
            name: status.name,
            removed: false,
            kept: false,
            dirty: status.dirty,
            stale: status.stale,
            discarded_changes: false,
            reason: e,
        },
    }
}

/// Find managed worktree directories under `base_dir` whose git link is
/// missing/broken (stale leftovers from crashes or deleted repos).
#[allow(dead_code)]
pub fn find_stale_worktrees(base_dir: &Path) -> Vec<WorktreeStatus> {
    let mut roots = vec![base_dir.to_path_buf()];
    for legacy in LEGACY_DIRS {
        let dir = base_dir.join(legacy);
        if dir.is_dir() {
            roots.push(dir);
        }
    }
    let mut out = Vec::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            let managed = is_managed_name(name);
            if !managed {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_dir() || meta.file_type().is_symlink() {
                continue;
            }
            let status = inspect_worktree(&path, &path);
            if status.stale {
                out.push(status);
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Remove a legacy worktrees directory when it is empty.
fn cleanup_empty_parent(path: &Path) {
    let Some(parent) = path.parent() else { return };
    let name = parent.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if LEGACY_DIRS.contains(&name) {
        let _ = std::fs::remove_dir(parent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("hivefield-wt-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn worktree_path_is_repo_timestamp_adjective_animal_under_base() {
        let path = worktree_path(
            Path::new("/tmp"),
            Path::new("/work/my project"),
            "1430-20",
            "brave",
            "otter",
        );
        assert_eq!(
            path,
            Path::new("/tmp").join("my-project-1430-20-brave-otter")
        );
        assert!(is_managed_name("my-project-1430-20-brave-otter"));
        assert!(!is_managed_name("my-project"));
        assert!(!is_managed_name("notes-1234-56-notadj-otter"));
        assert!(!is_managed_name("repo-1430-20-brave-notanimal"));
    }

    #[test]
    fn resolve_base_dir_defaults_to_tmp_and_expands_home() {
        assert_eq!(
            resolve_base_dir(""),
            PathBuf::from(DEFAULT_WORKTREE_BASE_DIR)
        );
        assert_eq!(
            resolve_base_dir("  "),
            PathBuf::from(DEFAULT_WORKTREE_BASE_DIR)
        );
        assert_eq!(resolve_base_dir("/var/tmp"), PathBuf::from("/var/tmp"));
        assert_eq!(resolve_base_dir("~"), dirs::home_dir().unwrap());
        assert_eq!(
            resolve_base_dir("~/wt"),
            dirs::home_dir().unwrap().join("wt")
        );
    }

    #[test]
    fn repo_dir_name_sanitizes_and_falls_back() {
        assert_eq!(
            repo_dir_name(Path::new("/srv/hive-field_2.0")),
            "hive-field_2.0"
        );
        assert_eq!(repo_dir_name(Path::new("/srv/a b&c")), "a-b-c");
        assert_eq!(repo_dir_name(Path::new("/")), "repo");
        assert_eq!(repo_dir_name(Path::new("")), "repo");
    }

    #[test]
    fn allocate_worktree_path_skips_existing_paths() {
        let root = temp_dir("alloc");
        let repo = Path::new("/srv/proj");
        let ts = "1430-20";
        let mut seen = std::collections::HashSet::new();
        for _ in 0..64 {
            let p = allocate_worktree_path(&root, repo, ts);
            let name = p.file_name().unwrap().to_str().unwrap().to_string();
            assert!(name.starts_with("proj-1430-20-"));
            assert!(is_managed_name(&name), "{name}");
            assert!(!p.exists());
            assert!(seen.insert(p.clone()), "allocated a duplicate path");
            std::fs::create_dir(&p).unwrap();
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn now_timestamp_has_hhmm_dd_shape() {
        let ts = now_timestamp();
        assert_eq!(ts.len(), 7, "{ts}");
        assert_eq!(ts.as_bytes()[4], b'-');
        assert!(ts
            .bytes()
            .filter(|b| *b != b'-')
            .all(|b| b.is_ascii_digit()));
    }

    #[test]
    fn create_and_remove_worktree_in_real_repo_when_git_available() {
        let Some(_) = Command::new("git")
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
        else {
            return;
        };
        let root = temp_dir("real");
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let git = |dir: &Path, args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        };
        if !git(&repo, &["init", "-q", "-b", "main"]) {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let _ = git(&repo, &["config", "user.email", "test@example.com"]);
        let _ = git(&repo, &["config", "user.name", "Test"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        if !git(&repo, &["add", "a.txt"]) || !git(&repo, &["commit", "-q", "-m", "init"]) {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }

        let base = root.join("base");
        std::fs::create_dir_all(&base).unwrap();
        let wt = allocate_worktree_path(&base, &repo, "1015-20");
        create_worktree(&repo, &wt).expect("worktree created");
        assert!(wt.is_dir());
        assert_eq!(std::fs::read_to_string(wt.join("a.txt")).unwrap(), "one\n");
        // Existing paths are never overwritten.
        assert!(create_worktree(&repo, &wt)
            .unwrap_err()
            .contains("already exists"));
        // The worktree shares history but is detached and isolated from the repo.
        std::fs::write(wt.join("agent.txt"), "changes\n").unwrap();
        assert!(!repo.join("agent.txt").exists());

        // Dirty worktree: force removal reports discarded changes and cleans up.
        let dirty = remove_worktree(&repo, &wt).expect("worktree removed");
        assert!(dirty, "uncommitted changes should be reported as discarded");
        assert!(!wt.exists());
        // Git's worktree list no longer mentions it.
        let list = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["worktree", "list", "--porcelain"])
            .output()
            .unwrap();
        let list = String::from_utf8_lossy(&list.stdout);
        assert!(!list.contains(&wt.to_string_lossy().to_string()));

        // Clean worktree removal reports false.
        let wt2 = allocate_worktree_path(&base, &repo, "1015-20");
        create_worktree(&repo, &wt2).expect("second worktree created");
        let dirty2 = remove_worktree(&repo, &wt2).expect("second worktree removed");
        assert!(!dirty2);
        assert!(!wt2.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_worktree_fails_cleanly_outside_a_repo() {
        let root = temp_dir("norepo");
        let wt = allocate_worktree_path(&root, &root, "1015-20");
        let err = create_worktree(&root, &wt).unwrap_err();
        assert!(!err.is_empty());
        assert!(!wt.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn git_available() -> bool {
        Command::new("git")
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    fn init_repo(repo: &Path) -> bool {
        std::fs::create_dir_all(repo).unwrap();
        let git = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(repo)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        };
        if !git(&["init", "-q", "-b", "main"]) {
            return false;
        }
        let _ = git(&["config", "user.email", "test@example.com"]);
        let _ = git(&["config", "user.name", "Test"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&["add", "a.txt"]) && git(&["commit", "-q", "-m", "init"])
    }

    #[test]
    fn remove_worktree_uses_target_git_link_when_parent_repo_path_is_gone() {
        if !git_available() {
            return;
        }
        let root = temp_dir("gone-repo");
        let repo = root.join("repo");
        if !init_repo(&repo) {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let base = root.join("base");
        std::fs::create_dir_all(&base).unwrap();
        let parent = allocate_worktree_path(&base, &repo, "1015-20");
        create_worktree(&repo, &parent).expect("parent worktree created");
        // A worktree created from inside another worktree has that worktree as
        // its nominal repo. Deleting the parent first must not strand the child.
        let child = allocate_worktree_path(&base, &parent, "1015-20");
        // Nested launches inside a worktree still use the main repo's name
        // instead of appending the parent worktree name.
        let child_name = child.file_name().unwrap().to_str().unwrap();
        let parent_name = parent.file_name().unwrap().to_str().unwrap();
        assert!(child_name.starts_with("repo-"), "{child_name}");
        assert!(!child_name.starts_with(parent_name), "{child_name}");
        create_worktree(&parent, &child).expect("child worktree created");
        std::fs::remove_dir_all(&parent).unwrap();

        assert!(!remove_worktree(&parent, &child).expect("child removed"));
        assert!(!child.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_worktree_refuses_force_deleting_unmanaged_directories() {
        if !git_available() {
            return;
        }
        let root = temp_dir("unmanaged");
        let repo = root.join("repo");
        if !init_repo(&repo) {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let dir = root.join("not-a-worktree");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("keep.txt"), "keep\n").unwrap();
        let err = remove_worktree(&repo, &dir).unwrap_err();
        assert!(err.contains("refusing to force-delete"), "{err}");
        assert!(dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_worktree_cleans_stale_managed_directory() {
        if !git_available() {
            return;
        }
        let root = temp_dir("stale");
        let repo = root.join("repo");
        if !init_repo(&repo) {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let stale = root.join("config").join("worktrees").join("repo-77");
        std::fs::create_dir_all(&stale).unwrap();
        std::fs::write(stale.join("leftover.txt"), "stale\n").unwrap();
        assert!(!remove_worktree(&repo, &stale).expect("stale dir removed"));
        assert!(!stale.exists());
        // Empty managed parent is pruned too.
        assert!(!root.join("config").join("worktrees").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Create a repo with one committed file, returning (root, repo, base).
    fn fixture_repo(tag: &str) -> Option<(PathBuf, PathBuf, PathBuf)> {
        if !git_available() {
            return None;
        }
        let root = temp_dir(tag);
        let repo = root.join("repo");
        if !init_repo(&repo) {
            let _ = std::fs::remove_dir_all(&root);
            return None;
        }
        let base = root.join("base");
        std::fs::create_dir_all(&base).unwrap();
        Some((root, repo, base))
    }

    #[test]
    fn inspect_worktree_reports_clean_dirty_stats_and_files() {
        let Some((root, repo, base)) = fixture_repo("inspect") else {
            return;
        };
        let wt = allocate_worktree_path(&base, &repo, "1015-20");
        create_worktree(&repo, &wt).expect("worktree created");
        let clean = inspect_worktree(&repo, &wt);
        assert!(!clean.stale && !clean.dirty && clean.exists);
        assert_eq!(clean.files.len(), 0);
        assert_eq!(clean.badge_label(), "⎇ clean");

        // Modify a tracked file and add an untracked file.
        std::fs::write(wt.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(wt.join("new.txt"), "hello\nworld\n").unwrap();
        let dirty = inspect_worktree(&repo, &wt);
        assert!(dirty.dirty && !dirty.stale);
        assert_eq!(dirty.files.len(), 2);
        let a = dirty.files.iter().find(|f| f.path == "a.txt").unwrap();
        assert_eq!((a.insertions, a.deletions), (2, 0));
        let n = dirty.files.iter().find(|f| f.path == "new.txt").unwrap();
        assert_eq!((n.insertions, n.deletions), (2, 0));
        assert_eq!((dirty.insertions, dirty.deletions), (4, 0));
        assert!(dirty.stats_label().contains("+4 -0"));
        assert!(dirty.stats_label().contains("2 files"));
        assert!(dirty.review_summary().contains("new.txt"));

        // Missing directory is stale rather than an error.
        let _ = std::fs::remove_dir_all(&wt);
        let gone = inspect_worktree(&repo, &wt);
        assert!(gone.stale && !gone.exists);
        assert_eq!(gone.badge_label(), "⎇ stale");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn commit_and_land_cherry_pick_into_main_checkout() {
        let Some((root, repo, base)) = fixture_repo("land") else {
            return;
        };
        let wt = allocate_worktree_path(&base, &repo, "1015-20");
        create_worktree(&repo, &wt).expect("worktree created");
        // Committed work in the detached worktree.
        std::fs::write(wt.join("a.txt"), "two\n").unwrap();
        commit_worktree(&repo, &wt, "worktree change").expect("committed");
        assert_eq!(inspect_worktree(&repo, &wt).commits, 1);
        // Dirty work too: land auto-commits it with the supplied message.
        std::fs::write(wt.join("b.txt"), "new file\n").unwrap();
        let result = land_worktree(&repo, &wt, Some("land all")).unwrap();
        assert_eq!(result.commits, 2);
        assert!(result.committed_dirty);
        assert!(result.removed);
        assert!(!wt.exists());
        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt")).unwrap(),
            "two\n"
        );
        assert_eq!(
            std::fs::read_to_string(repo.join("b.txt")).unwrap(),
            "new file\n"
        );
        // Two new commits on main plus the original initial commit.
        let count = git_stdout(&repo, &["rev-list", "--count", "HEAD"]).unwrap();
        assert_eq!(count, "3");
        let subject = git_stdout(&repo, &["log", "-1", "--format=%s"]).unwrap();
        assert_eq!(subject, "land all");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn land_worktree_with_no_changes_is_a_noop() {
        let Some((root, repo, base)) = fixture_repo("land-noop") else {
            return;
        };
        let wt = allocate_worktree_path(&base, &repo, "1015-20");
        create_worktree(&repo, &wt).expect("worktree created");
        let result = land_worktree(&repo, &wt, None).unwrap();
        assert_eq!(result.commits, 0);
        assert!(!result.committed_dirty);
        assert!(!result.removed);
        assert!(wt.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn find_stale_worktrees_flags_broken_managed_directories() {
        let Some((root, repo, base)) = fixture_repo("stale-scan") else {
            return;
        };
        let good = allocate_worktree_path(&base, &repo, "1015-20");
        create_worktree(&repo, &good).expect("worktree created");
        let bad = base.join("repo-1015-20-brave-otter");
        assert!(!bad.exists());
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("leftover.txt"), "x\n").unwrap();
        // Unmanaged directory is ignored.
        std::fs::create_dir_all(base.join("notes")).unwrap();
        let stale = find_stale_worktrees(&base);
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].path, bad);
        assert!(stale[0].stale);
        let _ = std::fs::remove_dir_all(&root);
    }
}
