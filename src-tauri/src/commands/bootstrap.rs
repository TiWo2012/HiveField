//! Project bootstrapping for blank directories.
//!
//! When a window opens a directory with nothing in it, the frontend offers to
//! seed it with the files a coding-agent workflow expects — `AGENTS.md`,
//! `README.md`, `.gitignore`, an optional license — and to initialise a git
//! repository with an initial commit. Everything is best-effort and
//! non-destructive: existing files are skipped, never overwritten, and a
//! missing git binary (or unconfigured identity) only produces a warning.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use super::window_cwd;

/// Requested files and git behaviour for [`project_bootstrap`].
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BootstrapOptions {
    /// Human-readable project name used in the generated documents.
    #[serde(default)]
    name: String,
    #[serde(default)]
    agents: bool,
    #[serde(default)]
    readme: bool,
    #[serde(default)]
    gitignore: bool,
    /// `"mit"`, `"isc"`, or `null`/empty for no license.
    #[serde(default)]
    license: Option<String>,
    /// Run `git init` (when needed) and commit the generated files.
    #[serde(default)]
    git: bool,
}

/// Files created (or deliberately left alone) by [`project_bootstrap`].
#[derive(serde::Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BootstrapResult {
    created: Vec<String>,
    skipped: Vec<String>,
    git_initialized: bool,
    committed: bool,
    /// Non-fatal problem (git unavailable, commit failed, …).
    warning: Option<String>,
}

/// IPC command: whether the invoking window's project directory is blank,
/// i.e. it contains no entries other than `.git`. Symlinks count as entries.
#[tauri::command]
pub(crate) fn project_is_empty(window: tauri::WebviewWindow) -> Result<bool, String> {
    let root = window_cwd(&window).map(PathBuf::from)?;
    is_blank(&root)
}

/// IPC command: seed the invoking window's project with starter files and an
/// optional git repository. Files that already exist are reported as skipped.
#[tauri::command]
pub(crate) async fn project_bootstrap(
    window: tauri::WebviewWindow,
    options: BootstrapOptions,
) -> Result<BootstrapResult, String> {
    let root = window_cwd(&window).map(PathBuf::from)?;
    tauri::async_runtime::spawn_blocking(move || bootstrap(&root, options))
        .await
        .map_err(|e| format!("bootstrap task failed: {e}"))?
}

fn is_blank(root: &Path) -> Result<bool, String> {
    let read = std::fs::read_dir(root)
        .map_err(|e| format!("failed to read directory {}: {e}", root.display()))?;
    for entry in read.flatten() {
        if entry.file_name() == ".git" {
            continue;
        }
        return Ok(false);
    }
    Ok(true)
}

fn bootstrap(root: &Path, options: BootstrapOptions) -> Result<BootstrapResult, String> {
    if !root.is_dir() {
        return Err(format!("not a directory: {}", root.display()));
    }

    let name = project_name(root, &options.name);
    let mut result = BootstrapResult::default();

    let mut files: Vec<(&str, String)> = Vec::new();
    if options.agents {
        files.push(("AGENTS.md", agents_doc(&name)));
    }
    if options.readme {
        files.push(("README.md", readme_doc(&name)));
    }
    if options.gitignore {
        files.push((".gitignore", GITIGNORE.to_string()));
    }
    if let Some(license) = options.license.as_deref().and_then(license_text) {
        files.push(("LICENSE", license));
    }

    for (name, content) in files {
        let path = root.join(name);
        if path.exists() {
            result.skipped.push(name.to_string());
            continue;
        }
        std::fs::write(&path, content)
            .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
        result.created.push(name.to_string());
    }

    if options.git {
        let created = result.created.clone();
        git_setup(root, &created, &mut result);
    }

    Ok(result)
}

/// Trim a supplied name, falling back to the directory's last path segment.
fn project_name(root: &Path, requested: &str) -> String {
    let requested = requested.trim();
    if !requested.is_empty() {
        return requested.to_string();
    }
    root.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("project")
        .to_string()
}

