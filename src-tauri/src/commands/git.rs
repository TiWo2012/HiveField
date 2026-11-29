use std::path::PathBuf;

use tauri::Manager;

use crate::git;
use crate::state::{GitDiffReportState, GitLaunchState};

use super::window_cwd;
/// IPC command: report the changes since the app launched, once per distinct
/// change set. The launch commit was captured at startup (HEAD of the repo
/// containing the process working directory); this diffs it against the
/// current working tree and reports total files changed plus added/deleted
/// lines. Returns `null` when the app did not launch inside a git repository,
/// when the invoking window is on a different repository, when git is
/// unavailable, or when this exact change set was already reported. The
/// frontend polls this command; the "already reported" deduplication is what
/// re-arms the toast for later change sets and survives frontend reloads.
///
/// Async + `spawn_blocking`: the git queries shell out to the `git` binary and
/// must not block the main thread; results are cached briefly in [`git::GitCache`].
#[tauri::command]
pub(crate) async fn git_diff_report(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<Option<git::DiffSummary>, String> {
    // Async commands cannot borrow `State` from the IPC message; resolve the
    // launch snapshot from the app handle inside the task instead.
    let launch_state = app.state::<GitLaunchState>();
    let Some(launch_root) = launch_state.repo_root.clone() else {
        return Ok(None);
    };
    let Some(base) = launch_state.commit.clone() else {
        return Ok(None);
    };
    let Ok(dir) = window_cwd(&window).map(std::path::PathBuf::from) else {
        return Ok(None);
    };
    let cache_app = app.clone();
    let summary = tauri::async_runtime::spawn_blocking(move || {
        let cache = cache_app.state::<git::GitCache>();
        cache.cached_diff_summary(&dir, &launch_root, &base)
    })
    .await
    .map_err(|e| format!("git diff report task failed: {e}"))?;
    let Some(summary) = summary else {
        return Ok(None);
    };
    Ok(app.state::<GitDiffReportState>().claim(&summary))
}
/// IPC command: list the git worktrees of the repo containing the invoking
/// window's launch directory. `root` is `null` when the launch dir is not
/// inside a git repo, in which case `worktrees` is empty. Served from the
/// [`git::GitCache`] (async, never blocks the main thread).
#[tauri::command]
pub(crate) async fn git_worktrees(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> git::WorktreesInfo {
    let dir = match window_cwd(&window).map(std::path::PathBuf::from) {
        Ok(dir) => dir,
        Err(_) => {
            return git::WorktreesInfo {
                root: None,
                worktrees: Vec::new(),
            }
        }
    };
    tauri::async_runtime::spawn_blocking(move || {
        let cache = app.state::<git::GitCache>();
        cache.cached_worktrees(&dir)
    })
    .await
    .unwrap_or_else(|_| git::WorktreesInfo {
        root: None,
        worktrees: Vec::new(),
    })
}

/// IPC command: create a worktree on a new branch in the repo containing the
/// invoking window's launch directory. `path` is optional — when omitted the
/// worktree is created in a sibling directory named `<repo dir>-<branch>`.
/// Returns the absolute path of the new worktree. Invalidates the git cache
/// for that repo so the next listing reflects the new worktree.
#[tauri::command]
pub(crate) async fn git_worktree_create(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    branch: String,
    path: Option<String>,
) -> Result<String, String> {
    let dir = window_cwd(&window).map(std::path::PathBuf::from)?;
    tauri::async_runtime::spawn_blocking(move || {
        let created = git::create(&dir, &branch, path.as_deref());
        app.state::<git::GitCache>().invalidate(&dir);
        created
    })
    .await
    .map_err(|e| format!("git worktree create task failed: {e}"))?
    .map(|p| p.to_string_lossy().into_owned())
}

/// IPC command: remove the worktree at `path` from the repo containing the
/// invoking window's launch directory. Fails (surfacing git's error) when the
/// worktree has uncommitted or untracked files; pass `force` (default false)
/// to run `git worktree remove --force`, which also deletes the working tree.
#[tauri::command]
pub(crate) async fn git_worktree_remove(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    path: String,
    force: Option<bool>,
) -> Result<(), String> {
    let dir = window_cwd(&window).map(std::path::PathBuf::from)?;
    tauri::async_runtime::spawn_blocking(move || {
        let removed = git::remove(&dir, &path, force.unwrap_or(false));
        app.state::<git::GitCache>().invalidate(&dir);
        removed
    })
    .await
    .map_err(|e| format!("git worktree remove task failed: {e}"))?
}

/// IPC command: auto-create a throwaway worktree for a session. `name` is
/// sanitized into a branch (with a timestamp suffix so repeats don't collide)
/// and checked out under `base_dir` (the global "worktree base dir" setting,
/// defaults to `/tmp`). Returns the new checkout's path and branch.
#[tauri::command]
pub(crate) async fn git_worktree_auto_create(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    name: String,
    base_dir: String,
) -> Result<git::AutoWorktree, String> {
    let dir = window_cwd(&window).map(std::path::PathBuf::from)?;
    tauri::async_runtime::spawn_blocking(move || {
        let created = git::auto_create(&dir, &name, &base_dir);
        app.state::<git::GitCache>().invalidate(&dir);
        created
    })
    .await
    .map_err(|e| format!("git worktree auto-create task failed: {e}"))?
}

/// IPC command: working-tree status of the repo containing the invoking
/// window's launch directory (branch, upstream, ahead/behind, and the changed
/// paths grouped into staged / unstaged / untracked / conflicted).
#[tauri::command]
pub(crate) async fn git_status(window: tauri::WebviewWindow) -> git::GitStatus {
    let Ok(dir) = window_cwd(&window).map(PathBuf::from) else {
        return git::GitStatus {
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
        };
    };
    tauri::async_runtime::spawn_blocking(move || git::status(&dir))
        .await
        .unwrap_or(git::GitStatus {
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
        })
}

/// IPC command: recent commits (newest first) for the right sidebar's graph.
#[tauri::command]
pub(crate) async fn git_log(
    window: tauri::WebviewWindow,
    limit: Option<usize>,
) -> Vec<git::GitCommit> {
    let Ok(dir) = window_cwd(&window).map(PathBuf::from) else {
        return Vec::new();
    };
    tauri::async_runtime::spawn_blocking(move || git::log(&dir, limit.unwrap_or(120)))
        .await
        .unwrap_or_default()
}

/// IPC command: local + remote branches of the launch directory's repo.
#[tauri::command]
pub(crate) async fn git_branches(window: tauri::WebviewWindow) -> git::GitBranches {
    let Ok(dir) = window_cwd(&window).map(PathBuf::from) else {
        return git::GitBranches {
            current: None,
            local: Vec::new(),
            remote: Vec::new(),
        };
    };
    tauri::async_runtime::spawn_blocking(move || git::branches(&dir))
        .await
        .unwrap_or(git::GitBranches {
            current: None,
            local: Vec::new(),
            remote: Vec::new(),
        })
}

/// Invalidate the cache after a mutation so worktree/diff info refreshes.
pub(crate) fn invalidate_git_cache(app: &tauri::AppHandle, window: &tauri::WebviewWindow) {
    if let Ok(dir) = window_cwd(window) {
        app.state::<git::GitCache>()
            .invalidate(std::path::Path::new(&dir));
    }
}

/// IPC command: stage the given repo-relative paths.
#[tauri::command]
pub(crate) async fn git_stage(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    paths: Vec<String>,
) -> Result<(), String> {
    let dir = window_cwd(&window).map(PathBuf::from)?;
    tauri::async_runtime::spawn_blocking(move || git::stage(&dir, &paths))
        .await
        .map_err(|e| format!("git stage task failed: {e}"))?
        .map(|_| invalidate_git_cache(&app, &window))
}

/// IPC command: unstage the given repo-relative paths.
#[tauri::command]
pub(crate) async fn git_unstage(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    paths: Vec<String>,
) -> Result<(), String> {
    let dir = window_cwd(&window).map(PathBuf::from)?;
    tauri::async_runtime::spawn_blocking(move || git::unstage(&dir, &paths))
        .await
        .map_err(|e| format!("git unstage task failed: {e}"))?
        .map(|_| invalidate_git_cache(&app, &window))
}

/// IPC command: discard changes to the given paths (destructive; the UI
/// confirms first). Untracked paths are cleaned, tracked paths restored.
#[tauri::command]
pub(crate) async fn git_discard(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    paths: Vec<String>,
    untracked: Option<bool>,
) -> Result<(), String> {
    let dir = window_cwd(&window).map(PathBuf::from)?;
    tauri::async_runtime::spawn_blocking(move || {
        git::discard(&dir, &paths, untracked.unwrap_or(false))
    })
    .await
    .map_err(|e| format!("git discard task failed: {e}"))?
    .map(|_| invalidate_git_cache(&app, &window))
}

/// IPC command: commit the index, optionally staging all changes and/or
/// amending the previous commit.
#[tauri::command]
pub(crate) async fn git_commit(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    message: String,
    amend: Option<bool>,
    stage_all: Option<bool>,
) -> Result<String, String> {
    let dir = window_cwd(&window).map(PathBuf::from)?;
    let result = tauri::async_runtime::spawn_blocking(move || {
        git::commit(
            &dir,
            &message,
            amend.unwrap_or(false),
            stage_all.unwrap_or(false),
        )
    })
    .await
    .map_err(|e| format!("git commit task failed: {e}"))?;
    invalidate_git_cache(&app, &window);
    result
}

/// IPC command: reset the current branch to `commit` using `soft`, `mixed`,
/// or `hard` mode (the sidebar's rollback action).
#[tauri::command]
pub(crate) async fn git_rollback(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    commit: String,
    mode: String,
) -> Result<String, String> {
    let dir = window_cwd(&window).map(PathBuf::from)?;
    let result = tauri::async_runtime::spawn_blocking(move || git::rollback(&dir, &commit, &mode))
        .await
        .map_err(|e| format!("git rollback task failed: {e}"))?;
    invalidate_git_cache(&app, &window);
    result
}

/// IPC command: check out a branch or commit; `create` makes a new branch.
#[tauri::command]
pub(crate) async fn git_checkout(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    target: String,
    create: Option<bool>,
) -> Result<String, String> {
    let dir = window_cwd(&window).map(PathBuf::from)?;
    let result = tauri::async_runtime::spawn_blocking(move || {
        git::checkout(&dir, &target, create.unwrap_or(false))
    })
    .await
    .map_err(|e| format!("git checkout task failed: {e}"))?;
    invalidate_git_cache(&app, &window);
    result
}

/// IPC command: delete a local branch (`force` maps to `-D`).
#[tauri::command]
pub(crate) async fn git_branch_delete(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    name: String,
    force: Option<bool>,
) -> Result<(), String> {
    let dir = window_cwd(&window).map(PathBuf::from)?;
    let result = tauri::async_runtime::spawn_blocking(move || {
        git::delete_branch(&dir, &name, force.unwrap_or(false))
    })
    .await
    .map_err(|e| format!("git branch delete task failed: {e}"))?;
    invalidate_git_cache(&app, &window);
    result
}

/// IPC command: fetch, pull (fast-forward only), or push. Returns git's
/// stdout/stderr summary so the sidebar can show what happened.
#[tauri::command]
pub(crate) async fn git_remote(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    action: String,
) -> Result<String, String> {
    let dir = window_cwd(&window).map(PathBuf::from)?;
    let result = tauri::async_runtime::spawn_blocking(move || git::remote(&dir, &action))
        .await
        .map_err(|e| format!("git remote task failed: {e}"))?;
    invalidate_git_cache(&app, &window);
    result
}
