//! Execution environments for PTY sessions.
//!
//! A session normally runs the local shell. The frontend can instead pass an
//! [`EnvironmentSpec`] to `pty_spawn`, and this module turns it into the
//! program that owns the PTY:
//!
//! * **Docker** — `docker run --rm -it … <image> /bin/sh -lc 'exec $SHELL'`.
//!   Each session gets its own ephemeral container (named after the session),
//!   with the session directory bind-mounted at `/workspace`. Containers run
//!   as root by default; `privileged` / `hostNetwork` make it behave like a
//!   disposable machine for agent work. The container is force-removed when
//!   the session's PTY is dropped (see [`EnvironmentCleanup`]).
//! * **SSH** — `ssh -tt [-X] [-p …] [-i …] dest 'cd … && exec $SHELL -l'`,
//!   optionally with X11 forwarding.
//!
//! User-provided extra arguments (`dockerArgs` / `sshArgs`) are split with a
//! small shell-like parser and passed as separate process arguments; they are
//! never handed to a local shell. The remote `cd` path is shell-quoted because
//! it is (necessarily) interpreted by the remote login shell.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The environment object sent by the frontend (`environment` argument of
/// `pty_spawn`). Field names are camelCase to match the TypeScript shape.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentSpec {
    /// `docker`, `ssh`, or `local` (local is treated as "no override").
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub image: String,
    #[serde(default)]
    pub docker_args: String,
    #[serde(default)]
    pub root: bool,
    #[serde(default)]
    pub privileged: bool,
    #[serde(default)]
    pub host_network: bool,
    #[serde(default)]
    pub x11: bool,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub identity_file: String,
    #[serde(default)]
    pub remote_dir: String,
    #[serde(default)]
    pub ssh_args: String,
}

/// A fully resolved process to spawn instead of the local shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentCommand {
    pub program: String,
    pub args: Vec<String>,
    /// Container name to force-remove when the session ends (`docker` only).
    pub container: Option<String>,
}

/// Removes the per-session container when its PTY session is dropped.
///
/// `docker run --rm` normally cleans up on exit, but killing the attached
/// client (closing a pane) is not guaranteed to stop the container, so an
/// explicit `docker rm -f` in a detached thread is the safety net.
#[derive(Default)]
pub struct EnvironmentCleanup {
    container: Option<String>,
}

impl EnvironmentCleanup {
    pub fn new(command: &EnvironmentCommand) -> Self {
        Self {
            container: command.container.clone(),
        }
    }
}

impl Drop for EnvironmentCleanup {
    fn drop(&mut self) {
        if let Some(name) = self.container.take() {
            std::thread::spawn(move || {
                let _ = std::process::Command::new("docker")
                    .args(["rm", "-f", &name])
                    .output();
            });
        }
    }
}

/// Build the command for a session, or `Ok(None)` for a local session.
///
/// `start_dir` is the resolved local session directory (a worktree or the
/// launch dir). Docker mounts it; SSH ignores it because the path does not
/// exist on the remote host.
pub fn build_command(
    spec: Option<&EnvironmentSpec>,
    start_dir: Option<&Path>,
    session_id: u64,
) -> Result<Option<EnvironmentCommand>, String> {
    let Some(spec) = spec else {
        return Ok(None);
    };
    match spec.kind.as_str() {
        "" | "local" => Ok(None),
        "docker" => Ok(Some(docker_command(spec, start_dir, session_id))),
        "ssh" => ssh_command(spec).map(Some),
        other => Err(format!("unknown environment kind: {other}")),
    }
}

