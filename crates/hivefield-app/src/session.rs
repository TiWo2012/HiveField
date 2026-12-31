//! PTY sessions: spawn a shell, pump its output to the UI event loop, and
//! write input / resize through the master side.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use winit::event_loop::EventLoopProxy;

use crate::gitinfo::{GitDetails, GitSummary, RemoteAction};
use crate::layout::PaneId;

/// Events delivered from PTY reader threads to the UI loop.
pub enum UserEvent {
    /// Wake-up: the pane's [`Session::take_output`] buffer has new bytes.
    /// Coalesced per pane so a flooding PTY can never swamp the event queue.
    Output {
        pane: PaneId,
    },
    Exit {
        pane: PaneId,
        code: Option<i32>,
    },
    /// Result of a background `git status` query for a pane's directory.
    Git {
        pane: PaneId,
        dir: std::path::PathBuf,
        summary: Option<GitSummary>,
    },
    /// Result of a background worktree review/status refresh.
    Worktree {
        pane: PaneId,
        status: crate::worktree::WorktreeStatus,
    },
    /// Result of a background commit-log/branch query for the git panel.
    GitDetails {
        dir: std::path::PathBuf,
        details: GitDetails,
    },
    /// Result of a background network git action (fetch/pull/push).
    GitAction {
        action: RemoteAction,
        result: Result<String, String>,
    },
    /// A control-API request forwarded from an HTTP connection thread; the UI
    /// thread answers on `reply`.
    ApiRequest {
        #[allow(dead_code)]
        id: u64,
        request: crate::control_api::ApiRequest,
        reply: Sender<crate::control_api::ApiResponse>,
    },
    /// Result of a background GitHub release check. `manual` is true for the
    /// palette command (always report) and false for the silent startup check.
    UpdateCheck {
        result: Result<Option<crate::updater::UpdateInfo>, String>,
        manual: bool,
    },
    /// Result of a background update download/install. `version` is the
    /// release being installed; `staged` is the verified staged binary when
    /// download succeeded, even if applying it failed; `result` is the
    /// installed target path on success.
    UpdateInstall {
        version: String,
        staged: Option<PathBuf>,
        result: Result<PathBuf, String>,
    },
    /// AccessKit asks for the initial tree, forwards a screen-reader action,
    /// or reports that accessibility was deactivated. Delivered through the
    /// winit proxy by `accesskit_winit::Adapter`.
    AccessKit(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for UserEvent {
    fn from(event: accesskit_winit::Event) -> Self {
        UserEvent::AccessKit(event)
    }
}

/// Where PTY threads deliver events (the winit proxy in the app, a channel in
/// tests).
pub trait EventSink: Send + 'static {
    fn send(&self, event: UserEvent);
}

impl EventSink for EventLoopProxy<UserEvent> {
    fn send(&self, event: UserEvent) {
        let _ = self.send_event(event);
    }
}

impl EventSink for Sender<UserEvent> {
    fn send(&self, event: UserEvent) {
        let _ = Sender::send(self, event);
    }
}

/// Upper bound on per-pane unread output before the reader thread blocks.
/// Together with ack-per-frame in the app this gives end-to-end backpressure:
/// a fast producer can't grow memory or flood the UI event queue.
const MAX_PENDING_OUTPUT: usize = 256 * 1024;

struct OutputState {
    data: Vec<u8>,
    /// Bytes at the front of `data` already handed to the UI; avoids shifting
    /// the remaining buffer on every partial drain.
    head: usize,
    /// A wake-up `UserEvent::Output` is queued or being processed; no more are
    /// emitted until the UI acknowledges the frame (`Session::ack_output`).
    wake_pending: bool,
    /// No more output will be produced (reader exited or session dropped).
    closed: bool,
}

impl OutputState {
    fn pending(&self) -> usize {
        self.data.len() - self.head
    }

