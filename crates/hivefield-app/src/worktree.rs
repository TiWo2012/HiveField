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

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::DEFAULT_WORKTREE_BASE_DIR;

/// Legacy subdirectories used by earlier builds.
const LEGACY_DIRS: [&str; 2] = ["hivefield-worktrees", "worktrees"];

const ADJECTIVES: [&str; 32] = [
    "amber", "brave", "calm", "clever", "crisp", "eager", "fancy", "gentle",
    "glad", "golden", "happy", "humble", "jolly", "keen", "lively", "lucky",
    "mellow", "merry", "misty", "nimble", "noble", "plucky", "proud", "quick",
    "quiet", "rapid", "shiny", "silent", "smooth", "sunny", "swift", "witty",
];
const ANIMALS: [&str; 32] = [
    "badger", "beaver", "crane", "deer", "dingo", "dolphin", "eagle", "falcon",
    "ferret", "fox", "gecko", "heron", "ibex", "koala", "lemur", "lynx",
    "marten", "moose", "otter", "owl", "panda", "puffin", "quail", "rabbit",
    "raven", "seal", "shark", "sloth", "sparrow", "tiger", "walrus", "wombat",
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
    if let Ok(output) = Command::new("date").arg("+%H%M-%d").stdin(Stdio::null()).output() {
        if output.status.success() {
            let s = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if s.len() == 7 && s.as_bytes()[4] == b'-' && s.bytes().filter(|b| *b != b'-').all(|b| b.is_ascii_digit()) {
                return s;
            }
        }
    }
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (hh, mm) = (rem / 3600, (rem % 3600) / 60);
    // Civil-ish day-of-month approximation for the fallback only.
    let day = (days % 31) + 1;
    format!("{hh:02}{mm:02}-{day:02}")
}

/// Pure candidate path for a worktree, given timestamp and adjective/animal.
pub fn worktree_path(base_dir: &Path, repo: &Path, timestamp: &str, adjective: &str, animal: &str) -> PathBuf {
    base_dir.join(format!("{}-{timestamp}-{adjective}-{animal}", repo_dir_name(repo)))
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
            ^ NAME_COUNTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15);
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
        std::fs::create_dir_all(parent).map_err(|e| format!("could not create {}: {e}", parent.display()))?;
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
        let msg = if msg.is_empty() { "git worktree add failed".to_string() } else { msg.lines().last().unwrap_or(msg).to_string() };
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
    let common = if raw.is_absolute() { raw } else { from.join(raw) };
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
    let Some(parent) = path.parent() else { return false };
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else { return false };
    let parent_name = parent.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let legacy = LEGACY_DIRS.contains(&parent_name);
    if !legacy && !is_managed_name(name) {
        return false;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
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
        std::fs::remove_dir_all(path).map_err(|e| format!("could not remove {}: {e}", path.display()))?;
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

fn worktree_is_dirty(path: &Path) -> bool {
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
        let dir = std::env::temp_dir().join(format!("hivefield-wt-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn worktree_path_is_repo_timestamp_adjective_animal_under_base() {
        let path = worktree_path(Path::new("/tmp"), Path::new("/work/my project"), "1430-20", "brave", "otter");
        assert_eq!(path, Path::new("/tmp").join("my-project-1430-20-brave-otter"));
        assert!(is_managed_name("my-project-1430-20-brave-otter"));
        assert!(!is_managed_name("my-project"));
        assert!(!is_managed_name("notes-1234-56-notadj-otter"));
        assert!(!is_managed_name("repo-1430-20-brave-notanimal"));
    }

    #[test]
    fn resolve_base_dir_defaults_to_tmp_and_expands_home() {
        assert_eq!(resolve_base_dir(""), PathBuf::from(DEFAULT_WORKTREE_BASE_DIR));
        assert_eq!(resolve_base_dir("  "), PathBuf::from(DEFAULT_WORKTREE_BASE_DIR));
        assert_eq!(resolve_base_dir("/var/tmp"), PathBuf::from("/var/tmp"));
        assert_eq!(resolve_base_dir("~"), dirs::home_dir().unwrap());
        assert_eq!(resolve_base_dir("~/wt"), dirs::home_dir().unwrap().join("wt"));
    }

    #[test]
    fn repo_dir_name_sanitizes_and_falls_back() {
        assert_eq!(repo_dir_name(Path::new("/srv/hive-field_2.0")), "hive-field_2.0");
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
        assert!(ts.bytes().filter(|b| *b != b'-').all(|b| b.is_ascii_digit()));
    }

    #[test]
    fn create_and_remove_worktree_in_real_repo_when_git_available() {
        let Some(_) = Command::new("git").arg("--version").stdin(Stdio::null()).output().ok().filter(|o| o.status.success()) else {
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
        assert!(create_worktree(&repo, &wt).unwrap_err().contains("already exists"));
        // The worktree shares history but is detached and isolated from the repo.
        std::fs::write(wt.join("agent.txt"), "changes\n").unwrap();
        assert!(!repo.join("agent.txt").exists());

        // Dirty worktree: force removal reports discarded changes and cleans up.
        let dirty = remove_worktree(&repo, &wt).expect("worktree removed");
        assert!(dirty, "uncommitted changes should be reported as discarded");
        assert!(!wt.exists());
        // Git's worktree list no longer mentions it.
        let list = Command::new("git").arg("-C").arg(&repo).args(["worktree", "list", "--porcelain"]).output().unwrap();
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
        Command::new("git").arg("--version").stdin(Stdio::null()).output().map(|o| o.status.success()).unwrap_or(false)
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
}
