use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::Mutex;

use crate::git;
use crate::pty;
/// Recover a mutex guard even when the mutex is poisoned (a holder panicked
/// while holding the lock). For the app's session/state maps, degrading to the
/// last consistent value is strictly better than panicking the whole app on a
/// stray panicking thread.
pub trait Unpoisoned<T> {
    fn lock_unpoisoned(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T> Unpoisoned<T> for std::sync::Mutex<T> {
    fn lock_unpoisoned(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| {
            log::warn!(
                "mutex poisoned (a holder panicked while holding the lock); \
                 recovering with potentially inconsistent state"
            );
            e.into_inner()
        })
    }
}

/// Managed state holding all live PTY sessions, keyed by session id.
pub struct PtyState<R: tauri::Runtime = tauri::Wry> {
    pub sessions: Mutex<HashMap<u64, pty::PtySession<R>>>,
    pub(crate) next_id: AtomicU64,
    /// The shared PTY output hub (frame batching + flow control), created
    /// lazily by the first spawn. All sessions in the app feed it.
    pub(crate) hub: Mutex<Option<std::sync::Arc<pty::OutputHub<R>>>>,
}

impl<R: tauri::Runtime> Default for PtyState<R> {
    fn default() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            hub: Mutex::new(None),
        }
    }
}

/// The git state the app launched against: the repo (if any) containing the
/// process working directory and the HEAD commit at that moment. Kept so the
/// UI can later report how much the repo changed since startup (see the
/// `git_diff_report` command).
pub struct GitLaunchState {
    /// Repo root captured at launch, when the launch dir was inside a repo.
    pub(crate) repo_root: Option<PathBuf>,
    /// HEAD commit hash captured at launch, when the launch dir was a repo.
    pub(crate) commit: Option<String>,
}

impl GitLaunchState {
    /// Capture the repo + HEAD commit of `launch_dir` (best-effort: both
    /// fields stay `None` when it is not inside a git repository).
    pub(crate) fn from_dir(launch_dir: &Path) -> Self {
        let repo_root = git::repo_root(launch_dir);
        let commit = repo_root.as_deref().and_then(git::head_commit);
        Self { repo_root, commit }
    }
}

/// Tracks which "changes since launch" summary has already been delivered to
/// the UI. Polling is re-armed: a repeated poll of the same change set returns
/// nothing, and only a *different* change set since the last delivery produces
/// a fresh report. The state lives in the backend, so a frontend reload never
/// re-shows a toast that was already delivered.
pub struct GitDiffReportState {
    /// Digest (`"changed:insertions:deletions"`) of the last delivered report.
    last_delivered: Mutex<Option<String>>,
}

impl Default for GitDiffReportState {
    fn default() -> Self {
        Self {
            last_delivered: Mutex::new(None),
        }
    }
}

impl GitDiffReportState {
    fn digest(summary: &git::DiffSummary) -> String {
        format!(
            "{}:{}:{}",
            summary.changed, summary.insertions, summary.deletions
        )
    }

    /// Claim `summary` for delivery: returns it (recording the digest) when it
    /// is a non-empty change set that has not been delivered yet, `None`
    /// otherwise.
    pub(crate) fn claim(&self, summary: &git::DiffSummary) -> Option<git::DiffSummary> {
        if summary.changed == 0 {
            return None;
        }
        let digest = Self::digest(summary);
        let mut last = self.last_delivered.lock_unpoisoned();
        if last.as_deref() == Some(digest.as_str()) {
            return None;
        }
        *last = Some(digest);
        Some(summary.clone())
    }
}