fn git_setup(root: &Path, created: &[String], result: &mut BootstrapResult) {
    if !root.join(".git").exists() {
        match run_git(root, &["init", "-q"]) {
            Ok(output) if output.status.success() => result.git_initialized = true,
            Ok(output) => {
                result.warning = Some(git_error("git init", &output));
                return;
            }
            Err(err) => {
                result.warning = Some(err);
                return;
            }
        }
    }

    if created.is_empty() {
        return;
    }

    // Stage and commit only the files this run generated, so bootstrapping an
    // existing repo never sweeps unrelated work into the initial commit.
    let mut add = vec!["add", "--"];
    add.extend(created.iter().map(String::as_str));
    match run_git(root, &add) {
        Ok(output) if output.status.success() => {}
        Ok(output) => {
            result.warning = Some(git_error("git add", &output));
            return;
        }
        Err(err) => {
            result.warning = Some(err);
            return;
        }
    }

    let mut status = vec!["diff", "--cached", "--quiet", "--"];
    status.extend(created.iter().map(String::as_str));

    // Nothing staged for our files (they already existed): no commit.
    match run_git(root, &status) {
        Ok(output) if output.status.success() => return,
        Ok(_) => {}
        Err(err) => {
            result.warning = Some(err);
            return;
        }
    }

    // No signing prompt: the generated commit must not block on a pinentry.
    let mut commit = vec![
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-q",
        "-m",
        "Initial commit",
        "--",
    ];
    commit.extend(created.iter().map(String::as_str));
    match run_git(root, &commit) {
        Ok(output) if output.status.success() => result.committed = true,
        Ok(output) => result.warning = Some(git_error("git commit", &output)),
        Err(err) => result.warning = Some(err),
    }
}

fn run_git(root: &Path, args: &[&str]) -> Result<Output, String> {
    Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|e| format!("failed to run git: {e}"))
}

fn git_error(action: &str, output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr.lines().next().unwrap_or("unknown error").trim();
    format!("{action} failed: {detail}")
}

fn license_text(kind: &str) -> Option<String> {
    let year = current_year();
    let holder = copyright_holder();
    match kind.to_ascii_lowercase().as_str() {
        "mit" => Some(format!(
            "MIT License\n\nCopyright (c) {year} {holder}\n\n\
             Permission is hereby granted, free of charge, to any person obtaining a copy\n\
             of this software and associated documentation files (the \"Software\"), to deal\n\
             in the Software without restriction, including without limitation the rights\n\
             to use, copy, modify, merge, publish, distribute, sublicense, and/or sell\n\
             copies of the Software, and to permit persons to whom the Software is\n\
             furnished to do so, subject to the following conditions:\n\n\
             The above copyright notice and this permission notice shall be included in all\n\
             copies or substantial portions of the Software.\n\n\
             THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR\n\
             IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,\n\
             FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE\n\
             AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER\n\
             LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,\n\
             OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE\n\
             SOFTWARE.\n"
        )),
        "isc" => Some(format!(
            "ISC License\n\nCopyright (c) {year} {holder}\n\n\
             Permission to use, copy, modify, and/or distribute this software for any\n\
             purpose with or without fee is hereby granted, provided that the above\n\
             copyright notice and this permission notice appear in all copies.\n\n\
             THE SOFTWARE IS PROVIDED \"AS IS\" AND THE AUTHOR DISCLAIMS ALL WARRANTIES\n\
             WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF\n\
             MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR\n\
             ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES\n\
             WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN\n\
             ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF\n\
             OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.\n"
        )),
        _ => None,
    }
}

/// `git config user.name` (the global setting works from any directory), with
/// a neutral fallback when git is missing or unconfigured.
fn copyright_holder() -> String {
    Command::new("git")
        .args(["config", "user.name"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "The authors".to_string())
}

/// UTC year from the system clock (no date crate needed).
fn current_year() -> i64 {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let days = (seconds / 86_400) as i64;
    civil_year_from_days(days)
}

/// Howard Hinnant's `civil_from_days`, reduced to the year component.
fn civil_year_from_days(days: i64) -> i64 {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year + 1
    } else {
        year
    }
}

fn agents_doc(name: &str) -> String {
    format!(
        "# AGENTS.md\n\n\
         Guidance for AI coding agents working on **{name}**.\n\n\
         ## Ground rules\n\n\
         - Leave the working tree clean: commit finished work before you stop.\n\
         - Keep changes focused and consistent with the surrounding code.\n\
         - Never commit secrets, build output, or editor/agent configuration.\n\
         - Stage only the files you intend to commit, with a descriptive message.\n\
         - Run the project's build, tests, and linters before committing.\n\
         - If work is incomplete, commit it with a `wip:` prefix and a body that\n\
           explains what works, what does not, and what to do next.\n\n\
         ## Project overview\n\n\
         <!-- What is {name}? Who is it for? What problem does it solve? -->\n\n\
         ## Setup\n\n\
         <!-- Install dependencies and run the project locally. -->\n\n\
         ```sh\n\
         # e.g. bun install && bun run dev\n\
         ```\n\n\
         ## Checks\n\n\
         Run these before committing:\n\n\
         ```sh\n\
         # e.g. bun run build && bun test\n\
         ```\n\n\
         ## Conventions\n\n\
         <!-- Code style, layout, naming, and anything agents must not change. -->\n"
    )
}

