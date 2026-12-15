//! Throwaway git worktrees for isolated coding-agent sessions.
//!
//! When an agent with `worktree: true` is launched from a pane sitting inside
//! a git repository, a detached worktree is created at
//! `<config dir>/worktrees/<repo-name>-<pane-id>` (`<config dir>` is already
//! `.../dev.hivefield.terminal`; a temp directory is used when no config dir
//! exists) and the agent is spawned there.
//!
//! On pane close the worktree is removed with `git worktree remove --force`.
//! If the worktree still had uncommitted changes they are discarded; the
//! removal reports that so the caller can toast/log it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::layout::PaneId;

/// Directory name used when no config directory is available.
const TEMP_WORKTREES_DIR: &str = "hivefield-worktrees";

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

/// Pure path derivation for a pane's worktree.
pub fn worktree_path(config_dir: Option<&Path>, repo: &Path, pane_id: PaneId) -> PathBuf {
    let base = match config_dir {
        Some(dir) => dir.join("worktrees"),
        None => std::env::temp_dir().join(TEMP_WORKTREES_DIR),
    };
    base.join(format!("{}-{}", repo_dir_name(repo), pane_id))
}

/// Create a detached worktree of `repo` at `path` (`git worktree add --detach
/// <path> HEAD`). Cleans up a stale directory at `path` first.
pub fn create_worktree(repo: &Path, path: &Path) -> Result<(), String> {
    if path.exists() {
        let _ = Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(["worktree", "remove", "--force"])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if path.exists() {
            std::fs::remove_dir_all(path).map_err(|e| format!("could not clear {}: {e}", path.display()))?;
        }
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

/// Remove a worktree with `--force` and prune empty parent directories.
/// Returns `Ok(true)` when the worktree had uncommitted changes that were
/// discarded, `Ok(false)` when it was clean.
pub fn remove_worktree(repo: &Path, path: &Path) -> Result<bool, String> {
    let dirty = worktree_is_dirty(path);
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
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
        // Force-delete the directory, then let git prune its bookkeeping.
        let _ = std::fs::remove_dir_all(path);
        let _ = Command::new("git")
            .arg("-C")
            .arg(repo)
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

/// Remove the `worktrees` directory (or temp base) when it is empty.
fn cleanup_empty_parent(path: &Path) {
    let Some(parent) = path.parent() else { return };
    let name = parent.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if name == "worktrees" || name == TEMP_WORKTREES_DIR {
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
    fn worktree_path_is_derived_from_config_dir_repo_name_and_pane() {
        let cfg = Path::new("/home/u/.config/dev.hivefield.terminal");
        let repo = Path::new("/work/my project/.git");
        let path = worktree_path(Some(cfg), Path::new("/work/my project"), 7);
        assert_eq!(path, cfg.join("worktrees").join("my-project-7"));
        // Stable across calls and dependent on pane id.
        assert_ne!(path, worktree_path(Some(cfg), Path::new("/work/my project"), 8));
    }

    #[test]
    fn repo_dir_name_sanitizes_and_falls_back() {
        assert_eq!(repo_dir_name(Path::new("/srv/hive-field_2.0")), "hive-field_2.0");
        assert_eq!(repo_dir_name(Path::new("/srv/a b&c")), "a-b-c");
        assert_eq!(repo_dir_name(Path::new("/")), "repo");
        assert_eq!(repo_dir_name(Path::new("")), "repo");
    }

    #[test]
    fn worktree_path_without_config_dir_uses_temp_dir() {
        let path = worktree_path(None, Path::new("/srv/proj"), 3);
        assert!(path.starts_with(std::env::temp_dir().join(TEMP_WORKTREES_DIR)));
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

        let cfg = root.join("config");
        std::fs::create_dir_all(&cfg).unwrap();
        let wt = worktree_path(Some(&cfg), &repo, 42);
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
        assert!(!cfg.join("worktrees").exists(), "empty worktrees parent pruned");
        // Git's worktree list no longer mentions it.
        let list = Command::new("git").arg("-C").arg(&repo).args(["worktree", "list", "--porcelain"]).output().unwrap();
        let list = String::from_utf8_lossy(&list.stdout);
        assert!(!list.contains(&wt.to_string_lossy().to_string()));

        // Clean worktree removal reports false.
        let wt2 = worktree_path(Some(&cfg), &repo, 43);
        create_worktree(&repo, &wt2).expect("second worktree created");
        let dirty2 = remove_worktree(&repo, &wt2).expect("second worktree removed");
        assert!(!dirty2);
        assert!(!wt2.exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn create_worktree_fails_cleanly_outside_a_repo() {
        let root = temp_dir("norepo");
        let wt = worktree_path(Some(&root.join("cfg")), &root, 1);
        let err = create_worktree(&root, &wt).unwrap_err();
        assert!(!err.is_empty());
        assert!(!wt.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
