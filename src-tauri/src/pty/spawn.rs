use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::environment::{self, EnvironmentCleanup, EnvironmentSpec};
use crate::Unpoisoned;

use super::decoder::Utf8StreamDecoder;
use super::log::{OutputLog, SessionInfo};
use super::output::{output_hub, ExitPayload, OutputHub};
use super::tmux;
use super::{AUTORUN_DELAY_MS, INITIAL_PTY_COLS, INITIAL_PTY_ROWS, READ_BUF_SIZE};

/// A live PTY session: the master end of the pseudo-terminal plus the shell
/// child process and a handle used to emit events to the frontend.
pub struct PtySession<R: tauri::Runtime = tauri::Wry> {
    /// The window that spawned this session (its label), so closing that
    /// window can tear the session down. `None` for sessions from before
    /// multi-window support (should not happen at runtime).
    pub(crate) window_label: Option<String>,
    /// The session type the PTY was spawned as (agent id or `"raw"`).
    mode: String,
    /// tmux session this client is attached to, when the session is
    /// persistent. Closing the pane kills it; closing the window only
    /// detaches so the agent keeps running.
    pub(crate) tmux_name: Option<String>,
    /// Directory the shell was started in, when it differed from the default.
    start_dir: Option<PathBuf>,
    /// Wall-clock spawn time (epoch ms), for `GET /v1/sessions`.
    started_at_ms: u64,
    /// Bounded copy of everything the session printed, for the HTTP API.
    pub(crate) output: Arc<OutputLog>,
    pub(crate) master: Box<dyn MasterPty + Send>,
    pub(crate) child: Box<dyn Child + Send + Sync>,
    pub(crate) writer: Box<dyn Write + Send>,
    /// The process-wide output hub this session feeds.
    pub(crate) hub: Arc<OutputHub<R>>,
    /// Force-removes the per-session Docker container when the session ends.
    /// Held only for its `Drop` side effect.
    pub(crate) _cleanup: EnvironmentCleanup,
}

impl<R: Runtime> PtySession<R> {
    /// Metadata for `GET /v1/sessions`.
    pub fn info(&self, id: u64) -> SessionInfo {
        SessionInfo {
            id,
            mode: self.mode.clone(),
            cwd: self
                .start_dir
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            window: self.window_label.clone(),
            started_at_ms: self.started_at_ms,
        }
    }

    /// The session's bounded output log.
    pub fn output(&self) -> &Arc<OutputLog> {
        &self.output
    }
}
/// Parameters for [`spawn`]: the session type, where it starts, the command it
/// auto-runs, its initial size, and the window that owns it.
pub struct SpawnParams {
    /// Session type: any coding-agent id, or `"raw"` for a plain shell.
    pub mode: String,
    /// Directory the shell should launch in; `None` uses the launch directory.
    pub start_dir: Option<PathBuf>,
    /// Exact command to auto-run, overriding `mode` (see [`spawn`]).
    pub autorun_override: Option<String>,
    /// Initial PTY columns; `None` uses a default until the first resize.
    pub cols: Option<u16>,
    /// Initial PTY rows; `None` uses a default until the first resize.
    pub rows: Option<u16>,
    /// Label of the window that owns the session, if known.
    pub window_label: Option<String>,
    /// Optional Docker/SSH execution environment instead of the local shell.
    pub environment: Option<EnvironmentSpec>,
    /// Run the session inside tmux so it survives the app (see [`tmux`]).
    pub persistent: bool,
    /// Stable per-panel key used as the tmux session name suffix. Required
    /// for `persistent`; ignored otherwise.
    pub session_key: Option<String>,
}

