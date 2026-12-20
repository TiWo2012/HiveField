//! Throwaway git worktrees for isolated coding-agent sessions.
//!
//! When an agent with `worktree: true` is launched from a pane sitting inside
//! a git repository, a detached worktree is created at
//! `<base dir>/hivefield-worktrees/<repo-name>-<pane-id>`, where `<base dir>`
//! comes from the `worktree_base_dir` setting (default `/tmp`), and the agent
//! is spawned there.
//!
//! On pane close the worktree is removed with `git worktree remove --force`.
//! If the worktree still had uncommitted changes they are discarded; the
//! removal reports that so the caller can toast/log it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::config::DEFAULT_WORKTREE_BASE_DIR;
use crate::layout::PaneId;

/// Subdirectory under the configured base dir that holds our worktrees.
const WORKTREES_DIR: &str = "hivefield-worktrees";
/// Legacy subdirectory used by earlier builds under the config dir.
const LEGACY_WORKTREES_DIR: &str = "worktrees";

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

/// Pure path derivation for a pane's worktree.
pub fn worktree_path(base_dir: &Path, repo: &Path, pane_id: PaneId) -> PathBuf {
    base_dir
        .join(WORKTREES_DIR)
        .join(format!("{}-{}", repo_dir_name(repo), pane_id))
}

/// Create a detached worktree of `repo` at `path` (`git worktree add --detach
/// <path> HEAD`). Cleans up a stale directory at `path` first.
pub fn create_worktree(repo: &Path, path: &Path) -> Result<(), String> {
    if path.exists() {
        remove_worktree(repo, path).map_err(|e| format!("could not clear {}: {e}", path.display()))?;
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
    let parent_name = parent.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if (parent_name != WORKTREES_DIR && parent_name != LEGACY_WORKTREES_DIR) || path.file_name().is_none() {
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

/// Remove the worktrees directory when it is empty.
fn cleanup_empty_parent(path: &Path) {
    let Some(parent) = path.parent() else { return };
    let name = parent.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if name == WORKTREES_DIR || name == LEGACY_WORKTREES_DIR {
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
    fn worktree_path_is_derived_from_base_dir_repo_name_and_pane() {
        let base = Path::new("/tmp");
        let path = worktree_path(base, Path::new("/work/my project"), 7);
        assert_eq!(path, base.join("hivefield-worktrees").join("my-project-7"));
        // Stable across calls and dependent on pane id.
        assert_ne!(path, worktree_path(base, Path::new("/work/my project"), 8));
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
    fn worktree_path_with_default_base_dir_lands_in_tmp() {
        let base = resolve_base_dir("");
        let path = worktree_path(&base, Path::new("/srv/proj"), 3);
        assert!(path.starts_with(Path::new(DEFAULT_WORKTREE_BASE_DIR).join(WORKTREES_DIR)));
        assert_eq!(path.file_name().unwrap().to_str().unwrap(), "proj-3");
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
        let wt = worktree_path(&base, &repo, 42);
        create_worktree(&repo, &wt).expect("worktree created");
        assert!(wt.is_dir());
        assert_eq!(std::fs::read_to_string(wt.join("a.txt")).unwrap(), "one\n");
        // The worktree shares history but is detached and isolated from the repo.
        std::fs::write(wt.join("agent.txt"), "changes\n").unwrap();
        assert!(!repo.join("agent.txt").exists());

        // Dirty worktree: force removal reports discarded changes and cleans up.
        let dirty = remove_worktree(&repo, &wt).expect("worktree removed");
        assert!(dirty, "uncommitted changes should be reported as discarded");
        assert!(!wt.exists());
        assert!(!base.join(WORKTREES_DIR).exists(), "empty worktrees parent pruned");
        // Git's worktree list no longer mentions it.
        let list = Command::new("git").arg("-C").arg(&repo).args(["worktree", "list", "--porcelain"]).output().unwrap();
        let list = String::from_utf8_lossy(&list.stdout);
        assert!(!list.contains(&wt.to_string_lossy().to_string()));

        // Clean worktree removal reports false.
        let wt2 = worktree_path(&base, &repo, 43);
        create_worktree(&repo, &wt2).expect("second worktree created");
        let dirty2 = remove_worktree(&repo, &wt2).expect("second worktree removed");
        assert!(!dirty2);
        assert!(!wt2.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_worktree_fails_cleanly_outside_a_repo() {
        let root = temp_dir("norepo");
        let wt = worktree_path(&root.join("base"), &root, 1);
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
        let parent = worktree_path(&base, &repo, 100);
        create_worktree(&repo, &parent).expect("parent worktree created");
        // A worktree created from inside another worktree has that worktree as
        // its nominal repo. Deleting the parent first must not strand the child.
        let child = worktree_path(&base, &parent, 101);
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