    fn compact_if_needed(&mut self) {
        // Drop consumed bytes once they are a meaningful share of the buffer
        // so a long-lived reader appending chunks cannot grow `data` forever.
        if self.head > 0 && (self.head >= 64 * 1024 || self.head >= self.data.len() / 2) {
            self.data.drain(..self.head);
            self.head = 0;
        }
    }
}

/// Per-pane output buffer shared between the PTY reader thread and the UI.
struct OutputPipe {
    state: Mutex<OutputState>,
    ready: Condvar,
    sink: Mutex<Box<dyn EventSink>>,
    pane: PaneId,
}

impl OutputPipe {
    fn new(pane: PaneId, sink: Box<dyn EventSink>) -> Self {
        Self {
            state: Mutex::new(OutputState {
                data: Vec::new(),
                head: 0,
                wake_pending: false,
                closed: false,
            }),
            ready: Condvar::new(),
            sink: Mutex::new(sink),
            pane,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, OutputState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Append a chunk from the reader thread, blocking while the UI is behind.
    /// Returns false when the session is closed and the reader should stop.
    fn push(&self, bytes: &[u8]) -> bool {
        let mut st = self.lock();
        while !st.closed && st.pending() >= MAX_PENDING_OUTPUT {
            st = self.ready.wait(st).unwrap_or_else(|e| e.into_inner());
        }
        if st.closed {
            return false;
        }
        st.compact_if_needed();
        st.data.extend_from_slice(bytes);
        let wake = !st.wake_pending;
        if wake {
            st.wake_pending = true;
        }
        drop(st);
        if wake {
            self.send(UserEvent::Output { pane: self.pane });
        }
        true
    }

    /// Take at most `max` buffered bytes from the front, leaving the rest for
    /// the next frame so one flooding pane cannot stall the UI loop.
    fn take_limited(&self, max: usize) -> Vec<u8> {
        let mut st = self.lock();
        let pending = st.pending();
        if pending == 0 || max == 0 {
            return Vec::new();
        }
        let n = pending.min(max);
        let start = st.head;
        let out = st.data[start..start + n].to_vec();
        st.head += n;
        if st.head >= st.data.len() {
            st.data.clear();
            st.head = 0;
        }
        drop(st);
        self.ready.notify_all();
        out
    }

    /// Accept the next wake-up after the UI has consumed (and rendered) the
    /// current buffer. If more bytes arrived while the frame was in flight,
    /// queue one new wake immediately.
    fn ack(&self) {
        let wake = {
            let mut st = self.lock();
            st.wake_pending = false;
            if !st.closed && st.pending() > 0 {
                st.wake_pending = true;
                true
            } else {
                false
            }
        };
        if wake {
            self.send(UserEvent::Output { pane: self.pane });
        }
    }

    fn close(&self) {
        let mut st = self.lock();
        st.closed = true;
        drop(st);
        self.ready.notify_all();
    }

    fn send(&self, event: UserEvent) {
        self.sink
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(event);
    }
}

pub struct Session {
    pub master: Box<dyn MasterPty + Send>,
    pub writer: Box<dyn Write + Send>,
    pub child: Box<dyn Child + Send + Sync>,
    pub exited: bool,
    output: Arc<OutputPipe>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // Unblock a reader thread waiting on a full output buffer.
        self.output.close();
    }
}

pub struct SpawnOptions {
    pub cols: u16,
    pub rows: u16,
    pub cwd: Option<PathBuf>,
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl SpawnOptions {
    /// Default shell for the platform with a terminal-friendly environment.
    pub fn default_shell(cols: u16, rows: u16, cwd: Option<PathBuf>) -> Self {
        #[cfg(windows)]
        let program = std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".into());
        #[cfg(not(windows))]
        let program = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/sh".into());
        Self {
            cols,
            rows,
            cwd,
            program,
            args: Vec::new(),
            env: vec![
                ("TERM".into(), "xterm-256color".into()),
                ("COLORTERM".into(), "truecolor".into()),
                ("TERM_PROGRAM".into(), "hivefield".into()),
            ],
        }
    }
}

pub fn spawn_session<S: EventSink>(
    pane: PaneId,
    options: &SpawnOptions,
    sink: S,
) -> Result<Session, String> {
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: options.rows.max(1),
            cols: options.cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("openpty failed: {e}"))?;

