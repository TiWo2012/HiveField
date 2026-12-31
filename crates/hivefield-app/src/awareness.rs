//! Agent awareness: a best-effort, pure state machine that classifies what a
//! terminal pane is doing from the bytes it prints. Ported in spirit from
//! `src/agent-awareness.ts`.
//!
//! States:
//!  - `Starting`: freshly spawned, no output yet (or nothing for a short while)
//!  - `Working`:  output is flowing (or the tail shows a busy marker)
//!  - `Waiting`:  output has settled on a prompt/confirmation question
//!  - `Idle`:     quiet with no prompt-looking tail (or never printed anything)
//!  - `Exited`:   the PTY process is gone
//!
//! All time is injected (`now: Instant`) so the transitions are unit-testable
//! without sleeping.

use std::cell::Cell;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;

/// Output seen this recently counts as "working".
pub const WORKING_WINDOW: Duration = Duration::from_millis(1500);
/// How long a fresh pane with no output stays `Starting` before settling to `Idle`.
pub const STARTING_TIMEOUT: Duration = Duration::from_millis(1500);
/// Only the tail matters; bound it so a chatty session cannot grow forever.
const TAIL_LIMIT: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentState {
    Starting,
    Working,
    Waiting,
    Idle,
    Exited,
}

impl AgentState {
    /// Lowercase word shown in the sessions sidebar.
    pub fn label(self) -> &'static str {
        match self {
            AgentState::Starting => "starting",
            AgentState::Working => "working",
            AgentState::Waiting => "waiting",
            AgentState::Idle => "idle",
            AgentState::Exited => "exited",
        }
    }
}

/* ---------------------------------------------------------------------------
 * Pure classification helpers.
 * ------------------------------------------------------------------------- */

/// Remove ANSI/VT escape sequences from terminal output. Best-effort:
/// printable text and newlines survive, control sequences do not.
pub fn strip_ansi(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let len = chars.len();
    while i < len {
        let ch = chars[i];
        if ch != '\x1b' {
            out.push(ch);
            i += 1;
            continue;
        }
        let next = chars.get(i + 1).copied();
        match next {
            Some('[') => {
                // CSI: parameters/intermediates, then one final byte (@-~).
                i += 2;
                while i < len {
                    let code = chars[i] as u32;
                    i += 1;
                    if (0x40..=0x7e).contains(&code) {
                        break;
                    }
                }
            }
            Some(']') => {
                // OSC: ends with BEL or ST (ESC \).
                i += 2;
                while i < len {
                    if chars[i] == '\x07' {
                        i += 1;
                        break;
                    }
                    if chars[i] == '\x1b' && chars.get(i + 1) == Some(&'\\') {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
            }
            Some('P') | Some('^') | Some('_') => {
                // DCS / PM / APC: ends with ST.
                i += 2;
                while i < len {
                    if chars[i] == '\x1b' && chars.get(i + 1) == Some(&'\\') {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
            }
            Some('(') | Some(')') | Some('*') | Some('+') => i += 3, // charset: ESC ( <byte>
            Some(_) => i += 2,                                       // two-byte escape (e.g. ESC 7)
            None => i += 1,
        }
    }
    out
}

/// The last non-blank visible line of a tail, with carriage-return redraws
/// normalized away. TUI agents redraw whole screens, so the final line is
/// usually the most meaningful one.
pub fn last_visible_line(tail: &str) -> String {
    let clean = strip_ansi(tail).replace('\r', "\n");
    for line in clean.split('\n').rev() {
        let line = line.trim();
        if !line.is_empty() {
            return line.to_string();
        }
    }
    String::new()
}

/// High-confidence "the agent wants input" patterns.
fn waiting_patterns() -> &'static [(Regex, &'static str)] {
    static PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
        let p =
            |re: &str, reason: &'static str| (Regex::new(re).expect("valid waiting regex"), reason);
        vec![
            p(
                r"(?i)\b(?:do you want|would you like|shall i|should i)\b[^\n?]{0,120}\?",
                "asks a question",
            ),
            p(
                r"(?i)\b(?:continue|proceed|approve|confirm|overwrite|retry|allow|deny)\b[^\n?]{0,120}\?",
                "asks for confirmation",
            ),
            p(r"(?i)\[(?:y/n|Y/n|y/N)\]", "yes/no prompt"),
            p(r"(?i)\b(?:yes|no)\s*/\s*(?:no|yes)\b", "yes/no prompt"),
            p(
                r"(?i)\bpress (?:enter|any key|space|return)\b",
                "waits for Enter",
            ),
            p(
                r"(?i)\bwaiting for (?:input|your input|you|approval|confirmation|response|instructions)\b",
                "waiting for input",
            ),
            p(
                r"(?i)\b(?:input|response|approval|confirmation) (?:needed|required)\b",
                "input needed",
            ),
            p(
                r"(?i)\b(?:needs?|awaiting) (?:your )?(?:input|approval|confirmation|review)\b",
                "waiting for input",
            ),
        ]
    });
    &PATTERNS
}

