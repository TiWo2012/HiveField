//! Git worktree integration.
//!
//! Provides discovery, creation, and removal of git worktrees for the repo the
//! app was launched from. Everything shells out to the `git` binary — there are
//! no extra crates. All discovery is best-effort: a launch directory that is
//! not inside a git repository yields an empty worktree list rather than an
//! error, so the UI can render nothing and no one has to special-case it.

use std::path::Path;
use std::process::Command;

/// Run `git -C <dir> <args>` and return stdout on success (exit code 0).
pub(crate) fn git_stdout(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

mod cache;
mod commands;
mod diff;
mod history;
mod status;
mod worktrees;

#[cfg(test)]
mod tests;

pub(crate) use cache::*;
pub(crate) use commands::*;
pub(crate) use diff::*;
pub(crate) use history::*;
pub(crate) use status::*;
pub(crate) use worktrees::*;
