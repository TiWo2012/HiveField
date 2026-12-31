//! Docker/SSH execution-environment profiles for the native app.
//!
//! Profiles live in `<config>/dev.hivefield.terminal/native-environments.json`
//! and mirror the Tauri backend's `EnvironmentSpec` semantics
//! (`src-tauri/src/environment.rs`): Docker runs a disposable container with
//! the pane's cwd bind-mounted at the same path, SSH opens a forwarded remote
//! login shell in `remoteDir`. Builders produce `(program, args, env)` passed
//! directly to the PTY; user-provided extra args are never handed to a local
//! shell, and the remote `cd` path is shell-quoted.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

/// A saved execution-environment profile (`name`, `kind`, Docker/SSH fields).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EnvProfile {
    pub name: String,
    /// `docker` or `ssh`.
    pub kind: String,
    pub image: String,
    #[serde(deserialize_with = "de_args")]
    pub docker_args: Vec<String>,
    pub root: bool,
    pub privileged: bool,
    pub host_network: bool,
    pub x11: bool,
    pub mount_cwd: bool,
    pub host: String,
    pub user: String,
    pub port: u16,
    pub identity_file: String,
    pub remote_dir: String,
    #[serde(deserialize_with = "de_args")]
    pub ssh_args: Vec<String>,
}

impl Default for EnvProfile {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: String::new(),
            image: String::new(),
            docker_args: Vec::new(),
            root: false,
            privileged: false,
            host_network: false,
            x11: false,
            mount_cwd: true,
            host: String::new(),
            user: String::new(),
            port: 0,
            identity_file: String::new(),
            remote_dir: String::new(),
            ssh_args: Vec::new(),
        }
    }
}

/// Accept either a shell-like argument string (`"--cap-add SYS_ADMIN"`) or a
/// JSON array of strings (`["--cap-add", "SYS_ADMIN"]`).
fn de_args<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Args {
        String(String),
        List(Vec<String>),
    }
    let args = Args::deserialize(deserializer)?;
    Ok(match args {
        Args::String(s) => split_args(&s),
        Args::List(list) => list,
    })
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct EnvFile {
    profiles: Vec<EnvProfile>,
}

/// A fully resolved process to spawn for a pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvCommand {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Container name to force-remove when the pane closes (`docker` only).
    pub container: Option<String>,
}

/// Parse profiles from JSON, skipping invalid entries (unknown kind, empty
/// name, SSH without a host).
pub fn parse_profiles(json: &str) -> Vec<EnvProfile> {
    let Ok(file) = serde_json::from_str::<EnvFile>(json) else {
        return Vec::new();
    };
    file.profiles
        .into_iter()
        .filter(|p| validate(p).is_ok())
        .map(|mut p| {
            p.name = p.name.trim().to_string();
            p.kind = p.kind.trim().to_ascii_lowercase();
            p
        })
        .collect()
}

/// Validate a profile, returning a human-readable reason when unusable.
pub fn validate(profile: &EnvProfile) -> Result<(), String> {
    let name = profile.name.trim();
    if name.is_empty() {
        return Err("environment profile has no name".into());
    }
    match profile.kind.trim().to_ascii_lowercase().as_str() {
        "docker" => Ok(()),
        "ssh" => {
            if profile.host.trim().is_empty() {
                Err(format!("SSH environment {name:?} has no host configured"))
            } else {
                Ok(())
            }
        }
        "" => Err(format!("environment {name:?} has no kind configured")),
        other => Err(format!("unknown environment kind: {other}")),
    }
}

pub fn profiles_path(config_dir: &Path) -> PathBuf {
    config_dir.join("native-environments.json")
}

/// Write profiles as pretty JSON in the same shape `load_profiles` reads.
pub fn save_profiles(config_dir: &Path, profiles: &[EnvProfile]) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    #[derive(Serialize)]
    struct File<'a> {
        profiles: &'a [EnvProfile],
    }
    let json = serde_json::to_string_pretty(&File { profiles }).map_err(std::io::Error::other)?;
    let path = profiles_path(config_dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)
}

/// Tolerant load: missing/corrupt files yield no profiles.
pub fn load_profiles(config_dir: &Path) -> Vec<EnvProfile> {
    let path = profiles_path(config_dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => parse_profiles(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            log::warn!("could not read environments at {}: {e}", path.display());
            Vec::new()
        }
    }
}

