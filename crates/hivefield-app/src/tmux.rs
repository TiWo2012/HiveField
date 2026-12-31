//! Optional tmux-backed persistent sessions for the native app.
//!
//! When enabled (`native-sessions.json` `{"persistent": true}`), shell/agent
//! panes are launched as tmux clients attached to a deterministic session:
//! `tmux new-session -A -s <name> ...`. `-A` attaches to an existing session
//! instead of failing, so a restored pane reconnects to the shell/agent that
//! kept running in the tmux server after the app closed. Closing a pane kills
//! its tmux session; closing the app only detaches the client.
//!
//! If tmux is not installed, callers fall back to a normal PTY spawn.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

/// Prefix every hiveField-owned tmux session shares.
pub const SESSION_PREFIX: &str = "hivefield-";

/// `tmux -V` output when tmux is installed and runnable.
pub fn version() -> Option<String> {
    let output = Command::new("tmux").arg("-V").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        Some("tmux".to_string())
    } else {
        Some(text)
    }
}

pub fn available() -> bool {
    version().is_some()
}

/// POSIX single-quote a string for a shell command line.
pub fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=+,@%".contains(c))
    {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Join a program and its arguments into a single shell-quoted command line.
pub fn shell_join(program: &str, args: &[String]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(shell_quote(program));
    for arg in args {
        parts.push(shell_quote(arg));
    }
    parts.join(" ")
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Reduce a directory basename to a tmux-safe slug: lowercase ASCII letters,
/// digits and single `-` separators (tmux rejects `.` and `:` in session
/// names and treats them as target syntax).
fn sanitize_basename(cwd: &Path) -> String {
    let base = cwd
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "shell".to_string());
    let mut slug = String::new();
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "shell".to_string()
    } else {
        slug.chars().take(24).collect()
    }
}

/// Deterministic tmux session name for a launch directory + workspace +
/// pane slot: `hivefield-<basename>-<hash>`. The same inputs always produce
/// the same name, so a restored pane re-attaches to its previous session.
pub fn session_name(cwd: &Path, workspace: usize, pane: usize) -> String {
    let base = sanitize_basename(cwd);
    let key = format!("{}\0{}\0{}", cwd.to_string_lossy(), workspace, pane);
    let hash = fnv1a64(key.as_bytes());
    format!("{SESSION_PREFIX}{base}-{:012x}", hash & 0xffff_ffff_ffff)
}

/// Whether a name is safe to pass as a tmux session target.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Build the `tmux` invocation that creates or re-attaches a session.
///
/// `(-A)` makes repeated launches of the same pane re-attach to an existing
/// session. `-c` sets the session's start directory. `command` (the resolved
/// shell/agent or environment command) is shell-quoted into tmux's single
/// `shell-command` argument; tmux only uses it when creating a new session.
pub fn new_session_command(
    name: &str,
    cwd: Option<&Path>,
    command: Option<(&str, &[String])>,
) -> (String, Vec<String>) {
    let mut args = vec![
        "-u".to_string(),
        "new-session".to_string(),
        "-A".to_string(),
        "-s".to_string(),
        name.to_string(),
    ];
    if let Some(dir) = cwd {
        args.push("-c".to_string());
        args.push(dir.to_string_lossy().into_owned());
    }
    if let Some((program, cmd_args)) = command {
        args.push(shell_join(program, cmd_args));
    }
    ("tmux".to_string(), args)
}

/// Arguments for `tmux kill-session -t <name>`.
pub fn kill_args(name: &str) -> Vec<String> {
    vec![
        "kill-session".to_string(),
        "-t".to_string(),
        name.to_string(),
    ]
}

/// Kill a tmux session (and everything running in it). Best-effort.
pub fn kill_session(name: &str) {
    if !valid_name(name) {
        return;
    }
    let _ = Command::new("tmux").args(kill_args(name)).output();
}

/// Whether a tmux session with this exact name exists.
#[allow(dead_code)]
pub fn has_session(name: &str) -> bool {
    if !valid_name(name) {
        return false;
    }
    Command::new("tmux")
        .args(["has-session", "-t", name])
        .output()
        .map(|s| s.status.success())
        .unwrap_or(false)
}

// ---- persistent-session config (`native-sessions.json`) ----

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSettings {
    pub persistent: bool,
}

pub fn config_path(config_dir: &Path) -> PathBuf {
    config_dir.join("native-sessions.json")
}

