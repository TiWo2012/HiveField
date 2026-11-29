use std::path::Path;

use crate::Unpoisoned;

use super::cache::*;
use super::commands::*;
use super::diff::*;
use super::history::*;
use super::status::*;
use super::worktrees::*;

#[test]
fn parse_porcelain_two_worktrees() {
    let porcelain = "\
worktree /home/u/proj/hiveField
HEAD 0123456789abcdef0123456789abcdef01234567
branch refs/heads/master

worktree /home/u/proj/hiveField-feature
HEAD 89abcdef0123456789abcdef0123456789abcdef
branch refs/heads/feature/x
";
    let wts = parse_porcelain(porcelain);
    assert_eq!(wts.len(), 2);
    assert_eq!(wts[0].path, "/home/u/proj/hiveField");
    assert_eq!(wts[0].branch.as_deref(), Some("master"));
    assert!(!wts[0].bare && !wts[0].detached && !wts[0].current);
    assert_eq!(wts[1].branch.as_deref(), Some("feature/x"));
}

#[test]
fn parse_porcelain_detached() {
    let porcelain = "\
worktree /home/u/proj/hiveField
HEAD 0123456789abcdef0123456789abcdef01234567
detached
";
    let wts = parse_porcelain(porcelain);
    assert_eq!(wts.len(), 1);
    assert!(wts[0].detached, "detached worktree should be flagged");
    assert!(wts[0].branch.is_none());
}

#[test]
fn parse_porcelain_bare_main_worktree() {
    let porcelain = "\
worktree /srv/git/hiveField.git
bare
";
    let wts = parse_porcelain(porcelain);
    assert_eq!(wts.len(), 1);
    assert!(wts[0].bare, "bare worktree should be flagged");
    assert!(wts[0].branch.is_none());
}

#[test]
fn parse_porcelain_empty_or_whitespace() {
    assert!(parse_porcelain("").is_empty());
    assert!(parse_porcelain("   \n\n ").is_empty());
}

#[test]
fn parse_porcelain_ignores_unknown_keys() {
    let porcelain = "\
worktree /home/u/proj/hiveField
HEAD 0123456789abcdef0123456789abcdef01234567
branch refs/heads/master
locked
prunable gitdir file
";
    let wts = parse_porcelain(porcelain);
    assert_eq!(wts.len(), 1);
    assert_eq!(wts[0].branch.as_deref(), Some("master"));
}

#[test]
fn parse_porcelain_skips_empty_block_lines() {
    // A trailing blank line must not yield a bogus empty worktree.
    let porcelain = "worktree /a/b\nbranch refs/heads/main\n\n\n";
    let wts = parse_porcelain(porcelain);
    assert_eq!(wts.len(), 1);
    assert_eq!(wts[0].path, "/a/b");
}

#[test]
fn mark_current_matches_by_canonical_path() {
    // Nonexistent fixture paths: falls back to raw-path comparison.
    let mut wts = parse_porcelain(
        "worktree /home/u/proj/hiveField\nbranch refs/heads/master\n\n\
             worktree /home/u/proj/hiveField-feature\nbranch refs/heads/feature\n",
    );
    mark_current(&mut wts, Path::new("/home/u/proj/hiveField"));
    assert!(wts[0].current, "first worktree is the launch-dir one");
    assert!(!wts[1].current);
}

// ---- parse_numstat ----

#[test]
fn numstat_counts_changed_files_and_lines() {
    let numstat = "42\t7\tsrc/main.rs\n1\t1\tREADME.md\n";
    let s = parse_numstat(numstat);
    assert_eq!(s.changed, 2);
    assert_eq!(s.insertions, 43);
    assert_eq!(s.deletions, 8);
}

#[test]
fn numstat_handles_binary_files_as_zero_lines() {
    let numstat = "-\t-\tassets/logo.png\n3\t0\tsrc/git.rs\n";
    let s = parse_numstat(numstat);
    assert_eq!(s.changed, 2);
    assert_eq!(s.insertions, 3);
    assert_eq!(s.deletions, 0);
}

