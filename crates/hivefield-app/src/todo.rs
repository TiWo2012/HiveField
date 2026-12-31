//! Todo.txt support for the native todo panel: parsing, completion toggling
//! (with completion dates), saving, and task-dispatch assignment tracking.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long to let an agent boot before typing a dispatched task into its
/// prompt.
pub const AGENT_BOOT_MS: u64 = 3000;
pub const AGENT_BOOT: Duration = Duration::from_millis(AGENT_BOOT_MS);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoItem {
    /// Zero-based line index in the file.
    pub line: usize,
    pub raw: String,
    pub done: bool,
    pub completion_date: Option<String>,
    /// Remaining text after the completion marker/date.
    pub text: String,
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(|c| c.is_ascii_digit())
        && b[5..7].iter().all(|c| c.is_ascii_digit())
        && b[8..].iter().all(|c| c.is_ascii_digit())
}

/// Normalize task text into the key used to track a dispatch assignment:
/// surrounding whitespace stripped and internal runs collapsed to one space.
pub fn task_key(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text sent to an agent for a parsed task (description, falling back to
/// the raw line when the description is empty).
pub fn item_task_text(item: &TodoItem) -> String {
    let text = item.text.trim();
    if text.is_empty() {
        item.raw.trim().to_string()
    } else {
        text.to_string()
    }
}

/// Epoch milliseconds, used only for ordering/display of assignments.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

/// One task handed to an independent agent pane/session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskAssignment {
    /// Normalized task text used as the assignment key.
    pub key: String,
    /// Task text sent to the agent.
    pub task: String,
    /// Agent id (the pane's mode).
    pub mode: String,
    /// Human-readable agent label.
    pub label: String,
    /// Pane/session id owned by the assignment.
    pub pane: u64,
    /// Epoch milliseconds when the task was dispatched.
    pub at: u64,
}

/// Task dispatch assignments, keyed by normalized task text.
#[derive(Clone, Debug, Default)]
pub struct TaskAssignments {
    by_key: HashMap<String, TaskAssignment>,
}

impl TaskAssignments {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record an assignment, replacing any previous assignment for the same
    /// normalized task text. Returns the replaced assignment, if any.
    pub fn insert(&mut self, assignment: TaskAssignment) -> Option<TaskAssignment> {
        self.by_key.insert(assignment.key.clone(), assignment)
    }

    /// The current assignment for a task line, if it has been dispatched.
    pub fn get(&self, task: &str) -> Option<&TaskAssignment> {
        self.by_key.get(&task_key(task))
    }

    pub fn get_by_key(&self, key: &str) -> Option<&TaskAssignment> {
        self.by_key.get(key)
    }

    #[allow(dead_code)]
    pub fn is_assigned(&self, task: &str) -> bool {
        self.by_key.contains_key(&task_key(task))
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.by_key.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }

    /// Snapshot of every assignment, newest first (ties ordered by key).
    #[allow(dead_code)]
    pub fn all_newest_first(&self) -> Vec<TaskAssignment> {
        let mut out: Vec<TaskAssignment> = self.by_key.values().cloned().collect();
        out.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.key.cmp(&b.key)));
        out
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        self.by_key.clear();
    }
}

/// Open tasks that should be dispatched: blank/done tasks are skipped, an
/// optional `texts` filter restricts to matching task keys, duplicate task
/// texts are dispatched once, and already-assigned tasks are skipped unless
/// `include_assigned` is set.
pub fn tasks_to_dispatch(
    items: &[TodoItem],
    texts: Option<&[String]>,
    include_assigned: bool,
    assignments: &TaskAssignments,
) -> Vec<String> {
    let wanted: Option<Vec<String>> = texts
        .filter(|t| !t.is_empty())
        .map(|t| t.iter().map(|s| task_key(s)).collect());
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for item in items {
        if item.done {
            continue;
        }
        let text = item_task_text(item);
        let key = task_key(&text);
        if key.is_empty() {
            continue;
        }
        if let Some(wanted) = &wanted {
            if !wanted.iter().any(|w| w == &key) {
                continue;
            }
        }
        if !include_assigned && assignments.get_by_key(&key).is_some() {
            continue;
        }
        if !seen.insert(key) {
            continue;
        }
        out.push(text);
    }
    out
}

/// Parse one todo.txt line.
pub fn parse_line(line: usize, raw: &str) -> TodoItem {
    let trimmed = raw.trim_start();
    if let Some(rest) = trimmed.strip_prefix("x ") {
        let rest = rest.trim_start();
        let (first, tail) = rest.split_once(' ').unwrap_or((rest, ""));
        let (completion_date, after) = if is_date(first) {
            (Some(first.to_string()), tail.trim_start())
        } else {
            (None, rest)
        };
        // A creation date directly after the completion date is metadata, not
        // task text.
        let text = match after.split_once(' ') {
            Some((first, rest)) if is_date(first) => rest.to_string(),
            _ => after.to_string(),
        };
        TodoItem {
            line,
            raw: raw.to_string(),
            done: true,
            completion_date,
            text: text.trim_end().to_string(),
        }
    } else {
        // Open tasks may start with a creation date; strip it for display.
        let text = match trimmed.split_once(' ') {
            Some((first, rest)) if is_date(first) => rest.to_string(),
            _ => trimmed.to_string(),
        };
        TodoItem {
            line,
            raw: raw.to_string(),
            done: false,
            completion_date: None,
            text: text.trim_end().to_string(),
        }
    }
}

