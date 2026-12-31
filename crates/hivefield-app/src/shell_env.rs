//! Recover the user's shell `PATH` for GUI launches.
//!
//! Apps launched from a desktop launcher (`.desktop` on Linux, Finder/Launchpad
//! on macOS) inherit a minimal system `PATH` rather than the one configured by
//! the user's shell rc files. Agent CLIs and other tools installed under
//! `~/.opencode/bin`, `~/.bun/bin`, `~/.local/bin`, ... then either aren't
//! found or resolve to stale system-wide copies. Query the user's
//! login+interactive shell once at startup and merge its `PATH` ahead of ours.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const START: &str = "__HIVEFIELD_PATH_START__";
const END: &str = "__HIVEFIELD_PATH_END__";
const TIMEOUT: Duration = Duration::from_secs(3);

/// The shell command that prints the shell's `PATH` wrapped in sentinels (so
/// prompt/banner noise from interactive rc files can be ignored).
fn path_command(shell: &str) -> String {
    let is_fish = std::path::Path::new(shell)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "fish");
    if is_fish {
        format!("printf '\\n{START}%s{END}\\n' (string join : $PATH)")
    } else {
        format!("printf '\\n{START}%s{END}\\n' \"$PATH\"")
    }
}

/// Extract the `PATH` between the sentinel markers.
pub fn parse_path(output: &str) -> Option<String> {
    let rest = output.split_once(START)?.1;
    let (path, _) = rest.split_once(END)?;
    let path = path.trim();
    if path.is_empty() || path.contains('\n') || path.contains('\r') || path.contains('\0') {
        return None;
    }
    Some(path.to_string())
}

/// Merge two colon-separated `PATH`s, keeping `first`'s order and then any
/// entries from `second` not already present.
pub fn merge_paths(first: &str, second: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for part in first.split(':').chain(second.split(':')) {
        if part.is_empty() || !seen.insert(part) {
            continue;
        }
        out.push(part);
    }
    out.join(":")
}

/// Run `shell` interactively as a login shell and return its `PATH`.
fn query_shell_path(shell: &str) -> Option<String> {
    if !std::path::Path::new(shell).is_file() {
        return None;
    }
    let mut child = Command::new(shell)
        .args(["-i", "-l", "-c", &path_command(shell)])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("shell-path".into())
        .spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
        });

    let deadline = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    }
    let output = rx.recv_timeout(Duration::from_millis(500)).ok()?;
    parse_path(&output)
}

/// The `PATH` to use for spawned shells/programs: the user's login-shell
/// `PATH` first (so user-installed tools win), followed by the inherited one.
/// Returns `None` when the shell query fails, leaving the inherited `PATH`.
pub fn resolved_path() -> Option<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if cfg!(target_os = "macos") && std::path::Path::new("/bin/zsh").is_file() {
                "/bin/zsh".to_string()
            } else {
                "/bin/sh".to_string()
            }
        });
    let shell_path = query_shell_path(&shell)?;
    let current = std::env::var("PATH").unwrap_or_default();
    let merged = merge_paths(&shell_path, &current);
    if merged.is_empty() {
        None
    } else {
        Some(merged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_path_ignores_noise_around_sentinels() {
        let out = format!("welcome banner\n{START}/home/me/.opencode/bin:/usr/bin{END}\nbye\n");
        assert_eq!(
            parse_path(&out).as_deref(),
            Some("/home/me/.opencode/bin:/usr/bin")
        );
        assert_eq!(
            parse_path(&format!("{START}  /bin  {END}")).as_deref(),
            Some("/bin")
        );
        assert_eq!(parse_path("no markers here"), None);
        assert_eq!(parse_path(&format!("{START}{END}")), None);
        assert_eq!(parse_path(&format!("{START}/bin\n/usr/bin{END}")), None);
        assert_eq!(parse_path(&format!("{END}/bin{START}")), None);
    }

    #[test]
    fn merge_paths_puts_shell_entries_first_and_dedupes() {
        assert_eq!(
            merge_paths(
                "/home/me/.opencode/bin:/usr/bin:/bin",
                "/usr/local/bin:/usr/bin:/bin"
            ),
            "/home/me/.opencode/bin:/usr/bin:/bin:/usr/local/bin"
        );
        assert_eq!(merge_paths("/a:/b", "/b:/c"), "/a:/b:/c");
        assert_eq!(merge_paths("", "/a::/b"), "/a:/b");
        assert_eq!(merge_paths("/a", ""), "/a");
    }

    #[test]
    fn fish_uses_string_join_for_path() {
        assert!(path_command("/usr/bin/fish").contains("string join : $PATH"));
        assert!(path_command("/bin/zsh").contains("\"$PATH\""));
    }
}
