//! Optional tmux-backed persistent sessions.
//!
//! A normal hiveField PTY dies with the app process: closing the window or a
//! crash takes every shell and coding agent down with it. When the user opts
//! in (`Settings → Sessions → Persistent sessions`), each session is instead a
//! tmux *client* attached to a tmux server that lives outside the app. Closing
//! the window (or crashing) only detaches the client; the agent keeps running
//! in the background, and the next launch re-attaches by session key.
//!
//! Sessions are named `hivefield-<key>`, where `<key>` is a random id the
//! frontend stores in the panel's serialized params. The session's agent mode
//! is stored in a tmux user option (`@hf_mode`) so orphaned sessions can be
//! listed and re-attached with the right mode even when the saved layout is
//! gone.
//!
//! Everything degrades gracefully: if tmux is not installed, spawning falls
//! back to a plain PTY and `available()` reports false so the UI can explain
//! why persistence is off.

use std::process::Command;

/// Prefix every hiveField-owned tmux session shares.
pub const SESSION_PREFIX: &str = "hivefield-";
/// tmux user option holding the session's agent mode id.
const MODE_OPTION: &str = "@hf_mode";
/// tmux user option holding a display title for orphan re-attach.
const TITLE_OPTION: &str = "@hf_title";

/// Whether tmux is installed and runnable. `None` when it is not.
pub fn version() -> Option<String> {
    let output = Command::new("tmux").arg("-V").output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// True when tmux is available.
pub fn available() -> bool {
    version().is_some()
}

/// Whether `key` is safe to use as a tmux session-name suffix.
///
/// Keys come from the frontend (a UUID) but are also accepted from restored
/// workspace files, so validate strictly rather than trusting them: letters,
/// digits, `-` and `_`, 1–64 bytes. No dots, colons or whitespace, so a name
/// can never be mistaken for a tmux target prefix or shell syntax.
pub fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The tmux session name for a key (`hivefield-<key>`), or `None` when the
/// key is invalid.
pub fn session_name(key: &str) -> Option<String> {
    valid_key(key).then(|| format!("{SESSION_PREFIX}{key}"))
}

/// Extract the frontend key from a tmux session name.
pub fn key_from_name(name: &str) -> Option<&str> {
    name.strip_prefix(SESSION_PREFIX)
        .filter(|key| valid_key(key))
}

/// Whether a tmux session with this exact name currently exists.
pub fn has_session(name: &str) -> bool {
    Command::new("tmux")
        .args(["has-session", "-t", name])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Kill a tmux session (and everything running in it). Best-effort: a session
/// that already exited is not an error.
pub fn kill_session(name: &str) {
    let _ = Command::new("tmux")
        .args(["kill-session", "-t", name])
        .status();
}

/// Record the session's agent mode/title as tmux user options, so a detached
/// session can be listed and re-attached after a crash or layout loss.
pub fn set_metadata(name: &str, mode: &str, title: Option<&str>) {
    let _ = Command::new("tmux")
        .args(["set-option", "-t", name, MODE_OPTION, mode])
        .status();
    if let Some(title) = title {
        let _ = Command::new("tmux")
            .args(["set-option", "-t", name, TITLE_OPTION, title])
            .status();
    }
}

/// A hiveField-owned tmux session, as reported to the UI.
#[derive(Clone, Debug, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TmuxSession {
    /// The frontend key (session name without the prefix).
    pub key: String,
    /// Full tmux session name.
    pub name: String,
    /// Agent mode id recorded on creation (`raw` for a plain shell).
    pub mode: String,
    /// Session display title recorded on creation, when known.
    pub title: Option<String>,
    /// Working directory the session started in.
    pub cwd: Option<String>,
    /// Whether at least one tmux client is currently attached.
    pub attached: bool,
    /// Creation time (epoch seconds, tmux's `session_created`).
    pub created_at: u64,
}

/// Parse one `list-sessions` line into a [`TmuxSession`].
///
/// Format (tab separated, in this order):
/// `name, path, created, attached, @hf_mode, @hf_title`.
pub fn parse_session_line(line: &str) -> Option<TmuxSession> {
    let mut fields = line.split('\t');
    let name = fields.next()?;
    let key = key_from_name(name)?.to_string();
    let cwd = fields.next().filter(|s| !s.is_empty()).map(str::to_string);
    let created_at = fields.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let attached = fields
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0)
        > 0;
    let mode = fields
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("raw")
        .to_string();
    let title = fields.next().filter(|s| !s.is_empty()).map(str::to_string);
    Some(TmuxSession {
        key,
        name: name.to_string(),
        mode,
        title,
        cwd,
        attached,
        created_at,
    })
}

/// Every live hiveField-owned tmux session (attached and detached), sorted by
/// creation time. Empty when tmux is missing or no sessions exist.
pub fn list_sessions() -> Vec<TmuxSession> {
    let format = "#{session_name}\t#{session_path}\t#{session_created}\t#{session_attached}\t#{@hf_mode}\t#{@hf_title}";
    let output = match Command::new("tmux")
        .args(["list-sessions", "-F", format])
        .output()
    {
        Ok(output) if output.status.success() => output,
        _ => return Vec::new(),
    };
    let mut sessions: Vec<TmuxSession> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse_session_line)
        .collect();
    sessions.sort_by_key(|s| (s.created_at, s.key.clone()));
    sessions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_uuid_style_keys() {
        assert!(valid_key("0f8c2a5e-3f1b-4b7a-9d2c-1a2b3c4d5e6f"));
        assert!(valid_key("abc_DEF-123"));
    }

    #[test]
    fn rejects_unsafe_or_empty_keys() {
        assert!(!valid_key(""));
        assert!(!valid_key("has space"));
        assert!(!valid_key("a.b"));
        assert!(!valid_key("a:b"));
        assert!(!valid_key("a/b"));
        assert!(!valid_key("a;rm"));
        assert!(!valid_key(&"a".repeat(65)));
    }

    #[test]
    fn names_are_prefixed_and_round_trip() {
        let name = session_name("abc").unwrap();
        assert_eq!(name, "hivefield-abc");
        assert_eq!(key_from_name(&name), Some("abc"));
        assert_eq!(key_from_name("not-hivefield"), None);
        assert_eq!(key_from_name("hivefield-"), None);
    }

    #[test]
    fn parses_a_list_session_line() {
        let line = "hivefield-abc\t/home/me/proj\t1700000000\t1\topencode\tmy agent";
        let session = parse_session_line(line).unwrap();
        assert_eq!(session.key, "abc");
        assert_eq!(session.name, "hivefield-abc");
        assert_eq!(session.mode, "opencode");
        assert_eq!(session.title.as_deref(), Some("my agent"));
        assert_eq!(session.cwd.as_deref(), Some("/home/me/proj"));
        assert!(session.attached);
        assert_eq!(session.created_at, 1_700_000_000);
    }

    #[test]
    fn ignores_sessions_without_our_prefix_or_metadata() {
        assert!(parse_session_line("other-session\t/tmp\t1\t0\t\t").is_none());
        // Missing metadata still parses: mode falls back to "raw".
        let line = "hivefield-k\t/tmp\t5\t0\t\t";
        let session = parse_session_line(line).unwrap();
        assert_eq!(session.mode, "raw");
        assert_eq!(session.title, None);
        assert!(!session.attached);
    }
}