/// Trailing prompt marker (`>`, `❯`, `$`, `#`, `%`) on its own line.
fn prompt_marker_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|\n)\s*(?:[│|]\s*)?(?:>|❯|›|\$|#|%|\?)\s*$").expect("valid prompt regex")
    });
    &RE
}

fn busy_patterns() -> &'static [(Regex, &'static str)] {
    static PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
        let p =
            |re: &str, reason: &'static str| (Regex::new(re).expect("valid busy regex"), reason);
        vec![
            p(r"(?i)\besc(?:ape)? to interrupt\b", "agent is working"),
            p(
                r"(?i)\b(?:thinking|working|running|generating|analyzing|searching)\b[.…\s]*$",
                "agent is working",
            ),
            p(r"[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏⣾⣽⣻⢿⡿⣟⣯⣷]\s*$", "agent is working"),
        ]
    });
    &PATTERNS
}

/// Whether the tail's last visible line looks like a prompt awaiting input.
pub fn detect_waiting_prompt(tail: &str) -> Option<&'static str> {
    let line = last_visible_line(tail);
    if line.is_empty() {
        return None;
    }
    for (re, reason) in waiting_patterns() {
        if re.is_match(&line) {
            return Some(reason);
        }
    }
    let clean = strip_ansi(tail).replace('\r', "\n");
    if prompt_marker_re().is_match(&clean) {
        return Some("prompt is ready");
    }
    None
}

/// Whether the tail looks like an agent that is actively working.
pub fn detect_busy_signal(tail: &str) -> Option<&'static str> {
    let line = last_visible_line(tail);
    if line.is_empty() {
        return None;
    }
    for (re, reason) in busy_patterns() {
        if re.is_match(&line) {
            return Some(reason);
        }
    }
    None
}

/// Classify a tail given how long it has been quiet. Pure: no state, no clock.
pub fn classify(tail: &str, quiet: Duration, saw_output: bool) -> (AgentState, &'static str) {
    if !saw_output || strip_ansi(tail).trim().is_empty() {
        return (AgentState::Starting, "starting up");
    }
    if let Some(busy) = detect_busy_signal(tail) {
        return (AgentState::Working, busy);
    }
    if quiet < WORKING_WINDOW {
        return (AgentState::Working, "producing output");
    }
    if let Some(waiting) = detect_waiting_prompt(tail) {
        return (AgentState::Waiting, waiting);
    }
    (AgentState::Idle, "output settled")
}

/* ---------------------------------------------------------------------------
 * Stateful tracker with injectable time.
 * ------------------------------------------------------------------------- */