/// Toggle a line's completion state. Completing prefixes `x <today> `;
/// un-completing removes the `x` and completion date, keeping a directly
/// following creation date.
pub fn toggle_line(raw: &str, today: &str) -> String {
    let trimmed = raw.trim_start();
    if let Some(rest) = trimmed.strip_prefix("x ") {
        let rest = rest.trim_start();
        let (first, tail) = rest.split_once(' ').unwrap_or((rest, ""));
        if is_date(first) {
            let (second, rest2) = tail.split_once(' ').unwrap_or((tail, ""));
            if is_date(second) {
                // Keep the creation date, drop the completion date.
                return format!("{second} {}", rest2.trim_start())
                    .trim_end()
                    .to_string();
            }
            // Only a completion date: drop it.
            return tail.trim_end().to_string();
        }
        rest.trim_end().to_string()
    } else {
        format!("x {today} {}", trimmed.trim_end())
    }
}

/// Days since the Unix epoch to a civil `(year, month, day)` (Howard
/// Hinnant's algorithm; valid for all practical dates).
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Format a day count as `YYYY-MM-DD`.
pub fn format_day(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Today's date as `YYYY-MM-DD` (UTC).
pub fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_day(secs.div_euclid(86_400))
}

pub fn todo_path(dir: &Path) -> PathBuf {
    dir.join("todo.txt")
}

/// Read and parse a todo.txt file. Returns `(raw_lines, items)`.
pub fn load(path: &Path) -> std::io::Result<(Vec<String>, Vec<TodoItem>)> {
    let text = std::fs::read_to_string(path)?;
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect();
    let items = lines
        .iter()
        .enumerate()
        .map(|(i, l)| parse_line(i, l))
        .filter(|it| !it.raw.trim().is_empty())
        .collect();
    Ok((lines, items))
}