/// Tolerant load: missing or corrupt files yield defaults.
pub fn load_settings(config_dir: &Path) -> SessionSettings {
    let path = config_path(config_dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<SessionSettings>(&text) {
            Ok(s) => s,
            Err(e) => {
                log::warn!(
                    "ignoring unreadable session settings at {}: {e}",
                    path.display()
                );
                SessionSettings::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => SessionSettings::default(),
        Err(e) => {
            log::warn!("could not read session settings at {}: {e}", path.display());
            SessionSettings::default()
        }
    }
}

pub fn save_settings(config_dir: &Path, settings: &SessionSettings) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let path = config_path(config_dir);
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hivefield-sessions-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn session_names_are_deterministic_and_safe() {
        let cwd = Path::new("/home/me/My Project.v2");
        let a = session_name(cwd, 0, 1);
        let b = session_name(cwd, 0, 1);
        assert_eq!(a, b);
        assert!(a.starts_with("hivefield-my-project-v2-"), "{a}");
        assert!(valid_name(&a), "{a}");
        assert!(a.len() <= 64);
        assert!(a
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    #[test]
    fn session_names_differ_by_cwd_workspace_and_pane() {
        let cwd = Path::new("/tmp/project");
        let base = session_name(cwd, 0, 1);
        assert_ne!(base, session_name(Path::new("/tmp/other"), 0, 1));
        assert_ne!(base, session_name(cwd, 1, 1));
        assert_ne!(base, session_name(cwd, 0, 2));
        // Same basename, different full path still gets a distinct hash.
        assert_ne!(
            session_name(Path::new("/a/proj"), 0, 0),
            session_name(Path::new("/b/proj"), 0, 0)
        );
    }

    #[test]
    fn sanitizes_unusual_basenames() {
        assert_eq!(
            sanitize_basename(Path::new("/tmp/weird : name!")),
            "weird-name"
        );
        assert_eq!(sanitize_basename(Path::new("/tmp/....")), "shell");
        assert_eq!(sanitize_basename(Path::new("/")), "shell");
        let long = sanitize_basename(Path::new(&format!("/tmp/{}", "a".repeat(80))));
        assert_eq!(long.len(), 24);
        assert!(valid_name(&session_name(
            Path::new("/tmp/weird : name!"),
            2,
            3
        )));
    }

    #[test]
    fn command_reattaches_and_quotes_the_wrapped_command() {
        let (program, args) = new_session_command(
            "hivefield-proj-abc",
            Some(Path::new("/tmp/proj")),
            Some((
                "/bin/sh",
                &["-c".to_string(), "echo 'hi there'".to_string()],
            )),
        );
        assert_eq!(program, "tmux");
        assert_eq!(
            &args[..5],
            &["-u", "new-session", "-A", "-s", "hivefield-proj-abc"]
        );
        assert_eq!(&args[5..7], &["-c", "/tmp/proj"]);
        assert_eq!(args[7], "/bin/sh -c 'echo '\\''hi there'\\'''");
        // Shell quoting round-trips tricky args.
        assert_eq!(
            shell_join("tmux", &["a b".into(), "it's".into()]),
            "tmux 'a b' 'it'\\''s'"
        );
    }

    #[test]
    fn command_without_wrapped_command_lets_tmux_start_the_shell() {
        let (_, args) = new_session_command("hivefield-x", None, None);
        assert_eq!(args, vec!["-u", "new-session", "-A", "-s", "hivefield-x"]);
        // No cwd means no -c flag.
        let (_, args) = new_session_command("hivefield-x", Some(Path::new("/tmp")), None);
        assert_eq!(&args[5..], &["-c", "/tmp"]);
        assert_eq!(
            kill_args("hivefield-x"),
            vec!["kill-session", "-t", "hivefield-x"]
        );
    }

    #[test]
    fn session_settings_roundtrip_and_tolerate_bad_files() {
        let dir = temp_dir("cfg");
        assert_eq!(load_settings(&dir), SessionSettings::default());
        assert!(!load_settings(&dir).persistent);
        save_settings(&dir, &SessionSettings { persistent: true }).unwrap();
        assert!(load_settings(&dir).persistent);
        // Partial JSON defaults missing fields.
        std::fs::write(config_path(&dir), r#"{}"#).unwrap();
        assert!(!load_settings(&dir).persistent);
        // Corrupt JSON falls back to defaults.
        std::fs::write(config_path(&dir), "{ not json").unwrap();
        assert_eq!(load_settings(&dir), SessionSettings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn real_tmux_roundtrip_skips_cleanly_when_missing() {
        if !available() {
            return;
        }
        let name = format!("hivefield-test-{}", std::process::id());
        kill_session(&name);
        // Create a detached session through the same argv we spawn with.
        let (_, mut args) = new_session_command(
            &name,
            Some(Path::new("/tmp")),
            Some(("/bin/sh", &["-c".into(), "sleep 30".into()])),
        );
        // Detached (-d) only for the test so we don't need a client terminal.
        args.insert(2, "-d".into());
        let status = Command::new("tmux").args(&args).status().expect("tmux");
        assert!(status.success(), "tmux failed to create test session");
        assert!(has_session(&name));
        kill_session(&name);
        assert!(!has_session(&name));
    }
}
