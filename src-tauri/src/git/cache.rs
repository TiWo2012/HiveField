use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::Unpoisoned;

use super::diff::{diff_summary, DiffSummary};
use super::worktrees::{list, repo_root, WorktreesInfo};
/// How long a cached worktree listing stays fresh. The frontend refreshes
/// workspace info on every session change (debounced to ~250 ms); without a
/// cache each refresh spawns fresh `git` processes, so misses are cheap and
/// hits must be the common case.
const WORKTREES_TTL: Duration = Duration::from_secs(5);

/// How long a cached diff summary stays fresh. Diffs change as the user edits,
/// but the sidebar / report only needs coarse, infrequent updates.
const DIFF_TTL: Duration = Duration::from_secs(10);

/// Cache key for a diff summary: the repository/worktree path plus the base
/// revision the diff is taken against.
type DiffCacheKey = (String, String);

/// A cached diff summary and the instant it was captured.
type DiffCacheEntry = (Instant, Option<DiffSummary>);

/// TTL cache for expensive git queries (each of which shells out to the `git`
/// binary). Managed as Tauri state so the hot IPC paths — worktree listing and
/// diff summaries — are served from memory most of the time. Mutating
/// operations (worktree create/remove) invalidate the affected entries.
pub struct GitCache {
    pub(crate) worktrees: Mutex<HashMap<String, (Instant, WorktreesInfo)>>,
    pub(crate) diffs: Mutex<HashMap<DiffCacheKey, DiffCacheEntry>>,
}

impl Default for GitCache {
    fn default() -> Self {
        Self {
            worktrees: Mutex::new(HashMap::new()),
            diffs: Mutex::new(HashMap::new()),
        }
    }
}

impl GitCache {
    /// Worktree listing for the repo containing `dir`, cached per query dir
    /// for [`WORKTREES_TTL`]. Cache misses run the real git queries.
    pub fn cached_worktrees(&self, dir: &Path) -> WorktreesInfo {
        let key = dir.to_string_lossy().into_owned();
        if let Some((at, info)) = self.worktrees.lock_unpoisoned().get(&key) {
            if at.elapsed() < WORKTREES_TTL {
                return info.clone();
            }
        }
        let info = list(dir);
        self.worktrees
            .lock_unpoisoned()
            .insert(key, (Instant::now(), info.clone()));
        info
    }

    /// Diff summary of the repo containing `dir` against `base`, cached for
    /// [`DIFF_TTL`]. `launch_root` gates the result: the diff is only reported
    /// while `dir` resolves to the repo the app launched from (matching the
    /// `git_diff_report` semantics). A cached `None` (not that repo, bad
    /// base, git unavailable) is stored too, so a flaky git call is not
    /// retried on every poll.
    pub fn cached_diff_summary(
        &self,
        dir: &Path,
        launch_root: &Path,
        base: &str,
    ) -> Option<DiffSummary> {
        let key = (dir.to_string_lossy().into_owned(), base.to_string());
        if let Some((at, summary)) = self.diffs.lock_unpoisoned().get(&key) {
            if at.elapsed() < DIFF_TTL {
                return summary.clone();
            }
        }
        let root = repo_root(dir)?;
        let summary = if root == launch_root {
            diff_summary(&root, base)
        } else {
            None
        };
        self.diffs
            .lock_unpoisoned()
            .insert(key, (Instant::now(), summary.clone()));
        summary
    }

    /// Drop cached entries keyed by `dir` after a mutating git operation
    /// (worktree create/remove) so the next query observes the new state.
    pub fn invalidate(&self, dir: &Path) {
        let key = dir.to_string_lossy().into_owned();
        self.worktrees.lock_unpoisoned().remove(&key);
        self.diffs.lock_unpoisoned().retain(|(d, _), _| d != &key);
    }
}
