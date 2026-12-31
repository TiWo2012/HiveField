//! Desktop + ntfy notifications for background pane awareness transitions.
//!
//! Config lives at `<config dir>/native-notifications.json`:
//!
//! ```json
//! { "desktop": true, "ntfy": { "server": "https://ntfy.sh", "topic": "" } }
//! ```
//!
//! Missing or corrupt files fall back to defaults (desktop on, ntfy off).
//! Desktop notifications shell out to `notify-send` (Linux), `osascript`
//! (macOS) or PowerShell (Windows) on a worker thread, so a missing or slow
//! notification daemon never blocks the UI. ntfy POSTs run on their own
//! thread too, with a short global timeout.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::awareness::AgentState;

pub const DEFAULT_NTFY_SERVER: &str = "https://ntfy.sh";
const NTFY_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NtfyConfig {
    pub server: String,
    pub topic: String,
}

impl Default for NtfyConfig {
    fn default() -> Self {
        Self {
            server: DEFAULT_NTFY_SERVER.to_string(),
            topic: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationConfig {
    pub desktop: bool,
    pub ntfy: NtfyConfig,
}

impl Default for NotificationConfig {
    fn default() -> Self {
        Self {
            desktop: true,
            ntfy: NtfyConfig::default(),
        }
    }
}

impl NotificationConfig {
    /// Normalize hand-edited or partial config values.
    pub fn sanitized(mut self) -> Self {
        self.ntfy.server = self.ntfy.server.trim().trim_end_matches('/').to_string();
        if !(self.ntfy.server.starts_with("http://") || self.ntfy.server.starts_with("https://"))
            || self.ntfy.server.len() <= "https://".len()
        {
            self.ntfy.server = DEFAULT_NTFY_SERVER.to_string();
        }
        let topic = self.ntfy.topic.trim().trim_matches('/');
        let valid = !topic.is_empty()
            && topic.len() <= 64
            && topic
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        self.ntfy.topic = if valid {
            topic.to_string()
        } else {
            String::new()
        };
        self
    }

    #[allow(dead_code)]
    pub fn ntfy_enabled(&self) -> bool {
        !self.ntfy.topic.is_empty()
    }
}

pub fn notifications_path(config_dir: &Path) -> PathBuf {
    config_dir.join("native-notifications.json")
}

/// Parse a config document tolerantly; malformed text yields defaults.
#[allow(dead_code)]
/// Persist notification configuration as pretty JSON.
pub fn save_notifications(config_dir: &Path, config: &NotificationConfig) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    #[derive(Serialize)]
    struct Wire<'a> {
        desktop: bool,
        ntfy: WireNtfy<'a>,
    }
    #[derive(Serialize)]
    struct WireNtfy<'a> {
        server: &'a str,
        topic: &'a str,
    }
    let wire = Wire {
        desktop: config.desktop,
        ntfy: WireNtfy {
            server: &config.ntfy.server,
            topic: &config.ntfy.topic,
        },
    };
    let json = serde_json::to_string_pretty(&wire).map_err(std::io::Error::other)?;
    let path = notifications_path(config_dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)
}

#[allow(dead_code)]
pub fn parse_notifications(text: &str) -> NotificationConfig {
    match serde_json::from_str::<NotificationConfig>(text) {
        Ok(c) => c.sanitized(),
        Err(_) => NotificationConfig::default(),
    }
}

