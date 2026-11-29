use std::path::Path;
use std::process::Command;

use super::git_stdout;
use super::worktrees::repo_root;
/// Run a mutating git command in the repo containing `dir`, returning stdout
/// on success and git's stderr (or the exit status) as the error otherwise.
pub(crate) fn run_git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let root = repo_root(dir).ok_or_else(|| "not inside a git repository".to_string())?;
    let out = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(args)
        .output()
        .map_err(|e| format!("failed to run git: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stderr = stderr.trim();
        if stderr.is_empty() {
            return Err(format!(
                "git {} failed",
                args.first().copied().unwrap_or("")
            ));
        }
        return Err(stderr.to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Validate a revision / branch name before passing it to git as its own
/// argument. Rejects option-looking values and whitespace/control characters
/// so a malicious path or commit string can never become a flag.
pub(crate) fn validate_ref(value: &str) -> Result<&str, String> {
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

/// Validate repo-relative pathspecs (NUL and newline-free, non-empty).
pub(crate) fn validate_paths(paths: &[String]) -> Result<(), String> {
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

/// Stage the given repo-relative paths.
pub(crate) fn stage(dir: &Path, paths: &[String]) -> Result<(), String> {
    validate_paths(paths)?;
    let mut args = vec!["add", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git(dir, &args).map(|_| ())
}

/// Unstage the given repo-relative paths (leaving working-tree changes).
pub(crate) fn unstage(dir: &Path, paths: &[String]) -> Result<(), String> {
    validate_paths(paths)?;
    let mut args = vec!["reset", "HEAD", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git(dir, &args).map(|_| ())
}

/// Discard changes to the given paths. Untracked paths are removed with
/// `git clean`; tracked paths are restored from HEAD in both the index and the
/// working tree. This is destructive, so the UI confirms first.
pub(crate) fn discard(dir: &Path, paths: &[String], untracked: bool) -> Result<(), String> {
    validate_paths(paths)?;
    if untracked {
        let mut args = vec!["clean", "-fd", "--"];
        args.extend(paths.iter().map(String::as_str));
        return run_git(dir, &args).map(|_| ());
    }
    let mut args = vec!["restore", "--source=HEAD", "--staged", "--worktree", "--"];
    args.extend(paths.iter().map(String::as_str));
    if run_git(dir, &args).is_ok() {
        return Ok(());
    }
    // A path that does not exist in HEAD (newly added/staged) cannot be
    // restored; unstage it and remove the working-tree copy instead.
    let mut reset = vec!["reset", "HEAD", "--"];
    reset.extend(paths.iter().map(String::as_str));
    let _ = run_git(dir, &reset);
    let mut clean = vec!["clean", "-fd", "--"];
    clean.extend(paths.iter().map(String::as_str));
    run_git(dir, &clean).map(|_| ())
}

/// Commit the index (optionally staging every change first). `amend` rewrites
/// the previous commit. Returns git's short summary output.
pub(crate) fn commit(
    dir: &Path,
    message: &str,
    amend: bool,
    stage_all: bool,
) -> Result<String, String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("commit message must not be empty".to_string());
    }
    if stage_all {
        run_git(dir, &["add", "-A"])?;
    }
    let mut args = vec!["commit", "-m", message];
    if amend {
        args.push("--amend");
    }
    run_git(dir, &args)
}

/// Move the current branch to `commit` with `git reset --<mode>`.
/// `mode` is one of `soft`, `mixed`, or `hard`; anything else is rejected.
pub(crate) fn rollback(dir: &Path, commit: &str, mode: &str) -> Result<String, String> {
    let commit = validate_ref(commit)?;
    let flag = match mode {
        "soft" => "--soft",
        "mixed" => "--mixed",
        "hard" => "--hard",
        _ => return Err(format!("invalid reset mode: {mode}")),
    };
    run_git(dir, &["reset", flag, commit])
}

/// Check out `target`. With `create` a new branch is created (`-b`).
pub(crate) fn checkout(dir: &Path, target: &str, create: bool) -> Result<String, String> {
    let target = validate_ref(target)?;
    if create {
        run_git(dir, &["checkout", "-b", target])
    } else {
        run_git(dir, &["checkout", target])
    }
}

/// Delete a local branch. `force` maps to `git branch -D`.
pub(crate) fn delete_branch(dir: &Path, name: &str, force: bool) -> Result<(), String> {
    let name = validate_ref(name)?;
    run_git(dir, &["branch", if force { "-D" } else { "-d" }, name]).map(|_| ())
}

/// Run a network operation (`fetch`, `pull`, or `push`) and return its output.
pub(crate) fn remote(dir: &Path, action: &str) -> Result<String, String> {
    match action {
        "fetch" => run_git(dir, &["fetch", "--all", "--prune"]),
        "pull" => run_git(dir, &["pull", "--ff-only"]),
        "push" => {
            // With no upstream configured, publish the current branch to
            // origin on the first push (the usual terminal workflow).
            let root = repo_root(dir).ok_or_else(|| "not inside a git repository".to_string())?;
            let has_upstream = git_stdout(
                &root,
                &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
            )
            .is_some();
            if has_upstream {
                run_git(dir, &["push"])
            } else {
                let branch = git_stdout(&root, &["symbolic-ref", "--short", "-q", "HEAD"])
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "cannot push a detached HEAD".to_string())?;
                let branch = validate_ref(&branch)?.to_string();
                run_git(dir, &["push", "-u", "origin", &branch])
            }
        }
        other => Err(format!("unknown git remote action: {other}")),
    }
}