#[derive(Clone, Debug)]
pub struct Awareness {
    state: AgentState,
    reason: &'static str,
    tail: String,
    last_output: Instant,
    updated: Instant,
    saw_output: bool,
    exited: bool,
    /// Bumped whenever `tail` changes; keys the cached settled classification.
    tail_rev: u64,
    /// Cached `(tail_rev, state, reason)` once output has been quiet for a full
    /// working window. The tail classification runs regexes over up to
    /// `TAIL_LIMIT` bytes, so it must not be repeated on every event-loop tick
    /// or per-pane sidebar redraw.
    settled: Cell<Option<(u64, AgentState, &'static str)>>,
}

impl Awareness {
    pub fn new(now: Instant) -> Self {
        Self {
            state: AgentState::Starting,
            reason: "starting up",
            tail: String::new(),
            last_output: now,
            updated: now,
            saw_output: false,
            exited: false,
            tail_rev: 0,
            settled: Cell::new(None),
        }
    }

    fn compute(&self, now: Instant) -> (AgentState, &'static str) {
        if self.exited {
            return (AgentState::Exited, "session ended");
        }
        if !self.saw_output {
            if now.saturating_duration_since(self.last_output) >= STARTING_TIMEOUT {
                return (AgentState::Idle, "no output yet");
            }
            return (AgentState::Starting, "starting up");
        }
        let quiet = now.saturating_duration_since(self.last_output);
        if quiet < WORKING_WINDOW {
            // Output is still flowing: the state is Working regardless of what
            // the tail says, so skip stripping/scanning the tail entirely.
            return (AgentState::Working, "producing output");
        }
        if let Some((rev, state, reason)) = self.settled.get() {
            if rev == self.tail_rev {
                return (state, reason);
            }
        }
        let (state, reason) = classify(&self.tail, quiet, true);
        self.settled.set(Some((self.tail_rev, state, reason)));
        (state, reason)
    }

    fn set(&mut self, next: AgentState, reason: &'static str, now: Instant) {
        if self.state != next || self.reason != reason {
            self.state = next;
            self.reason = reason;
            self.updated = now;
        }
    }

    /// Observe a chunk of output. Returns the resulting state.
    pub fn on_output(&mut self, now: Instant, data: &[u8]) -> AgentState {
        if self.exited || data.is_empty() {
            return self.state;
        }
        self.last_output = now;
        self.saw_output = true;
        // Only the trailing TAIL_LIMIT bytes matter: avoid appending a huge
        // chunk (or copying a large tail out) only to immediately drain it.
        if data.len() >= TAIL_LIMIT {
            let recent = &data[data.len() - TAIL_LIMIT..];
            let text = String::from_utf8_lossy(recent);
            self.tail.clear();
            self.tail.push_str(&text);
        } else {
            let text = String::from_utf8_lossy(data);
            self.tail.push_str(&text);
        }
        if self.tail.len() > TAIL_LIMIT {
            let mut cut = self.tail.len() - TAIL_LIMIT;
            while cut < self.tail.len() && !self.tail.is_char_boundary(cut) {
                cut += 1;
            }
            self.tail.drain(..cut);
        }
        self.tail_rev = self.tail_rev.wrapping_add(1);
        self.settled.set(None);
        self.set(AgentState::Working, "producing output", now);
        self.state
    }

    /// The PTY exited: keep the final state visible but stop tracking output.
    pub fn on_exit(&mut self, now: Instant) -> AgentState {
        self.exited = true;
        self.set(AgentState::Exited, "session ended", now);
        self.state
    }

    /// Re-classify using `now` and record any transition. This is the state
    /// machine's tick entry point.
    pub fn state(&mut self, now: Instant) -> AgentState {
        let (next, reason) = self.compute(now);
        self.set(next, reason, now);
        self.state
    }

    /// Non-mutating view of the state at `now` (for rendering/sidebar rows).
    pub fn peek(&self, now: Instant) -> AgentState {
        self.compute(now).0
    }

    pub fn current(&self) -> AgentState {
        self.state
    }

    pub fn reason(&self) -> &'static str {
        self.reason
    }