/// Spawn a shell in a fresh PTY, store the session in Tauri state under
/// `session_id`, and start a reader thread that forwards output to the frontend.
///
/// `mode` is the session type: any coding-agent id (`opencode`, `pi`, `codex`,
/// `copilot`, `claude`, ...) auto-runs that agent in the session, and
/// `"raw"` gives a plain shell with no auto-run. `autorun_override` optionally
/// pins the exact command to run: a built-in whose CLI binary differs from its
/// mode id (e.g. mode `cursor` -> `cursor-agent`), a user-configured custom
/// agent's full command line, or the Editor agent's resolved `$EDITOR`
/// command. New agents work without a Rust change: any non-`"raw"` mode
/// auto-runs the mode itself as the command.
///
/// `start_dir` is the directory the shell should launch in. When `None`, the
/// directory the app was launched from is used (falling back to `$HOME`); when
/// `Some`, that directory is used when it is readable, otherwise the same
/// fallback chain applies. This lets a session open inside a specific git
/// worktree (or any other directory) instead of always sharing the launch dir.
///
/// `cols` and `rows` set the initial PTY size. When `None` (the frontend
/// hasn't laid out the terminal yet), a reasonable default is used; the
/// frontend sends a `pty_resize` once the real viewport dimensions are known,
/// so the initial size only needs to be close enough to avoid reflowing the
/// shell's startup output.
///
/// `window_label` records which window spawned this session (its label), so
/// closing that window can tear the session down with it.
pub fn spawn<R: Runtime>(
    app: &AppHandle<R>,
    session_id: u64,
    params: SpawnParams,
) -> Result<(), Box<dyn std::error::Error>> {
    let SpawnParams {
        mode,
        start_dir,
        autorun_override,
        cols,
        rows,
        window_label,
        environment,
        persistent,
        session_key,
    } = params;

    let resolved_dir = resolve_start_dir(start_dir.as_deref());
    // A Docker/SSH profile replaces the local shell with `docker run …` /
    // `ssh …`; the PTY still behaves exactly like a shell because the remote
    // command ends in an interactive login shell.
    let environment_command =
        environment::build_command(environment.as_ref(), resolved_dir.as_deref(), session_id)?;
    let cleanup = match &environment_command {
        Some(command) => EnvironmentCleanup::new(command),
        None => EnvironmentCleanup::default(),
    };

    // Persistent sessions run inside tmux so the shell/agent survives this
    // process. Resolve the session name up front; fall back to a plain PTY when
    // tmux is missing or the key is invalid (never fail a spawn over this).
    let tmux_name = if persistent {
        match session_key.as_deref().and_then(tmux::session_name) {
            Some(name) if tmux::available() => Some(name),
            Some(_) => {
                log::warn!("persistent session requested but tmux is not installed");
                None
            }
            None => {
                log::warn!("persistent session requested with an invalid session key");
                None
            }
        }
    } else {
        None
    };
    // A pre-existing tmux session means we are re-attaching after a restart:
    // the agent is already running, so do not auto-run it again.
    let reattaching = tmux_name.as_deref().is_some_and(tmux::has_session);

    let pty_system = native_pty_system();
    let pair = pty_system.openpty(PtySize {
        rows: rows.unwrap_or(INITIAL_PTY_ROWS),
        cols: cols.unwrap_or(INITIAL_PTY_COLS),
        pixel_width: 0,
        pixel_height: 0,
    })?;
    let (master, slave) = (pair.master, pair.slave);

    let shell_program = if cfg!(windows) {
        std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".to_string())
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "bash".to_string())
    };

    // With a Docker/SSH environment the PTY runs that command instead of the
    // local shell. Under tmux the same command becomes the tmux session's
    // startup command (only used when the session is created; attaching an
    // existing session ignores it).
    let mut cmd = match tmux_name.as_deref() {
        Some(name) => {
            // `-A` attaches when the session already exists, so a restored
            // layout reconnects to the running agent instead of starting a
            // second one.
            let mut builder = CommandBuilder::new("tmux");
            builder.args(["-u", "new-session", "-A", "-s", name]);
            // tmux creates the session shell itself, so the start directory
            // must be passed as `-c` (and before any command arguments).
            if let Some(dir) = &resolved_dir {
                builder.arg("-c");
                builder.arg(dir);
            }
            if let Some(command) = &environment_command {
                builder.arg(&command.program);
                for arg in &command.args {
                    builder.arg(arg);
                }
            }
            builder
        }
        None => match &environment_command {
            Some(command) => {
                let mut builder = CommandBuilder::new(&command.program);
                for arg in &command.args {
                    builder.arg(arg);
                }
                builder
            }
            None => CommandBuilder::new(shell_program),
        },
    };
    cmd.env("TERM", "xterm-256color");

    if environment_command.is_none() {
        // Ensure a UTF-8 locale is visible to the shell so it emits full Unicode
        // (emoji, CJK, Nerd Font codepoints, etc.). Only set vars the user has
        // not configured, so an explicit locale is never clobbered.
        for var in ["LC_ALL", "LC_CTYPE", "LANG"] {
            if std::env::var_os(var).is_none() {
                cmd.env(var, "C.UTF-8");
            }
        }

        // Start the shell in the requested directory (e.g. a git worktree), or
        // in the directory the app was launched from, falling back to the
        // user's home directory if the candidate is gone or unreadable.
        if let Some(dir) = resolved_dir {
            cmd.cwd(dir);
        }
    }

    let child = slave.spawn_command(cmd)?;
    let mut reader = master.try_clone_reader()?;
    let writer = master.take_writer()?;

    // Events go only to the window that spawned the session (never broadcast),
    // so another window's frontend never buffers output it does not own.
    let hub = output_hub(app);
    let output = Arc::new(OutputLog::new());
    hub.register(session_id, window_label.clone(), output.clone());
    let session = PtySession {
        window_label,
        mode: mode.clone(),
        tmux_name: tmux_name.clone(),
        start_dir,
        started_at_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
        output,
        master,
        child,
        writer,
        hub: hub.clone(),
        _cleanup: cleanup,
    };
    app.state::<crate::PtyState<R>>()
        .sessions
        .lock_unpoisoned()
        .insert(session_id, session);

    let reader_app = app.clone();
    std::thread::spawn(move || {
        // Decode on the reader thread; the shared hub coalesces and emits so a
        // slow webview never stalls the PTY drain. `push` applies backpressure
        // by blocking this thread while the frontend is too far behind.
        let mut decoder = Utf8StreamDecoder::new();
        let mut buf = [0u8; READ_BUF_SIZE];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let data = decoder.push(&buf[..n]);
                    if !data.is_empty() {
                        hub.push(session_id, data);
                    }
                }
                Err(_) => break,
            }
        }

        // Flush the last chunk before `pty://exit` so it can never arrive
        // after the exit notice.
        hub.close(session_id);

        let session = reader_app
            .state::<crate::PtyState<R>>()
            .sessions
            .lock_unpoisoned()
            .remove(&session_id);
        match session {
            Some(mut session) => {
                let code = session
                    .child
                    .wait()
                    .ok()
                    .map(|status| status.exit_code())
                    .unwrap_or(0) as i32;
                let payload = ExitPayload { session_id, code };
                match &session.window_label {
                    Some(label) => {
                        let _ = reader_app.emit_to(label, "pty://exit", payload);
                    }
                    None => {
                        let _ = reader_app.emit("pty://exit", payload);
                    }
                }
            }
            None => {
                // Session was killed/removed via `pty_kill`: no spurious exit.
            }
        }
    });

    // For agent sessions, auto-run the agent shortly after the shell starts so
    // each tab opens straight into the agent. The shell stays alive underneath,
    // so quitting the agent returns to the prompt. Writes go through the same
    // sessions mutex as `pty_write`, so input cannot interleave. `raw` sessions
    // skip this entirely.
    // Record the mode/title on the tmux session (once it exists) so a
    // detached agent can be listed and re-attached from the palette even if
    // the saved layout is gone. Best-effort and off the spawn path.
    if let Some(name) = tmux_name.clone() {
        let mode = mode.clone();
        std::thread::spawn(move || {
            for _ in 0..40 {
                if tmux::has_session(&name) {
                    tmux::set_metadata(&name, &mode, None);
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        });
    }

    if !reattaching {
        if let Some(cmd) = autorun_command(&mode, autorun_override.as_deref()) {
            let bytes = format!("{cmd}\r\n").into_bytes();
            let autorun_app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(AUTORUN_DELAY_MS));
                let state = autorun_app.state::<crate::PtyState<R>>();
                let mut guard = state.sessions.lock_unpoisoned();
                if let Some(session) = guard.get_mut(&session_id) {
                    let _ = session.writer.write_all(&bytes);
                    let _ = session.writer.flush();
                }
            });
        }
    }

    Ok(())
}
/// Map a session mode to the command auto-run in its shell.
///
/// `"raw"` runs nothing (a plain shell). Every other mode auto-runs the mode
/// itself as the command (`codex`, `copilot`, `claude`, ...), so new agents
/// work without a Rust change. `autorun` overrides the command: either a
/// built-in's bare-word override (e.g. mode `cursor` -> `cursor-agent`) or a
/// user-configured custom agent's full command line (`opencode --model
/// gpt-5`, `${EDITOR:-vi}`, ...).
///
/// Two validation tiers, deliberately:
///  - An explicit `autorun` is trusted as a full command line (arguments and
///    shell expansions allowed) — the frontend is its only producer and it
///    derives it from the user's own agent registry, never from saved
///    workspace data, so custom agents can pass args.
///  - The fallback (mode id as command) is restricted to a bare command word
///    — no whitespace or shell metacharacters — so a crafted workspace layout
///    cannot smuggle extra arguments or shell syntax through the PTY.
pub(crate) fn autorun_command(mode: &str, autorun: Option<&str>) -> Option<String> {
    if mode == "raw" {
        return None;
    }
    if let Some(cmd) = autorun {
        let trimmed = cmd.trim();
        return if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    let cmd = mode.trim();
    if !cmd.is_empty()
        && cmd
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        Some(cmd.to_string())
    } else {
        None
    }
}