/// Build the process that owns a pane's PTY for `profile`.
pub fn build_command(
    profile: &EnvProfile,
    cwd: Option<&Path>,
    session_id: u64,
) -> Result<EnvCommand, String> {
    validate(profile)?;
    match profile.kind.trim().to_ascii_lowercase().as_str() {
        "docker" => Ok(docker_command(profile, cwd, session_id)),
        "ssh" => ssh_command(profile),
        other => Err(format!("unknown environment kind: {other}")),
    }
}

fn docker_command(profile: &EnvProfile, cwd: Option<&Path>, session_id: u64) -> EnvCommand {
    let container = container_name(profile, session_id);
    let image = if profile.image.trim().is_empty() {
        "ubuntu:24.04"
    } else {
        profile.image.trim()
    };

    let mut args: Vec<String> = vec![
        "run".into(),
        "--rm".into(),
        "-it".into(),
        "--init".into(),
        "--name".into(),
        container.clone(),
        "--hostname".into(),
        format!("hivefield-{session_id}"),
        "--label".into(),
        format!("hivefield.session={session_id}"),
    ];

    if profile.mount_cwd {
        if let Some(dir) = cwd {
            let dir = dir.to_string_lossy();
            args.push("-v".into());
            args.push(format!("{dir}:{dir}"));
            args.push("-w".into());
            args.push(dir.into_owned());
        }
    }

    if profile.root {
        args.push("--user".into());
        args.push("0:0".into());
    }
    if profile.privileged {
        args.push("--privileged".into());
    }
    if profile.host_network {
        args.push("--network".into());
        args.push("host".into());
    }
    args.push("-e".into());
    args.push("TERM=xterm-256color".into());

    if profile.x11 {
        if let Ok(display) = std::env::var("DISPLAY") {
            if !display.trim().is_empty() {
                args.push("-e".into());
                args.push(format!("DISPLAY={display}"));
            }
        }
        if Path::new("/tmp/.X11-unix").exists() {
            args.push("-v".into());
            args.push("/tmp/.X11-unix:/tmp/.X11-unix:rw".into());
        }
        if let Ok(auth) = std::env::var("XAUTHORITY") {
            if Path::new(&auth).is_file() {
                args.push("-v".into());
                args.push(format!("{auth}:/tmp/.Xauthority:ro"));
                args.push("-e".into());
                args.push("XAUTHORITY=/tmp/.Xauthority".into());
            }
        }
    }

    args.extend(profile.docker_args.iter().cloned());
    args.push(image.to_string());
    args.push("/bin/sh".into());
    args.push("-lc".into());
    args.push("exec \"${SHELL:-sh}\" -l".into());

    EnvCommand {
        program: "docker".into(),
        args,
        env: vec![("TERM".into(), "xterm-256color".into())],
        container: Some(container),
    }
}

fn ssh_command(profile: &EnvProfile) -> Result<EnvCommand, String> {
    let host = profile.host.trim();
    if host.is_empty() {
        return Err("SSH environment has no host configured".into());
    }
    let mut args: Vec<String> = vec!["-tt".into()];
    if profile.x11 {
        args.push("-X".into());
    }
    if profile.port != 0 && profile.port != 22 {
        args.push("-p".into());
        args.push(profile.port.to_string());
    }
    if !profile.identity_file.trim().is_empty() {
        args.push("-i".into());
        args.push(profile.identity_file.trim().to_string());
    }
    args.extend(profile.ssh_args.iter().cloned());

    let dest = if profile.user.trim().is_empty() {
        host.to_string()
    } else {
        format!("{}@{host}", profile.user.trim())
    };
    args.push(dest);

    let shell = "exec \"${SHELL:-sh}\" -l";
    let remote_command = if profile.remote_dir.trim().is_empty() {
        shell.to_string()
    } else {
        format!(
            "cd -- {} && {shell}",
            shell_quote(profile.remote_dir.trim())
        )
    };
    args.push(remote_command);

    Ok(EnvCommand {
        program: "ssh".into(),
        args,
        env: vec![("TERM".into(), "xterm-256color".into())],
        container: None,
    })
}

/// `hivefield-<id>-<slug>`, constrained to characters Docker accepts.
fn container_name(profile: &EnvProfile, session_id: u64) -> String {
    let mut slug: String = profile
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    while slug.contains("--") {
        slug = slug.replace("--", "-");
    }
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        format!("hivefield-{session_id}")
    } else {
        let slug: String = slug.chars().take(32).collect();
        format!("hivefield-{session_id}-{slug}")
    }
}