#[test]
fn numstat_empty_input_yields_zeroes() {
    let s = parse_numstat("");
    assert_eq!(s.changed, 0);
    assert_eq!(s.insertions, 0);
    assert_eq!(s.deletions, 0);
}

#[test]
fn numstat_tolerates_malformed_lines() {
    // A line without a tab separator can't yield both counts, so it is
    // skipped rather than counted or panicking.
    let numstat = "garbage\n2\t3\tsrc/x.rs\n";
    let s = parse_numstat(numstat);
    assert_eq!(s.changed, 1);
    assert_eq!(s.insertions, 2);
    assert_eq!(s.deletions, 3);
}

// ---- sanitize_branch_name ----

#[test]
fn sanitize_replaces_separators_and_spaces() {
    assert_eq!(sanitize_branch_name("My Feature!"), "my-feature");
    assert_eq!(sanitize_branch_name("feature/x fix"), "feature-x-fix");
}

#[test]
fn sanitize_collapses_and_trims_separator_runs() {
    assert_eq!(sanitize_branch_name("---  leading  ---"), "leading");
    assert_eq!(sanitize_branch_name("trailing---..."), "trailing");
    assert_eq!(sanitize_branch_name("a   b\tc"), "a-b-c");
}

#[test]
fn sanitize_keeps_valid_branch_chars() {
    assert_eq!(sanitize_branch_name("FEATURE_x.y"), "feature_x.y");
    assert_eq!(sanitize_branch_name("fix-123"), "fix-123");
}

#[test]
fn sanitize_neutralizes_dotdot_and_non_ascii() {
    assert_eq!(sanitize_branch_name("a..b"), "a-b");
    assert_eq!(sanitize_branch_name("Ünïcode"), "n-code");
}

#[test]
fn sanitize_falls_back_when_empty() {
    assert_eq!(sanitize_branch_name(""), "worktree");
    assert_eq!(sanitize_branch_name("   "), "worktree");
    assert_eq!(sanitize_branch_name("---"), "worktree");
    assert_eq!(sanitize_branch_name("..."), "worktree");
}

#[test]
fn sanitize_never_starts_or_ends_with_separator() {
    for name in ["-x-", ".x.", "x-", "x.", ".x", "x---", "x..."] {
        let out = sanitize_branch_name(name);
        assert!(!out.starts_with(['-', '.']), "{name:?} -> {out:?}");
        assert!(!out.ends_with(['-', '.']), "{name:?} -> {out:?}");
        assert!(!out.is_empty(), "{name:?} must fall back, not stay empty");
    }
}

// ---- GitCache (TTL caching of git queries) ----

#[test]
fn cache_serves_identical_results_for_non_git_dir() {
    let cache = GitCache::default();
    let dir = Path::new("/definitely/not/a/git/repo");
    let a = cache.cached_worktrees(dir);
    let b = cache.cached_worktrees(dir);
    assert_eq!(a.root, None);
    assert!(a.worktrees.is_empty());
    assert_eq!(a.root, b.root);
    assert_eq!(a.worktrees.len(), b.worktrees.len());
}

#[test]
fn cache_diff_summary_is_none_for_non_git_dir() {
    let cache = GitCache::default();
    let dir = Path::new("/definitely/not/a/git/repo");
    assert_eq!(cache.cached_diff_summary(dir, dir, "HEAD"), None);
}

#[test]
fn invalidate_clears_worktree_entries() {
    let cache = GitCache::default();
    let dir = Path::new("/definitely/not/a/git/repo");
    cache.cached_worktrees(dir);
    assert_eq!(cache.worktrees.lock_unpoisoned().len(), 1);
    cache.invalidate(dir);
    assert_eq!(cache.worktrees.lock_unpoisoned().len(), 0);
}

// ---- auto_create naming (no git involved) ----

// ---- status / log parsing ----