fn docker_command(
    spec: &EnvironmentSpec,
    start_dir: Option<&Path>,
    session_id: u64,
) -> EnvironmentCommand {
    let container = container_name(spec, session_id);
    let image = if spec.image.trim().is_empty() {
        "ubuntu:24.04"
    } else {
        spec.image.trim()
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

    if let Some(dir) = start_dir {
        args.push("-v".into());
        args.push(format!("{}:/workspace", dir.display()));
        args.push("-w".into());
        args.push("/workspace".into());
    }

    if spec.root {
        args.push("--user".into());
        args.push("0:0".into());
    }
    if spec.privileged {
        args.push("--privileged".into());
    }
    if spec.host_network {
        args.push("--network".into());
        args.push("host".into());
    }
    args.push("-e".into());
    args.push("TERM=xterm-256color".into());

    if spec.x11 {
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

    args.extend(split_args(&spec.docker_args));
    args.push(image.to_string());
    args.push("/bin/sh".into());
    args.push("-lc".into());
    // Keep an interactive login shell as the PTY process; the agent is typed
    // into it by the normal autorun path, so quitting the agent returns to a
    // prompt inside the container instead of ending the session.
    args.push("exec \"${SHELL:-sh}\" -l".into());

    EnvironmentCommand {
        program: "docker".into(),
        args,
        container: Some(container),
    }
}

fn ssh_command(spec: &EnvironmentSpec) -> Result<EnvironmentCommand, String> {
    let host = spec.host.trim();
    if host.is_empty() {
        return Err("SSH environment has no host configured".into());
    }
    let mut args: Vec<String> = vec!["-tt".into()];
    if spec.x11 {
        // Trusted (-Y) would be broader than needed; -X is the normal X11
        // forwarding mode and respects the remote X authority.
        args.push("-X".into());
    }
    if spec.port != 0 && spec.port != 22 {
        args.push("-p".into());
        args.push(spec.port.to_string());
    }
    if !spec.identity_file.trim().is_empty() {
        args.push("-i".into());
        args.push(spec.identity_file.trim().to_string());
    }
    args.extend(split_args(&spec.ssh_args));

    let dest = if spec.user.trim().is_empty() {
        host.to_string()
    } else {
        format!("{}@{host}", spec.user.trim())
    };
    args.push(dest);

    let shell = "exec \"${SHELL:-sh}\" -l";
    let remote_command = if spec.remote_dir.trim().is_empty() {
        shell.to_string()
    } else {
        format!("cd -- {} && {shell}", shell_quote(spec.remote_dir.trim()))
    };
    args.push(remote_command);

    Ok(EnvironmentCommand {
        program: "ssh".into(),
        args,
        container: None,
    })
}

/// `hivefield-<id>-<slug>`, constrained to characters Docker accepts.
fn container_name(spec: &EnvironmentSpec, session_id: u64) -> String {
    let mut slug: String = spec
        .label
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

/// POSIX single-quote a string for the remote login shell.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Split a user-provided argument string into words, honoring single quotes,
/// double quotes, backslash escapes, and whitespace. This is intentionally
/// simpler than a shell: no variables, globs, or command substitution.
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

    fn docker() -> EnvironmentSpec {
        EnvironmentSpec {
            kind: "docker".into(),
            label: "Swift Otter".into(),
            image: "debian:stable-slim".into(),
            root: true,
            ..Default::default()
        }
    }

    #[test]
    fn local_environment_is_a_noop() {
        assert_eq!(build_command(None, None, 1).unwrap(), None);
        let local = EnvironmentSpec {
            kind: "local".into(),
            ..Default::default()
        };
        assert_eq!(build_command(Some(&local), None, 1).unwrap(), None);
    }

    #[test]
    fn docker_builds_a_per_session_root_container_with_the_worktree_mounted() {
        let cmd = build_command(Some(&docker()), Some(Path::new("/tmp/swift-otter")), 7)
            .unwrap()
            .unwrap();
        assert_eq!(cmd.program, "docker");
        assert_eq!(cmd.container.as_deref(), Some("hivefield-7-swift-otter"));
        let joined = cmd.args.join(" ");
        assert!(joined.contains("run --rm -it --init"));
        assert!(joined.contains("--name hivefield-7-swift-otter"));
        assert!(joined.contains("-v /tmp/swift-otter:/workspace"));
        assert!(joined.contains("-w /workspace"));
        assert!(joined.contains("--user 0:0"));
        assert!(joined.contains("debian:stable-slim"));
        assert!(joined.ends_with("/bin/sh -lc exec \"${SHELL:-sh}\" -l"));
    }

    #[test]
    fn docker_supports_machine_like_and_x11_options() {
        let spec = EnvironmentSpec {
            privileged: true,
            host_network: true,
            x11: true,
            docker_args: "--cap-add=SYS_ADMIN --env \"FOO=bar baz\"".into(),
            ..docker()
        };
        let cmd = build_command(Some(&spec), None, 3).unwrap().unwrap();
        let joined = cmd.args.join(" ");
        assert!(joined.contains("--privileged"));
        assert!(joined.contains("--network host"));
        assert!(joined.contains("--cap-add=SYS_ADMIN"));
        assert!(joined.contains("--env FOO=bar baz"));
        // X11 flags only appear when DISPLAY is set; the mount is best-effort.
        if std::env::var("DISPLAY").is_ok() {
            assert!(joined.contains("DISPLAY="));
        }
    }

    #[test]
    fn ssh_builds_a_forwarded_remote_shell() {
        let spec = EnvironmentSpec {
            kind: "ssh".into(),
            host: "devbox.example".into(),
            user: "agent".into(),
            port: 2222,
            identity_file: "/home/me/.ssh/id_ed25519".into(),
            remote_dir: "/srv/my project".into(),
            x11: true,
            ssh_args: "-o StrictHostKeyChecking=accept-new".into(),
            ..Default::default()
        };
        let cmd = build_command(Some(&spec), None, 9).unwrap().unwrap();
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
    fn ssh_requires_a_host() {
        let spec = EnvironmentSpec {
            kind: "ssh".into(),
            ..Default::default()
        };
        assert!(build_command(Some(&spec), None, 1).is_err());
    }

    #[test]
    fn unknown_environment_kind_is_an_error() {
        let spec = EnvironmentSpec {
            kind: "quantum".into(),
            ..Default::default()
        };
        assert!(build_command(Some(&spec), None, 1).is_err());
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
}
