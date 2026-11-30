//! Installable compatibility demo.
//!
//! `hivefield --demo` opens a small sample project instead of the current
//! directory and shows a host-compatibility report (shell, PTY, UTF-8, kitty
//! graphics, WebView, git). The sample project is created once under the
//! app's data directory (or `HF_DEMO_DIR`), so the installer can pre-create
//! the folder and a "hiveField Demo" launcher without shipping a second
//! binary or a bundle of sample files.
//!
//! `hivefield --demo-prepare` creates/refreshes the same project, prints its
//! path, and exits. Provisioning scripts can use it to pre-create the demo
//! without a display; the project is also created by the first `--demo`
//! launch.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

/// Bundle identifier from `tauri.conf.json` (Tauri's app data dir is
/// `<platform data dir>/<identifier>`).
const BUNDLE_IDENTIFIER: &str = "dev.hivefield.terminal";

/// Environment override for the demo project directory (tests/installers).
pub const DEMO_DIR_ENV: &str = "HF_DEMO_DIR";

/// Environment flag set by `main()` for a `--demo` launch, read by the
/// `demo_report` IPC command.
pub const DEMO_ACTIVE_ENV: &str = "HF_DEMO_ACTIVE";

/// Resolve the demo project directory: `HF_DEMO_DIR` when set, otherwise the
/// app's data dir plus `demo`.
pub fn demo_dir() -> Result<PathBuf, String> {
    if let Ok(dir) = std::env::var(DEMO_DIR_ENV) {
        let dir = dir.trim();
        if !dir.is_empty() {
            return Ok(PathBuf::from(dir));
        }
    }
    let data = dirs::data_dir().ok_or_else(|| "platform data directory unavailable".to_string())?;
    Ok(data.join(BUNDLE_IDENTIFIER).join("demo"))
}

/// Whether this process was started with `--demo`. `main()` sets the flag
/// only after the sample project was prepared successfully, so a failed demo
/// setup falls back to the normal UI instead of a half-initialised demo.
pub fn is_active() -> bool {
    std::env::var_os(DEMO_ACTIVE_ENV).is_some()
}

/// Prepare the demo project and make it this process's launch directory.
/// Called by `main()` before the Tauri app boots.
pub fn prepare_launch() -> Result<PathBuf, String> {
    let dir = demo_dir()?;
    prepare_in(&dir)?;
    let canonical = dir.canonicalize().unwrap_or(dir);
    std::env::set_current_dir(&canonical).map_err(|e| {
        format!(
            "failed to enter demo directory {}: {e}",
            canonical.display()
        )
    })?;
    std::env::set_var(DEMO_ACTIVE_ENV, "1");
    std::env::set_var(DEMO_DIR_ENV, &canonical);
    Ok(canonical)
}

/// Prepare the demo project without starting the app (`--demo-prepare`).
pub fn prepare_cli() -> Result<PathBuf, String> {
    let dir = demo_dir()?;
    prepare_in(&dir)?;
    Ok(dir.canonicalize().unwrap_or(dir))
}

/// Create the sample files/idempotently; user edits are never overwritten.
pub fn prepare_in(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|e| format!("failed to create demo directory {}: {e}", dir.display()))?;

    write_if_missing(dir, "README.md", README)?;
    write_if_missing(dir, "todo.txt", TODO_TXT)?;
    write_if_missing(dir, "notes.md", NOTES)?;
    write_if_missing(dir, "hello.sh", HELLO_SH)?;
    write_if_missing(dir, "hello.ps1", HELLO_PS1)?;
    write_if_missing(dir, ".gitignore", "*.log\n")?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(dir.join("hello.sh")) {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            let _ = fs::set_permissions(dir.join("hello.sh"), perms);
        }
    }

    init_git(dir);
    Ok(())
}

/// Write `contents` only when the file does not exist yet.
fn write_if_missing(dir: &Path, name: &str, contents: &str) -> Result<(), String> {
    let path = dir.join(name);
    if path.exists() {
        return Ok(());
    }
    fs::write(&path, contents)
        .map_err(|e| format!("failed to write demo file {}: {e}", path.display()))
}