    let mut cmd = CommandBuilder::new(&options.program);
    for arg in &options.args {
        cmd.arg(arg);
    }
    for (k, v) in &options.env {
        cmd.env(k, v);
    }
    if let Some(cwd) = &options.cwd {
        cmd.cwd(cwd);
    }
    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("failed to spawn {}: {e}", options.program))?;
    // Drop the slave side so the PTY reports EOF when the child exits.
    drop(pair.slave);

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| format!("clone reader failed: {e}"))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|e| format!("take writer failed: {e}"))?;

    let output = Arc::new(OutputPipe::new(pane, Box::new(sink)));
    let reader_output = Arc::clone(&output);
    std::thread::Builder::new()
        .name(format!("pty-reader-{pane}"))
        .spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if !reader_output.push(&buf[..n]) {
                            break;
                        }
                    }
                    Err(e) => {
                        if e.kind() != std::io::ErrorKind::Interrupted {
                            break;
                        }
                    }
                }
            }
            reader_output.close();
            reader_output.send(UserEvent::Exit { pane, code: None });
        })
        .map_err(|e| format!("failed to start reader thread: {e}"))?;

    Ok(Session {
        master: pair.master,
        writer,
        child,
        exited: false,
        output,
    })
}

impl Session {
    /// Drain all buffered output produced since the last call. Does not
    /// acknowledge the wake-up; call [`Self::ack_output`] after the frame that
    /// includes this output has been rendered.
    #[cfg(test)]
    pub fn take_output(&self) -> Vec<u8> {
        self.output.take_limited(usize::MAX)
    }

    /// Like [`Self::take_output`] but capped at `max` bytes; any remainder
    /// stays buffered and the next [`Self::ack_output`] re-queues a wake-up.
    pub fn take_output_limited(&self, max: usize) -> Vec<u8> {
        self.output.take_limited(max)
    }

    /// Allow the reader thread to queue the next output wake-up.
    pub fn ack_output(&self) {
        self.output.ack();
    }

    pub fn write(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if let Err(e) = self
            .writer
            .write_all(data)
            .and_then(|_| self.writer.flush())
        {
            log::warn!("pty write failed: {e}");
        }
    }