/// Resolve the command the built-in "Editor" agent auto-runs.
///
/// On unix this returns a shell-expandable string (`${EDITOR:-vi}`) so a
/// profile-defined `$EDITOR` (e.g. exported in `.bashrc`/`.zshrc`) is honored
/// by the session shell, with `vi` as the POSIX fallback. On Windows the PTY
/// shell is `cmd.exe`/powershell, which does not expand `$EDITOR`, so the
/// value is resolved here (quoted so paths with spaces survive) with a
/// `notepad` fallback.
pub fn editor_command() -> String {
    if cfg!(windows) {
        match std::env::var("EDITOR") {
            Ok(v) if !v.trim().is_empty() => format!("\"{}\"", v.trim()),
            _ => "notepad".to_string(),
        }
    } else {
        "${EDITOR:-vi}".to_string()
    }
}

/// Resolve the directory a session's shell should start in.
///
/// Preference order:
/// 1. The explicitly requested `preferred` directory, when canonicalizable and
///    readable (e.g. a git worktree path from the UI).
/// 2. The directory the app was launched from (the process cwd).
/// 3. The user's home directory.
///
/// Returns `None` only when every candidate is missing or unreadable.
pub(crate) fn resolve_start_dir(preferred: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = preferred {
        if let Some(canonical) = dir
            .canonicalize()
            .ok()
            .filter(|d| std::fs::read_dir(d).is_ok())
        {
            return Some(canonical);
        }
    }
    std::env::current_dir()
        .ok()
        .filter(|d| std::fs::read_dir(d).is_ok())
        .or_else(|| {
            let home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            std::env::var(home_var)
                .ok()
                .map(PathBuf::from)
                .filter(|d| std::fs::read_dir(d).is_ok())
        })
}