/// Initialise a committed git repository (best-effort). The demo's right
/// sidebar and git shortcuts are only meaningful inside a repository, and the
/// sample project is throwaway, so committing the seeded files is safe.
fn init_git(dir: &Path) {
    if dir.join(".git").exists() {
        return;
    }
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .map(|out| out.status.success())
            .unwrap_or(false)
    };
    if !git(&["init", "-q"]) {
        return;
    }
    let _ = git(&["add", "-A"]);
    let _ = git(&[
        "-c",
        "user.name=hiveField Demo",
        "-c",
        "user.email=demo@hivefield.invalid",
        "commit",
        "-q",
        "-m",
        "Seed the hiveField demo project",
    ]);
}

/// IPC command: the host compatibility report shown by the demo overlay.
#[tauri::command]
pub(crate) fn demo_report() -> Value {
    report()
}

/// Host compatibility report for the demo overlay (`demo_report` IPC).
pub fn report() -> Value {
    let dir = demo_dir()
        .map(|p| p.canonicalize().unwrap_or(p).to_string_lossy().into_owned())
        .unwrap_or_else(|e| format!("(unavailable: {e})"));
    let checks = vec![
        shell_check(),
        pty_check(),
        unicode_check(),
        graphics_check(),
        webview_check(),
        git_check(),
    ];
    let ok = checks.iter().filter(|c| c["status"] == "ok").count();
    let warn = checks.iter().filter(|c| c["status"] == "warn").count();
    let fail = checks.iter().filter(|c| c["status"] == "fail").count();
    let summary = if fail == 0 && warn == 0 {
        format!("All {ok} compatibility checks passed.")
    } else {
        format!("{ok} ok, {warn} warnings, {fail} failed.")
    };
    json!({
        "active": is_active(),
        "dir": dir,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "version": env!("CARGO_PKG_VERSION"),
        "checks": checks,
        "summary": summary,
    })
}

fn check(id: &str, label: &str, status: &str, detail: String) -> Value {
    json!({ "id": id, "label": label, "status": status, "detail": detail })
}

/// The shell a session will run.
fn shell_check() -> Value {
    let (status, detail) = if cfg!(windows) {
        let shell = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string());
        let ok = Path::new(&shell).exists() || shell.eq_ignore_ascii_case("cmd.exe");
        (
            if ok { "ok" } else { "fail" },
            format!("{shell} (PTY sessions use the Windows shell)"),
        )
    } else {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        let ok = Path::new(&shell).exists();
        (
            if ok { "ok" } else { "fail" },
            format!("{shell} ({})", if ok { "found" } else { "not found" }),
        )
    };
    check("shell", "Shell", status, detail)
}

/// Whether the platform's PTY device/runtime is available.
fn pty_check() -> Value {
    #[cfg(unix)]
    {
        let device = Path::new("/dev/ptmx");
        let ok = device.exists();
        check(
            "pty",
            "PTY",
            if ok { "ok" } else { "fail" },
            format!(
                "{} ({})",
                device.display(),
                if ok { "available" } else { "missing" }
            ),
        )
    }
    #[cfg(not(unix))]
    {
        check(
            "pty",
            "PTY",
            "ok",
            "ConPTY is provided by Windows 10/11".to_string(),
        )
    }
}

/// UTF-8 locale check; a non-UTF-8 locale garbles box drawing and emoji.
fn unicode_check() -> Value {
    if cfg!(windows) {
        return check(
            "unicode",
            "Unicode / UTF-8",
            "ok",
            "Windows uses the app's Unicode terminal stack".to_string(),
        );
    }
    let keys = ["LC_ALL", "LC_CTYPE", "LANG"];
    let mut found = Vec::new();
    for key in keys {
        if let Ok(value) = std::env::var(key) {
            let lower = value.to_ascii_lowercase();
            if (lower.contains("utf-8") || lower.contains("utf8")) && !value.trim().is_empty() {
                found.push(format!("{key}={value}"));
            }
        }
    }
    if found.is_empty() {
        check(
            "unicode",
            "Unicode / UTF-8",
            "warn",
            "No UTF-8 locale detected; set LANG to e.g. en_US.UTF-8".to_string(),
        )
    } else {
        check("unicode", "Unicode / UTF-8", "ok", found.join(", "))
    }
}

/// Kitty graphics protocol support is compiled into every build.
fn graphics_check() -> Value {
    check(
        "graphics",
        "Inline images",
        "ok",
        "Kitty graphics protocol enabled (try icat or chafa in a pane)".to_string(),
    )
}

