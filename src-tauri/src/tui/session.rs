//! PTY sessions for the experimental TUI.
//!
//! The GUI's `pty` module is Tauri-coupled (it emits `pty://output` events and
//! lives in managed app state). The TUI runs before the Tauri app exists, so
//! this is the small standalone equivalent: spawn `$SHELL` in a PTY, pump its
//! bytes into a [`Screen`], and write keys/responses back.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};

use super::screen::Screen;

/// A shell running inside the TUI, plus its emulated screen.
pub struct Session {
    pub screen: Screen,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    rx: Receiver<SessionEvent>,
    cwd: PathBuf,
    shell: String,
    closed: bool,
    pub exit_code: Option<i32>,
    /// Cursor/viewport scroll offset in scrollback lines (0 = live screen).
    pub scroll: usize,
    pub bell_flash: u8,
}

enum SessionEvent {
    Data(Vec<u8>),
    Closed,
}

impl Session {
    /// Spawn `$SHELL` in `cwd` inside a new PTY sized `cols` x `rows`.
    pub fn spawn(cwd: &Path, cols: u16, rows: u16) -> Result<Self, String> {
        let cwd = resolve_start_dir(cwd);
        let shell = shell_command();
        let pair = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("failed to open a PTY: {e}"))?;
        let (master, slave) = (pair.master, pair.slave);

        let mut cmd = CommandBuilder::new(&shell);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        for var in ["LC_ALL", "LC_CTYPE", "LANG"] {
            if std::env::var_os(var).is_none() {
                cmd.env(var, "C.UTF-8");
            }
        }
        cmd.cwd(&cwd);

        let child = slave
            .spawn_command(cmd)
            .map_err(|e| format!("failed to start {shell}: {e}"))?;
        let mut reader = master
            .try_clone_reader()
            .map_err(|e| format!("failed to read the PTY: {e}"))?;
        let writer = master
            .take_writer()
            .map_err(|e| format!("failed to write to the PTY: {e}"))?;

        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = [0u8; 64 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send(SessionEvent::Data(buf[..n].to_vec())).is_err() {
                            return;
                        }
                    }
                }
            }
            let _ = tx.send(SessionEvent::Closed);
        });

        Ok(Self {
            screen: Screen::new(cols as usize, rows as usize),
            master,
            writer,
            child,
            rx,
            cwd,
            shell,
            closed: false,
            exit_code: None,
            scroll: 0,
            bell_flash: 0,
        })
    }

    /// Directory the shell was started in.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// Label for the tab strip: the shell's OSC title when set, else "shell".
    pub fn label(&self) -> String {
        match self.screen.title() {
            Some(title) => title.to_string(),
            None => self.shell.clone(),
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed || self.exit_code.is_some()
    }

    /// Feed new PTY output into the screen and answer terminal queries.
    /// Returns true when anything changed and the UI should redraw.
    pub fn drain(&mut self) -> bool {
        let mut dirty = false;
        loop {
            match self.rx.try_recv() {
                Ok(SessionEvent::Data(bytes)) => {
                    self.screen.feed(&bytes);
                    let responses = self.screen.take_responses();
                    if !responses.is_empty() {
                        let _ = self.writer.write_all(&responses);
                        let _ = self.writer.flush();
                    }
                    dirty = true;
                }
                Ok(SessionEvent::Closed) => {
                    self.closed = true;
                    dirty = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.closed = true;
                    break;
                }
            }
        }
        if self.screen.take_bell() {
            self.bell_flash = 3;
            dirty = true;
        }
        if self.bell_flash > 0 {
            dirty = true;
        }
        if self.closed && self.exit_code.is_none() {
            if let Ok(Some(status)) = self.child.try_wait() {
                self.exit_code = Some(status.exit_code() as i32);
            }
        }
        dirty
    }

    /// Forward input bytes to the shell.
    pub fn write(&mut self, bytes: &[u8]) {
        if self.closed {
            return;
        }
        let _ = self.writer.write_all(bytes);
        let _ = self.writer.flush();
        // Typing always returns to the live screen, like a real terminal.
        self.scroll = 0;
    }

    /// Scroll the viewport up (`delta > 0`) or down by `delta` lines.
    pub fn scroll_by(&mut self, delta: isize) {
        let max = self.screen.max_scroll() as isize;
        self.scroll = (self.scroll as isize + delta).clamp(0, max) as usize;
    }

    pub fn scroll_to_bottom(&mut self) {
        self.scroll = 0;
    }

    /// Resize the PTY and the emulated grid.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        if cols == 0 || rows == 0 {
            return;
        }
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        self.screen.resize(cols as usize, rows as usize);
    }

    /// Terminate the shell (used when a tab is closed or the TUI exits).
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        self.closed = true;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.closed {
            let _ = self.child.kill();
        }
    }
}

/// `$SHELL` (or `COMSPEC` on Windows), falling back to a platform default.
fn shell_command() -> String {
    if cfg!(windows) {
        std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".to_string())
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "bash".to_string())
    }
}

/// Start in the requested directory when usable, then the process cwd, then
/// the user's home directory. Mirrors the GUI's session spawn fallback.
fn resolve_start_dir(preferred: &Path) -> PathBuf {
    if preferred.is_dir() {
        return preferred.to_path_buf();
    }
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.is_dir() {
            return cwd;
        }
    }
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(home)
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("."))
}