/// Force-remove a per-pane container (best effort, detached).
pub fn cleanup_container(name: &str) {
    if name.trim().is_empty() {
        return;
    }
    let name = name.to_string();
    std::thread::spawn(move || {
        let _ = std::process::Command::new("docker")
            .args(["rm", "-f", &name])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output();
    });
}

/// POSIX single-quote a string for the remote login shell.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Split a user-provided argument string into words, honoring single quotes,
/// double quotes, backslash escapes, and whitespace (same rules as
/// `src-tauri/src/environment.rs`).
pub fn split_args(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            None => match ch {
                '\'' | '"' => quote = Some(ch),
                c if c.is_whitespace() => {
                    if !current.is_empty() {
                        out.push(std::mem::take(&mut current));
                    }
                }
                c => current.push(c),
            },
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docker() -> EnvProfile {
        EnvProfile {
            name: "dev container".into(),
            kind: "docker".into(),
            image: "ubuntu:24.04".into(),
            root: true,
            ..Default::default()
        }
    }

    #[test]
    fn docker_builds_a_container_with_the_cwd_mounted() {
        let cmd = build_command(&docker(), Some(Path::new("/tmp/proj")), 7).unwrap();
        assert_eq!(cmd.program, "docker");
        assert_eq!(cmd.container.as_deref(), Some("hivefield-7-dev-container"));
        let joined = cmd.args.join(" ");
        assert!(joined.starts_with("run --rm -it --init"));
        assert!(joined.contains("--name hivefield-7-dev-container"));
        assert!(joined.contains("-v /tmp/proj:/tmp/proj"));
        assert!(joined.contains("-w /tmp/proj"));
        assert!(joined.contains("--user 0:0"));
        assert!(joined.contains("ubuntu:24.04"));
        assert!(joined.ends_with("/bin/sh -lc exec \"${SHELL:-sh}\" -l"));
        assert!(cmd
            .env
            .iter()
            .any(|(k, v)| k == "TERM" && v == "xterm-256color"));
    }

    #[test]
    fn docker_defaults_image_and_can_skip_mounting() {
        let p = EnvProfile {
            image: "  ".into(),
            mount_cwd: false,
            root: false,
            ..docker()
        };
        let cmd = build_command(&p, Some(Path::new("/tmp/proj")), 2).unwrap();
        let joined = cmd.args.join(" ");
        assert!(joined.contains("ubuntu:24.04"));
        assert!(!joined.contains("-v /tmp/proj"));
        assert!(!joined.contains("--user"));
    }

    #[test]
    fn docker_supports_machine_like_and_x11_options() {
        let profile = EnvProfile {
            privileged: true,
            host_network: true,
            x11: true,
            docker_args: vec![
                "--cap-add=SYS_ADMIN".into(),
                "--env".into(),
                "FOO=bar baz".into(),
            ],
            ..docker()
        };
        let cmd = build_command(&profile, None, 3).unwrap();
        let joined = cmd.args.join(" ");
        assert!(joined.contains("--privileged"));
        assert!(joined.contains("--network host"));
        assert!(joined.contains("--cap-add=SYS_ADMIN"));
        assert!(joined.contains("--env FOO=bar baz"));
        if std::env::var("DISPLAY")
            .ok()
            .is_some_and(|d| !d.trim().is_empty())
        {
            assert!(joined.contains("DISPLAY="));
        }
    }

    #[test]
    fn ssh_builds_a_forwarded_remote_shell() {
        let profile = EnvProfile {
            name: "prod".into(),
            kind: "ssh".into(),
            host: "devbox.example".into(),
            user: "agent".into(),
            port: 2222,
            identity_file: "/home/me/.ssh/id_ed25519".into(),
            remote_dir: "/srv/my project".into(),
            x11: true,
            ssh_args: vec!["-o".into(), "StrictHostKeyChecking=accept-new".into()],
            ..Default::default()
        };
        let cmd = build_command(&profile, None, 9).unwrap();
        assert_eq!(cmd.program, "ssh");
        assert_eq!(cmd.container, None);
        let joined = cmd.args.join(" ");
        assert!(joined.contains("-tt"));
        assert!(joined.contains("-X"));
        assert!(joined.contains("-p 2222"));
        assert!(joined.contains("-i /home/me/.ssh/id_ed25519"));
        assert!(joined.contains("-o StrictHostKeyChecking=accept-new"));
        assert!(joined.contains("agent@devbox.example"));
        assert!(joined.ends_with("cd -- '/srv/my project' && exec \"${SHELL:-sh}\" -l"));
    }

    #[test]
    fn ssh_defaults_port_and_user_and_omits_empty_remote_dir() {
        let profile = EnvProfile {
            name: "box".into(),
            kind: "ssh".into(),
            host: "box".into(),
            port: 22,
            ..Default::default()
        };
        let cmd = build_command(&profile, None, 1).unwrap();
        assert_eq!(cmd.args, vec!["-tt", "box", "exec \"${SHELL:-sh}\" -l"]);
    }

    #[test]
    fn invalid_profiles_are_rejected_or_skipped() {
        let ssh_no_host = EnvProfile {
            name: "x".into(),
            kind: "ssh".into(),
            ..Default::default()
        };
        assert!(build_command(&ssh_no_host, None, 1).is_err());
        let unknown = EnvProfile {
            name: "q".into(),
            kind: "quantum".into(),
            ..Default::default()
        };
        assert!(build_command(&unknown, None, 1).is_err());
        let json = r#"{
            "profiles": [
                { "name": "ok", "kind": "docker", "image": "alpine" },
                { "name": "bad-host", "kind": "ssh" },
                { "name": "bad-kind", "kind": "quantum" },
                { "name": "  ", "kind": "docker" }
            ]
        }"#;
        let profiles = parse_profiles(json);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "ok");
        assert!(profiles[0].mount_cwd);
    }

    #[test]
    fn parses_camel_case_fields_and_string_or_array_args() {
        let json = r#"{
            "profiles": [
                {
                    "name": "dev container", "kind": "docker", "image": "ubuntu:24.04",
                    "dockerArgs": ["--cap-add=SYS_ADMIN", "-e", "FOO=bar baz"],
                    "root": true, "privileged": false, "hostNetwork": true, "x11": false, "mountCwd": false
                },
                {
                    "name": "prod", "kind": "ssh", "host": "example.com", "user": "me",
                    "port": 22, "identityFile": "~/.ssh/id_ed25519", "remoteDir": "/srv/app",
                    "sshArgs": "-o StrictHostKeyChecking=accept-new", "x11": true
                }
            ]
        }"#;
        let profiles = parse_profiles(json);
        assert_eq!(profiles.len(), 2);
        let d = &profiles[0];
        assert_eq!(
            d.docker_args,
            vec!["--cap-add=SYS_ADMIN", "-e", "FOO=bar baz"]
        );
        assert!(d.root && d.host_network && !d.privileged && !d.x11 && !d.mount_cwd);
        let s = &profiles[1];
        assert_eq!(s.identity_file, "~/.ssh/id_ed25519");
        assert_eq!(s.ssh_args, vec!["-o", "StrictHostKeyChecking=accept-new"]);
        assert_eq!((s.port, s.x11), (22, true));
    }

    #[test]
    fn split_args_handles_quotes_and_escapes() {
        assert_eq!(
            split_args("--cap-add=SYS_ADMIN --env \"FOO=bar baz\" 'a b' c\\ d"),
            vec!["--cap-add=SYS_ADMIN", "--env", "FOO=bar baz", "a b", "c d"]
        );
    }

    #[test]
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("it's here"), "'it'\\''s here'");
    }

    #[test]
    fn save_profiles_roundtrips_and_is_readable_by_load() {
        let dir = std::env::temp_dir().join(format!("hivefield-env-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let profiles = vec![
            EnvProfile {
                name: "dev".into(),
                kind: "docker".into(),
                image: "ubuntu:24.04".into(),
                docker_args: vec!["--cap-add".into(), "SYS_ADMIN".into()],
                x11: true,
                ..EnvProfile::default()
            },
            EnvProfile {
                name: "prod".into(),
                kind: "ssh".into(),
                host: "example.com".into(),
                user: "me".into(),
                port: 2222,
                remote_dir: "/srv/app".into(),
                ..EnvProfile::default()
            },
        ];
        save_profiles(&dir, &profiles).unwrap();
        let loaded = load_profiles(&dir);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0], profiles[0]);
        assert_eq!(loaded[1], profiles[1]);
        // Invalid profiles written by hand are still filtered on load.
        std::fs::write(
            profiles_path(&dir),
            r#"{"profiles":[{"name":"bad","kind":"ssh"}]}"#,
        )
        .unwrap();
        assert!(load_profiles(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