/// The platform WebView version (the terminal's UI runtime).
fn webview_check() -> Value {
    match tauri::webview_version() {
        Ok(version) => check("webview", "WebView", "ok", version),
        Err(e) => check(
            "webview",
            "WebView",
            "warn",
            format!("could not read the WebView version: {e}"),
        ),
    }
}

/// Git powers worktrees and the right sidebar; the demo works without it.
fn git_check() -> Value {
    let output = Command::new("git").arg("--version").output();
    match output {
        Ok(out) if out.status.success() => {
            let version = String::from_utf8_lossy(&out.stdout).trim().to_string();
            check("git", "Git", "ok", version)
        }
        _ => check(
            "git",
            "Git",
            "warn",
            "git not found; worktrees and the git sidebar are disabled".to_string(),
        ),
    }
}

const README: &str = "\
# hiveField demo project

This throwaway project is created by `hivefield --demo` so you can try the
terminal without touching your own repositories. It is safe to edit or delete.

Things to try:

- Click a pane and run `./hello.sh` (macOS/Linux) or `./hello.ps1`
  (Windows).
- Open the **Todo.txt** pane to see the built-in task renderer.
- Press `Ctrl+Shift+E` to split a pane, `Ctrl+Shift+T` to open a new session,
  and `Ctrl+Shift+P` for the command palette.
- Press `Ctrl+Shift+F` to search the scrollback.
- Open **Settings -> Updates** to see the update source and version.

The compatibility report shown at launch lists what hiveField detected on
this machine (shell, PTY, UTF-8, inline images, WebView, git). Run
`hivefield --doctor` any time for the full diagnostics blob.
";

const TODO_TXT: &str = "\
2026-11-30 Try the hiveField demo workspace
2026-11-30 Run ./hello.sh (or ./hello.ps1) in a pane
2026-11-30 Split a pane with Ctrl+Shift+E
2026-11-30 Open the command palette with Ctrl+Shift+P
2026-11-30 Check Settings -> Updates for the update source
";

const NOTES: &str = "\
# Demo notes

The demo project lives in the app data directory, not in your home directory
root. Delete this folder to reset the demo; the next `--demo` launch recreates
it.

Sessions opened here are ordinary shells. Nothing is installed into your
repositories and no worktrees are created unless you start an agent session.
";

const HELLO_SH: &str = "\
#!/bin/sh
printf 'Hello from the hiveField demo!\\n'
printf 'Shell: %s\\n' \"${SHELL:-sh}\"
uname -a 2>/dev/null || true
";

const HELLO_PS1: &str = "\
Write-Host 'Hello from the hiveField demo!'
Write-Host \"PowerShell: $($PSVersionTable.PSVersion)\"
Get-ComputerInfo | Select-Object OsName, OsVersion, CsSystemType
";

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn prepare_creates_the_sample_project() {
        let dir = tempdir().unwrap();
        prepare_in(dir.path()).unwrap();
        for name in [
            "README.md",
            "todo.txt",
            "notes.md",
            "hello.sh",
            "hello.ps1",
            ".gitignore",
        ] {
            assert!(dir.path().join(name).is_file(), "missing {name}");
        }
        let readme = fs::read_to_string(dir.path().join("README.md")).unwrap();
        assert!(readme.contains("hiveField demo project"));
    }

    #[test]
    fn prepare_is_idempotent_and_keeps_user_edits() {
        let dir = tempdir().unwrap();
        prepare_in(dir.path()).unwrap();
        fs::write(dir.path().join("notes.md"), "my notes").unwrap();
        prepare_in(dir.path()).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("notes.md")).unwrap(),
            "my notes"
        );
    }

    #[test]
    fn report_has_the_expected_shape() {
        let report = report();
        assert!(report["checks"].as_array().is_some_and(|a| a.len() >= 6));
        assert!(report["summary"].as_str().is_some_and(|s| !s.is_empty()));
    }

    #[test]
    fn demo_dir_honours_the_env_override() {
        // This test only checks the non-empty override branch; environment
        // mutation is process-global, so it restores the previous value.
        let previous = std::env::var_os(DEMO_DIR_ENV);
        std::env::set_var(DEMO_DIR_ENV, "/tmp/hivefield-demo-test");
        assert_eq!(
            demo_dir().unwrap(),
            PathBuf::from("/tmp/hivefield-demo-test")
        );
        match previous {
            Some(value) => std::env::set_var(DEMO_DIR_ENV, value),
            None => std::env::remove_var(DEMO_DIR_ENV),
        }
    }
}