    /// Whether the state machine still has a pending time-based transition
    /// (so the event loop should keep ticking).
    pub fn is_busy(&self) -> bool {
        matches!(self.state, AgentState::Starting | AgentState::Working)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> Instant {
        Instant::now()
    }

    #[test]
    fn strip_ansi_removes_csi_osc_and_charset_sequences() {
        let input = "\x1b[31mred\x1b[0m \x1b]0;title\x07ok \x1b(Bplain\x1bPdata\x1b\\!";
        assert_eq!(strip_ansi(input), "red ok plain!");
    }

    #[test]
    fn last_visible_line_skips_blank_and_handles_cr() {
        assert_eq!(last_visible_line("one\ntwo\n\n  "), "two");
        assert_eq!(last_visible_line("spinner\rfinal line\r\n"), "final line");
        assert_eq!(last_visible_line("\x1b[32mgreen\x1b[0m"), "green");
        assert_eq!(last_visible_line(" \n \n"), "");
    }

    #[test]
    fn waiting_prompt_detection_matches_high_confidence_cues() {
        assert_eq!(
            detect_waiting_prompt("Do you want to continue?"),
            Some("asks a question")
        );
        assert_eq!(
            detect_waiting_prompt("Overwrite file? "),
            Some("asks for confirmation")
        );
        assert_eq!(
            detect_waiting_prompt("Proceed? [y/n]"),
            Some("asks for confirmation")
        );
        assert_eq!(detect_waiting_prompt("[y/n]"), Some("yes/no prompt"));
        assert_eq!(
            detect_waiting_prompt("Press enter to continue"),
            Some("waits for Enter")
        );
        assert_eq!(
            detect_waiting_prompt("Waiting for your input..."),
            Some("waiting for input")
        );
        assert_eq!(
            detect_waiting_prompt("Approval required"),
            Some("input needed")
        );
        assert_eq!(
            detect_waiting_prompt("Needs your review"),
            Some("waiting for input")
        );
        assert_eq!(detect_waiting_prompt("done\n❯ "), Some("prompt is ready"));
        assert_eq!(detect_waiting_prompt("normal report output"), None);
    }

    #[test]
    fn busy_signal_detection_keeps_working_while_quiet() {
        assert_eq!(
            detect_busy_signal("esc to interrupt"),
            Some("agent is working")
        );
        assert_eq!(detect_busy_signal("Thinking..."), Some("agent is working"));
        assert_eq!(detect_busy_signal("Running"), Some("agent is working"));
        assert_eq!(
            detect_busy_signal("\x1b[32mworking\x1b[0m"),
            Some("agent is working")
        );
        assert_eq!(detect_busy_signal("plain text"), None);
    }

    #[test]
    fn classify_uses_quiet_window_and_tail() {
        assert_eq!(
            classify("", Duration::from_secs(5), false).0,
            AgentState::Starting
        );
        assert_eq!(
            classify("hello", Duration::from_millis(100), true).0,
            AgentState::Working
        );
        assert_eq!(classify("hello", WORKING_WINDOW, true).0, AgentState::Idle);
        assert_eq!(
            classify("Continue? [y/n]", WORKING_WINDOW, true),
            (AgentState::Waiting, "asks for confirmation")
        );
        assert_eq!(
            classify("[y/n]", WORKING_WINDOW, true),
            (AgentState::Waiting, "yes/no prompt")
        );
        assert_eq!(
            classify("Thinking...", WORKING_WINDOW * 10, true).0,
            AgentState::Working
        );
    }

    #[test]
    fn state_machine_transitions_through_all_states_without_sleeping() {
        let now = t0();
        let mut a = Awareness::new(now);
        assert_eq!(a.current(), AgentState::Starting);
        assert_eq!(
            a.state(now + Duration::from_millis(100)),
            AgentState::Starting
        );
        assert!(a.is_busy());

        // Output arrives -> working, and stays working inside the window.
        let t1 = now + Duration::from_millis(200);
        assert_eq!(a.on_output(t1, b"Continue? [y/n] "), AgentState::Working);
        assert_eq!(a.current(), AgentState::Working);
        assert!(a.is_busy());
        assert_eq!(
            a.state(t1 + Duration::from_millis(1000)),
            AgentState::Working
        );

        // Silent past the window with a prompt-looking tail -> waiting.
        let t2 = t1 + WORKING_WINDOW + Duration::from_millis(1);
        assert_eq!(a.state(t2), AgentState::Waiting);
        assert_eq!(a.reason(), "asks for confirmation");
        assert!(!a.is_busy());
        // peek agrees and doesn't mutate.
        assert_eq!(a.peek(t2), AgentState::Waiting);

        // New output wakes it back up.
        let t3 = t2 + Duration::from_millis(50);
        a.on_output(t3, b"\nmore");
        assert_eq!(a.current(), AgentState::Working);

        // Exiting is terminal, even if more output is fed.
        let t4 = t3 + Duration::from_millis(10);
        assert_eq!(a.on_exit(t4), AgentState::Exited);
        assert_eq!(a.on_output(t4, b"late"), AgentState::Exited);
        assert_eq!(a.state(t4 + Duration::from_secs(10)), AgentState::Exited);
        assert!(!a.is_busy());
    }

    #[test]
    fn settled_prompt_waits_and_non_prompt_goes_idle() {
        let now = t0();
        let mut prompt = Awareness::new(now);
        prompt.on_output(now, b"Continue? [y/n] ");
        assert_eq!(prompt.state(now + WORKING_WINDOW), AgentState::Waiting);

        let mut report = Awareness::new(now);
        report.on_output(now, b"finished writing 3 files\n");
        assert_eq!(report.state(now + WORKING_WINDOW), AgentState::Idle);
        assert_eq!(report.reason(), "output settled");

        let mut busy = Awareness::new(now);
        busy.on_output(now, b"working...\n");
        assert_eq!(busy.state(now + WORKING_WINDOW * 5), AgentState::Working);
    }

    #[test]
    fn fresh_pane_without_output_settles_from_starting_to_idle() {
        let now = t0();
        let mut a = Awareness::new(now);
        assert_eq!(a.peek(now + STARTING_TIMEOUT / 2), AgentState::Starting);
        assert_eq!(a.state(now + STARTING_TIMEOUT), AgentState::Idle);
        assert_eq!(a.reason(), "no output yet");
    }

    #[test]
    fn chained_ansi_output_keeps_tail_bounded() {
        let now = t0();
        let mut a = Awareness::new(now);
        for i in 0..500 {
            a.on_output(
                now,
                format!("\x1b[2Kline {i} 0123456789abcdef\n").as_bytes(),
            );
        }
        assert!(a.tail.len() <= TAIL_LIMIT);
        assert_eq!(
            a.last_visible_line_for_test().trim(),
            "line 499 0123456789abcdef"
        );
        // A single oversized chunk is trimmed to the tail without growing.
        let big = format!("{}\nfinal line", "x".repeat(TAIL_LIMIT * 4));
        a.on_output(now, big.as_bytes());
        assert!(a.tail.len() <= TAIL_LIMIT);
        assert!(a.last_visible_line_for_test().ends_with("final line"));
    }

    #[test]
    fn settled_classification_is_cheap_and_stable() {
        let now = t0();
        let mut a = Awareness::new(now);
        a.on_output(now, b"Continue? [y/n] ");
        let t = now + WORKING_WINDOW + Duration::from_millis(1);
        assert_eq!(a.state(t), AgentState::Waiting);
        assert_eq!(a.reason(), "asks for confirmation");
        // Repeated ticks/peeks reuse the cached result; no state change.
        for _ in 0..10 {
            assert_eq!(a.state(t + Duration::from_secs(1)), AgentState::Waiting);
            assert_eq!(a.peek(t + Duration::from_secs(1)), AgentState::Waiting);
        }
        // New output invalidates the cached classification.
        a.on_output(t + Duration::from_secs(2), b"\nthinking");
        assert_eq!(
            a.state(t + Duration::from_secs(2) + Duration::from_millis(10)),
            AgentState::Working
        );
        assert_eq!(
            a.state(t + Duration::from_secs(2) + WORKING_WINDOW + Duration::from_millis(1)),
            AgentState::Working
        );
    }

    impl Awareness {
        fn last_visible_line_for_test(&self) -> String {
            last_visible_line(&self.tail)
        }
    }
}