fn readme_doc(name: &str) -> String {
    format!(
        "# {name}\n\n\
         A short description of {name}.\n\n\
         ## Getting started\n\n\
         <!-- How to install and run the project. -->\n\n\
         ## Development\n\n\
         <!-- Build, test, and lint commands. -->\n"
    )
}

const GITIGNORE: &str = "\
# OS / editor noise
.DS_Store
Thumbs.db
*.swp

# Secrets and environment
.env
.env.local
.env.*.local

# Dependencies and build output
node_modules/
dist/
build/
target/
__pycache__/
.venv/
*.pyc
";

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> BootstrapOptions {
        BootstrapOptions {
            name: "demo".to_string(),
            agents: true,
            readme: true,
            gitignore: true,
            license: Some("mit".to_string()),
            git: false,
        }
    }

    #[test]
    fn blank_detection_ignores_git_directory() {
        let dir = tempfile::tempdir().unwrap();
        assert!(is_blank(dir.path()).unwrap());
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        assert!(is_blank(dir.path()).unwrap());
        std::fs::write(dir.path().join("README.md"), "hi").unwrap();
        assert!(!is_blank(dir.path()).unwrap());
    }

    #[test]
    fn bootstrap_writes_the_requested_files() {
        let dir = tempfile::tempdir().unwrap();
        let result = bootstrap(dir.path(), options()).unwrap();

        assert_eq!(
            result.created,
            vec!["AGENTS.md", "README.md", ".gitignore", "LICENSE"]
        );
        assert!(!result.git_initialized);

        let agents = std::fs::read_to_string(dir.path().join("AGENTS.md")).unwrap();
        assert!(agents.contains("# AGENTS.md"));
        assert!(agents.contains("**demo**"));
        assert!(agents.contains("## Ground rules"));

        let readme = std::fs::read_to_string(dir.path().join("README.md")).unwrap();
        assert!(readme.contains("# demo"));

        let license = std::fs::read_to_string(dir.path().join("LICENSE")).unwrap();
        assert!(license.starts_with("MIT License"));
    }

    #[test]
    fn bootstrap_never_overwrites_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("README.md"), "keep me").unwrap();

        let result = bootstrap(dir.path(), options()).unwrap();

        assert!(result.skipped.contains(&"README.md".to_string()));
        assert!(!result.created.contains(&"README.md".to_string()));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("README.md")).unwrap(),
            "keep me"
        );
    }

    #[test]
    fn bootstrap_initialises_git_when_requested() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = options();
        opts.git = true;

        let result = bootstrap(dir.path(), opts).unwrap();

        assert!(result.git_initialized);
        assert!(dir.path().join(".git").is_dir());
    }

    #[test]
    fn bootstrap_commits_only_the_generated_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), "pre-existing").unwrap();
        run_git(dir.path(), &["init", "-q"]).unwrap();
        run_git(dir.path(), &["config", "user.name", "Test"]).unwrap();
        run_git(dir.path(), &["config", "user.email", "test@example.com"]).unwrap();

        let mut opts = options();
        opts.git = true;
        let result = bootstrap(dir.path(), opts).unwrap();

        assert!(result.committed, "{:?}", result.warning);
        assert!(!result.git_initialized, "repo already existed");

        let tracked = run_git(dir.path(), &["ls-files"]).unwrap();
        let tracked = String::from_utf8_lossy(&tracked.stdout);
        assert!(tracked.contains("AGENTS.md"));
        assert!(tracked.contains("README.md"));
        assert!(!tracked.contains("notes.txt"));
    }

    #[test]
    fn unknown_license_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = options();
        opts.license = Some("nope".to_string());

        let result = bootstrap(dir.path(), opts).unwrap();

        assert!(!result.created.contains(&"LICENSE".to_string()));
        assert!(!dir.path().join("LICENSE").exists());
    }

    #[test]
    fn year_matches_known_dates() {
        assert_eq!(civil_year_from_days(0), 1970);
        // 2026-11-30 = 20_787 days after the epoch.
        assert_eq!(civil_year_from_days(20_787), 2026);
        // 2024-02-29, a leap day.
        assert_eq!(civil_year_from_days(19_782), 2024);
    }
}