#[test]
fn parse_status_groups_staged_unstaged_and_untracked() {
    let porcelain = "M  src/a.rs\0 M src/b.rs\0?? new.txt\0";
    let parsed = parse_status(porcelain);
    assert_eq!(parsed.staged.len(), 1);
    assert_eq!(parsed.staged[0].path, "src/a.rs");
    assert_eq!(parsed.staged[0].status, "M ");
    assert_eq!(parsed.unstaged.len(), 1);
    assert_eq!(parsed.unstaged[0].path, "src/b.rs");
    assert_eq!(parsed.untracked.len(), 1);
    assert_eq!(parsed.untracked[0].path, "new.txt");
    assert!(parsed.conflicted.is_empty());
}

#[test]
fn parse_status_handles_rename_original_path() {
    // `R  new\0old\0` must yield one entry, not two.
    let parsed = parse_status("R  src/new.rs\0src/old.rs\0");
    assert_eq!(parsed.staged.len(), 1);
    assert_eq!(parsed.staged[0].path, "src/new.rs");
    assert_eq!(parsed.staged[0].status, "R ");
    assert!(parsed.unstaged.is_empty());
    assert!(parsed.untracked.is_empty());
}

#[test]
fn parse_status_flags_conflicts() {
    let parsed = parse_status("UU src/conflict.rs\0");
    assert_eq!(parsed.conflicted.len(), 1);
    assert_eq!(parsed.conflicted[0].path, "src/conflict.rs");
    assert!(parsed.staged.is_empty());
    assert!(parsed.unstaged.is_empty());
}

#[test]
fn parse_status_ignores_malformed_entries() {
    let parsed = parse_status("M\0\0?? ok.txt\0");
    assert_eq!(parsed.untracked.len(), 1);
    assert!(parsed.staged.is_empty());
}

#[test]
fn parse_log_reads_commits_and_refs() {
    let out = "abc123def4567890\x1fparent1 parent2\x1fAda\x1fada@example.com\x1f1700000000\x1fHEAD -> dev, tag: v1\x1fMerge work\x1e\
                   def456abc7890123\x1f\x1fBob\x1fbob@example.com\x1f1690000000\x1f\x1fInitial\x1e";
    let commits = parse_log(out);
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].hash, "abc123def4567890");
    assert_eq!(commits[0].short_hash, "abc123d");
    assert_eq!(commits[0].parents, vec!["parent1", "parent2"]);
    assert_eq!(commits[0].author, "Ada");
    assert_eq!(commits[0].time, 1_700_000_000);
    assert_eq!(commits[0].subject, "Merge work");
    assert_eq!(commits[0].refs, vec!["HEAD -> dev", "tag: v1"]);
    assert!(commits[1].parents.is_empty());
}

#[test]
fn parse_log_skips_truncated_records() {
    assert!(parse_log("").is_empty());
    assert!(parse_log("only\x1fone\x1ffield\x1e").is_empty());
}

#[test]
fn validate_ref_rejects_option_like_and_malformed_values() {
    assert!(validate_ref("dev").is_ok());
    assert!(validate_ref("feature/x-1").is_ok());
    assert!(validate_ref("--hard").is_err());
    assert!(validate_ref("a..b").is_err());
    assert!(validate_ref("bad name").is_err());
    assert!(validate_ref("").is_err());
}

#[test]
fn validate_paths_rejects_empty_and_newline_paths() {
    assert!(validate_paths(&["src/main.rs".to_string()]).is_ok());
    assert!(validate_paths(&[]).is_err());
    assert!(validate_paths(&["".to_string()]).is_err());
    assert!(validate_paths(&["a\nb".to_string()]).is_err());
}

#[test]
fn auto_create_candidate_names_are_sanitized_and_suffixed() {
    let base = sanitize_branch_name("My Feature");
    assert_eq!(base, "my-feature");
    // The branch is "<sanitized>-<ts>" and the dir embeds the repo name.
    let repo = sanitize_branch_name("hiveField");
    assert_eq!(repo, "hivefield");
    let dir = format!("{repo}-{base}-12345");
    assert_eq!(dir, "hivefield-my-feature-12345");
    assert_eq!(format!("{base}-12345"), "my-feature-12345");
}