/// Toggle the completion state of line `index`, write the file back, and
/// return the reloaded lines/items.
pub fn toggle_in_file(
    path: &Path,
    index: usize,
    today: &str,
) -> std::io::Result<(Vec<String>, Vec<TodoItem>)> {
    let (mut lines, _) = load(path)?;
    if index >= lines.len() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "line index out of range",
        ));
    }
    lines[index] = toggle_line(&lines[index], today);
    let mut out = lines.join("\n");
    out.push('\n');
    std::fs::write(path, out)?;
    load(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_and_completed_lines_with_dates() {
        let open = parse_line(0, "2026-01-02 write tests +hive @dev");
        assert!(!open.done);
        assert_eq!(open.text, "write tests +hive @dev");
        let no_date = parse_line(1, "(A) important task");
        assert!(!no_date.done);
        assert_eq!(no_date.text, "(A) important task");

        let done = parse_line(2, "x 2026-01-03 2026-01-02 finished thing");
        assert!(done.done);
        assert_eq!(done.completion_date.as_deref(), Some("2026-01-03"));
        assert_eq!(done.text, "finished thing");

        let done_only = parse_line(3, "x 2026-01-03 completed without creation date");
        assert_eq!(done_only.completion_date.as_deref(), Some("2026-01-03"));
        assert_eq!(done_only.text, "completed without creation date");

        let bare = parse_line(4, "x no date completed");
        assert!(bare.done);
        assert_eq!(bare.completion_date, None);
        assert_eq!(bare.text, "no date completed");
    }

    #[test]
    fn toggling_completes_and_uncompletes_preserving_creation_date() {
        assert_eq!(
            toggle_line("write tests", "2026-12-15"),
            "x 2026-12-15 write tests"
        );
        assert_eq!(
            toggle_line("x 2026-12-15 write tests", "2026-12-16"),
            "write tests"
        );
        // Creation date is preserved when a task is un-completed.
        assert_eq!(
            toggle_line("x 2026-12-15 2026-12-01 task", "2026-12-16"),
            "2026-12-01 task"
        );
        // Trailing whitespace is dropped when completing.
        assert_eq!(toggle_line("task   ", "2026-12-15"), "x 2026-12-15 task");
        // Roundtrip open -> done -> open for a plain task.
        let once = toggle_line("plain", "2026-12-15");
        assert_eq!(toggle_line(&once, "2026-12-16"), "plain");
        // A line that merely starts with 'x' without a space is not done.
        assert_eq!(
            toggle_line("xylophone", "2026-12-15"),
            "x 2026-12-15 xylophone"
        );
    }

    #[test]
    fn civil_date_conversion_matches_known_days() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
        assert_eq!(civil_from_days(20_089), (2025, 1, 1));
        assert_eq!(civil_from_days(20_454), (2026, 1, 1));
        assert_eq!(format_day(11_016), "2000-02-29");
        assert_eq!(format_day(-1), "1969-12-31");
        let t = today();
        assert_eq!(t.len(), 10);
        assert!(is_date(&t), "{t}");
    }

    #[test]
    fn load_and_toggle_files_roundtrip() {
        let dir = std::env::temp_dir().join(format!("hivefield-todo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = todo_path(&dir);
        assert!(load(&path).is_err());
        std::fs::write(
            &path,
            "first task\r\n\nx 2026-01-01 done task\n+project no dates\n",
        )
        .unwrap();
        let (lines, items) = load(&path).unwrap();
        assert_eq!(lines.len(), 4);
        // Blank line is not shown as an item.
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].line, 0);
        assert_eq!(items[1].line, 2);
        assert!(items[1].done);
        assert_eq!(items[2].line, 3);

        let (_, items) = toggle_in_file(&path, 0, "2026-12-15").unwrap();
        assert!(items[0].done);
        assert_eq!(items[0].completion_date.as_deref(), Some("2026-12-15"));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "x 2026-12-15 first task\n\nx 2026-01-01 done task\n+project no dates\n"
        );
        let (_, items) = toggle_in_file(&path, 2, "2026-12-15").unwrap();
        assert!(!items[1].done);
        // Out-of-range toggle is a clean error.
        assert!(toggle_in_file(&path, 99, "2026-12-15").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn task_key_normalizes_whitespace_but_keeps_tags() {
        assert_eq!(task_key("  fix   the\tbug  "), "fix the bug");
        assert_eq!(
            task_key("Ship it @work +release!"),
            "Ship it @work +release!"
        );
        assert_eq!(task_key("   "), "");
    }

    #[test]
    fn assignments_track_by_normalized_key_and_replace_duplicates() {
        let mut store = TaskAssignments::new();
        assert!(store.is_empty());
        assert!(store.get("do it").is_none());
        let a = TaskAssignment {
            key: task_key("  do   it "),
            task: "do   it".into(),
            mode: "codex".into(),
            label: "Codex".into(),
            pane: 7,
            at: 100,
        };
        assert!(store.insert(a.clone()).is_none());
        assert!(store.is_assigned("do it"));
        assert_eq!(store.get("do   it").map(|x| x.pane), Some(7));
        assert_eq!(store.len(), 1);
        // Re-dispatching the same task replaces its assignment.
        let b = TaskAssignment {
            pane: 9,
            at: 200,
            ..a.clone()
        };
        assert_eq!(store.insert(b.clone()).unwrap().pane, 7);
        assert_eq!(store.get("do it").map(|x| x.pane), Some(9));
        assert_eq!(store.len(), 1);
        // Other tasks can be added and snapshot order is newest first.
        let c = TaskAssignment {
            key: task_key("later"),
            task: "later".into(),
            pane: 3,
            at: 150,
            ..a.clone()
        };
        store.insert(c.clone());
        let all = store.all_newest_first();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].pane, 9);
        assert_eq!(all[1].pane, 3);
        store.clear();
        assert!(store.is_empty());
    }

    #[test]
    fn tasks_to_dispatch_skips_done_assigned_and_duplicate_tasks() {
        let dir =
            std::env::temp_dir().join(format!("hivefield-todo-dispatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = todo_path(&dir);
        std::fs::write(
            &path,
            "first task\n\nx 2026-01-01 done task\nfirst   task\nsecond task\n",
        )
        .unwrap();
        let (_, items) = load(&path).unwrap();
        let mut store = TaskAssignments::new();
        store.insert(TaskAssignment {
            key: task_key("second task"),
            task: "second task".into(),
            mode: "codex".into(),
            label: "Codex".into(),
            pane: 1,
            at: 1,
        });
        assert_eq!(
            tasks_to_dispatch(&items, None, false, &store),
            vec!["first task"]
        );
        // include_assigned dispatches assigned tasks too, still once each.
        assert_eq!(
            tasks_to_dispatch(&items, None, true, &store),
            vec!["first task", "second task"]
        );
        // An explicit text filter is matched by normalized task key.
        let wanted = vec![" second   task ".to_string()];
        assert_eq!(
            tasks_to_dispatch(&items, Some(&wanted), true, &store),
            vec!["second task"]
        );
        let none = vec!["missing".to_string()];
        assert!(tasks_to_dispatch(&items, Some(&none), true, &store).is_empty());
        // An empty filter means no filter.
        assert_eq!(
            tasks_to_dispatch(&items, Some(&[]), true, &store),
            vec!["first task", "second task"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