    pub fn resize(&self, cols: usize, rows: usize) {
        let _ = self.master.resize(PtySize {
            rows: rows.max(1) as u16,
            cols: cols.max(1) as u16,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    /// Poll the child and record its exit status / code.
    pub fn poll_exit(&mut self) -> Option<i32> {
        match self.child.try_wait() {
            Ok(Some(status)) => {
                self.exited = true;
                Some(status.exit_code() as i32)
            }
            Ok(None) => None,
            Err(_) => {
                self.exited = true;
                None
            }
        }
    }

    pub fn kill(&mut self) {
        self.exited = true;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// The shell's current working directory, when the platform exposes it
    /// (Linux via `/proc/<pid>/cwd`). Used to remember pane directories.
    pub fn current_cwd(&self) -> Option<PathBuf> {
        #[cfg(target_os = "linux")]
        {
            let pid = self.child.process_id()?;
            std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }
}

#[cfg(not(windows))]
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn collect_until_exit(
        rx: &mpsc::Receiver<UserEvent>,
        session: &Session,
        want_pane: PaneId,
    ) -> (String, bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut out = Vec::new();
        let mut exited = false;
        while Instant::now() < deadline && !exited {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(UserEvent::Output { pane }) if pane == want_pane => {
                    out.extend_from_slice(&session.take_output());
                    session.ack_output();
                }
                Ok(UserEvent::Exit { pane, .. }) if pane == want_pane => {
                    out.extend_from_slice(&session.take_output());
                    exited = true;
                }
                Ok(_) => {}
                Err(_) => {}
            }
        }
        (String::from_utf8_lossy(&out).into_owned(), exited)
    }

    #[test]
    fn spawns_a_command_and_reports_output_then_exit() {
        let (tx, rx) = mpsc::channel();
        let mut opts = SpawnOptions::default_shell(80, 24, None);
        opts.program = "/bin/sh".into();
        opts.args = vec!["-c".into(), "printf 'hello-from-pty'; exit 0".into()];
        let session = spawn_session(7, &opts, tx).expect("spawn");
        assert!(!session.exited);
        let (out, exited) = collect_until_exit(&rx, &session, 7);
        assert!(out.contains("hello-from-pty"), "output: {out:?}");
        assert!(exited, "expected Exit event");
    }

    #[test]
    fn writes_input_and_reads_it_back() {
        let (tx, rx) = mpsc::channel();
        let mut opts = SpawnOptions::default_shell(80, 24, None);
        opts.program = "/bin/sh".into();
        opts.args = vec![
            "-c".into(),
            "read line; printf 'got:%s\\n' \"$line\"".into(),
        ];
        let mut session = spawn_session(8, &opts, tx).expect("spawn");
        session.write(b"ping-42\r");
        let (out, _) = collect_until_exit(&rx, &session, 8);
        assert!(out.contains("got:ping-42"), "output: {out:?}");
    }

    #[test]
    fn resize_and_kill_are_accepted() {
        let (tx, _rx) = mpsc::channel();
        let mut opts = SpawnOptions::default_shell(80, 24, None);
        opts.program = "/bin/sh".into();
        opts.args = vec!["-c".into(), "sleep 30".into()];
        let mut session = spawn_session(9, &opts, tx).expect("spawn");
        session.resize(100, 30);
        session.write(b""); // no-op
        session.kill();
        assert!(session.exited);
    }

    #[test]
    fn missing_program_is_an_error_not_a_panic() {
        let (tx, _rx) = mpsc::channel();
        let mut opts = SpawnOptions::default_shell(80, 24, None);
        opts.program = "/definitely/not/a/real/program".into();
        let err = spawn_session(10, &opts, tx)
            .err()
            .expect("spawn should fail");
        assert!(err.contains("failed to spawn"), "{err}");
    }

    #[test]
    fn output_pipe_coalesces_wakes_until_acknowledged() {
        let (tx, rx) = mpsc::channel();
        let pipe = OutputPipe::new(5, Box::new(tx));
        assert!(pipe.push(b"hello "));
        assert!(pipe.push(b"world"));
        // Only one wake-up crosses the event queue for the whole burst.
        assert!(matches!(rx.try_recv(), Ok(UserEvent::Output { pane: 5 })));
        assert!(rx.try_recv().is_err());
        assert_eq!(pipe.take_limited(usize::MAX), b"hello world");
        // More output while the wake is still pending stays buffered silently.
        assert!(pipe.push(b"!"));
        assert!(rx.try_recv().is_err());
        // Acking the frame with pending bytes queues exactly one follow-up.
        pipe.ack();
        assert!(matches!(rx.try_recv(), Ok(UserEvent::Output { pane: 5 })));
        assert!(rx.try_recv().is_err());
        assert_eq!(pipe.take_limited(usize::MAX), b"!");
        pipe.ack();
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn limited_take_leaves_remainder_and_ack_requeues() {
        let (tx, rx) = mpsc::channel();
        let pipe = OutputPipe::new(6, Box::new(tx));
        assert!(pipe.push(b"abcdefghij"));
        assert!(matches!(rx.try_recv(), Ok(UserEvent::Output { pane: 6 })));
        assert_eq!(pipe.take_limited(4), b"abcd");
        // One wake is already in flight; no more until ack.
        assert!(rx.try_recv().is_err());
        pipe.ack();
        assert!(matches!(rx.try_recv(), Ok(UserEvent::Output { pane: 6 })));
        assert_eq!(pipe.take_limited(4), b"efgh");
        pipe.ack();
        assert!(matches!(rx.try_recv(), Ok(UserEvent::Output { pane: 6 })));
        assert_eq!(pipe.take_limited(4), b"ij");
        pipe.ack();
        assert!(rx.try_recv().is_err());
        // Interleaved partial takes + pushes keep order and stay bounded.
        assert!(pipe.push(b"12345678"));
        assert!(matches!(rx.try_recv(), Ok(UserEvent::Output { pane: 6 })));
        assert_eq!(pipe.take_limited(3), b"123");
        assert!(pipe.push(b"9"));
        assert_eq!(pipe.take_limited(100), b"456789");
        pipe.ack();
        assert!(rx.try_recv().is_err());
    }
}