pub fn load_notifications(config_dir: &Path) -> NotificationConfig {
    let path = notifications_path(config_dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<NotificationConfig>(&text) {
            Ok(c) => c.sanitized(),
            Err(e) => {
                log::warn!(
                    "ignoring unreadable notification config at {}: {e}",
                    path.display()
                );
                NotificationConfig::default()
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => NotificationConfig::default(),
        Err(e) => {
            log::warn!(
                "could not read notification config at {}: {e}",
                path.display()
            );
            NotificationConfig::default()
        }
    }
}

/// Pure decision: should a transition from `prev` to `next` notify the user?
///
/// Only transitions where a pane needs user input (`Waiting`), exits, or a
/// waiting agent exits are worth interrupting for, and only when the pane is
/// not the active focused pane. Output merely settling to `Idle` is not
/// notified (it is too noisy during normal work).
pub fn should_notify(prev: AgentState, next: AgentState, pane_is_active_and_focused: bool) -> bool {
    if pane_is_active_and_focused || prev == next {
        return false;
    }
    matches!(
        (prev, next),
        (AgentState::Working, AgentState::Waiting)
            | (AgentState::Working, AgentState::Exited)
            | (AgentState::Waiting, AgentState::Exited)
    )
}

/// Title/body pair for a notification about `label` reaching `next`.
pub fn notification_text(label: &str, next: AgentState, reason: &str) -> (String, String) {
    match next {
        AgentState::Waiting => (
            format!("{label} needs input"),
            format!("{label} is waiting for you: {reason}."),
        ),
        AgentState::Idle => (
            format!("{label} finished"),
            format!("{label} has settled: {reason}."),
        ),
        AgentState::Exited => (
            format!("{label} exited"),
            format!("{label} is no longer running."),
        ),
        other => (
            format!("{label}: {}", other.label()),
            format!("{label} is {}.", other.label()),
        ),
    }
}

/// ntfy endpoint for a config, or `None` when disabled or invalid.
pub fn ntfy_endpoint(config: &NotificationConfig) -> Option<String> {
    let server = config.ntfy.server.trim().trim_end_matches('/');
    let topic = config.ntfy.topic.trim().trim_matches('/');
    if server.is_empty() || topic.is_empty() || topic.contains(char::is_whitespace) {
        return None;
    }
    Some(format!("{server}/{topic}"))
}

/// Fire a notification through every enabled channel, non-blocking.
pub fn dispatch(config: &NotificationConfig, title: &str, body: &str) {
    if config.desktop {
        let title = title.to_string();
        let body = body.to_string();
        std::thread::spawn(move || notify_desktop(&title, &body));
    }
    if let Some(url) = ntfy_endpoint(config) {
        let title = title.to_string();
        let body = body.to_string();
        std::thread::spawn(move || send_ntfy(&url, &title, &body));
    }
}

/// Command line used for a desktop notification on this platform.
pub fn desktop_command(title: &str, body: &str) -> (String, Vec<String>) {
    #[cfg(target_os = "macos")]
    {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            esc(body),
            esc(title)
        );
        ("osascript".to_string(), vec!["-e".to_string(), script])
    }
    #[cfg(target_os = "windows")]
    {
        // PowerShell toast via the WinRT notification manager; single quotes
        // in the strings are doubled for PowerShell.
        let esc = |s: &str| s.replace('\'', "''");
        let script = format!(
            "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; \
             $t = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
             $n = $t.GetElementsByTagName('text'); \
             $n.Item(0).AppendChild($t.CreateTextNode('{}')) | Out-Null; \
             $n.Item(1).AppendChild($t.CreateTextNode('{}')) | Out-Null; \
             [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('hiveField').Show([Windows.UI.Notifications.ToastNotification]::new($t))",
            esc(title),
            esc(body)
        );
        (
            "powershell".to_string(),
            vec![
                "-NoProfile".to_string(),
                "-NonInteractive".to_string(),
                "-Command".to_string(),
                script,
            ],
        )
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        (
            "notify-send".to_string(),
            vec![
                "--app-name=hiveField".to_string(),
                title.to_string(),
                body.to_string(),
            ],
        )
    }
}

fn notify_desktop(title: &str, body: &str) {
    let (program, args) = desktop_command(title, body);
    match Command::new(&program)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => {}
        Ok(status) => log::warn!("desktop notification via {program} failed: {status}"),
        Err(e) => log::warn!("desktop notification via {program} unavailable: {e}"),
    }
}

fn ascii_header_value(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .take(120)
        .collect()
}

fn send_ntfy(url: &str, title: &str, body: &str) {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(NTFY_TIMEOUT))
        .build();
    let agent: ureq::Agent = config.into();
    let header = ascii_header_value(title);
    match agent
        .post(url)
        .header("Title", header.as_str())
        .header("Tags", "bell")
        .header("Content-Type", "text/plain; charset=utf-8")
        .send(body)
    {
        Ok(_) => log::info!("ntfy notification sent to {url}"),
        Err(e) => log::warn!("ntfy notification to {url} failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_notify_only_for_background_finish_transitions() {
        use AgentState::*;
        // Background pane: working -> waiting / exited and waiting -> exited notify.
        assert!(should_notify(Working, Waiting, false));
        assert!(should_notify(Working, Exited, false));
        assert!(should_notify(Waiting, Exited, false));
        // Output settling to idle is not a notification.
        assert!(!should_notify(Working, Idle, false));
        assert!(!should_notify(Starting, Idle, false));
        assert!(!should_notify(Idle, Waiting, false));
        // Active focused pane is never interrupted.
        assert!(!should_notify(Working, Waiting, true));
        assert!(!should_notify(Working, Idle, true));
        assert!(!should_notify(Working, Exited, true));
        // Other transitions are not notifications.
        assert!(!should_notify(Starting, Working, false));
        assert!(!should_notify(Waiting, Working, false));
        assert!(!should_notify(Working, Working, false));
        assert!(!should_notify(Idle, Exited, false));
        assert!(!should_notify(Exited, Exited, false));
    }

    #[test]
    fn config_defaults_and_sanitization() {
        assert_eq!(
            NotificationConfig::default(),
            NotificationConfig {
                desktop: true,
                ntfy: NtfyConfig::default()
            }
        );
        assert_eq!(NotificationConfig::default().ntfy.server, "https://ntfy.sh");
        assert!(!NotificationConfig::default().ntfy_enabled());

        // Partial JSON fills missing fields with defaults.
        let parsed = parse_notifications(r#"{ "desktop": false }"#);
        assert!(!parsed.desktop);
        assert_eq!(parsed.ntfy, NtfyConfig::default());

        let parsed = parse_notifications(r#"{ "ntfy": { "topic": " /my-topic/ " } }"#);
        assert!(parsed.desktop);
        assert_eq!(parsed.ntfy.server, DEFAULT_NTFY_SERVER);
        assert_eq!(parsed.ntfy.topic, "my-topic");
        assert_eq!(
            ntfy_endpoint(&parsed).as_deref(),
            Some("https://ntfy.sh/my-topic")
        );

        // Bad server/topic get sanitized.
        let parsed =
            parse_notifications(r#"{ "ntfy": { "server": "ftp://x", "topic": "bad topic" } }"#);
        assert_eq!(parsed.ntfy.server, DEFAULT_NTFY_SERVER);
        assert_eq!(parsed.ntfy.topic, "");
        assert_eq!(ntfy_endpoint(&parsed), None);
        let parsed = parse_notifications(
            r#"{ "ntfy": { "server": "http://localhost:8080/", "topic": "a/b" } }"#,
        );
        assert_eq!(parsed.ntfy.server, "http://localhost:8080");
        assert_eq!(parsed.ntfy.topic, "");

        // Corrupt JSON falls back to defaults.
        assert_eq!(
            parse_notifications("{ not json"),
            NotificationConfig::default()
        );
        assert_eq!(parse_notifications("42"), NotificationConfig::default());
    }

    #[test]
    fn config_load_tolerates_missing_and_corrupt_files() {
        let dir = std::env::temp_dir().join(format!("hivefield-notify-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load_notifications(&dir), NotificationConfig::default());
        std::fs::write(notifications_path(&dir), "{ broken").unwrap();
        assert_eq!(load_notifications(&dir), NotificationConfig::default());
        std::fs::write(
            notifications_path(&dir),
            r#"{ "desktop": true, "ntfy": { "server": "https://example.test", "topic": "hf-test" } }"#,
        )
        .unwrap();
        let cfg = load_notifications(&dir);
        assert!(cfg.desktop);
        assert_eq!(
            ntfy_endpoint(&cfg).as_deref(),
            Some("https://example.test/hf-test")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn notification_text_and_desktop_command_shape() {
        let (title, body) =
            notification_text("Claude Code", AgentState::Waiting, "prompt is ready");
        assert_eq!(title, "Claude Code needs input");
        assert!(body.contains("waiting for you"));
        let (title, _) = notification_text("Codex", AgentState::Idle, "output settled");
        assert_eq!(title, "Codex finished");
        let (title, _) = notification_text("Codex", AgentState::Exited, "session ended");
        assert_eq!(title, "Codex exited");

        let (program, args) = desktop_command("Title", "Body");
        assert!(!program.is_empty());
        assert!(!args.is_empty());
        // The title and body end up somewhere in the spawned argv.
        assert!(args.iter().any(|a| a.contains("Title")));
        assert!(args.iter().any(|a| a.contains("Body")));
    }

    #[test]
    fn ascii_header_value_strips_control_and_non_ascii() {
        assert_eq!(
            ascii_header_value("Claude\nneeds café"),
            "Claude?needs caf?"
        );
        assert!(ascii_header_value(&"x".repeat(300)).len() <= 120);
    }
}
