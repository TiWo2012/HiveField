//! Minimal todo.txt support for the native todo panel: parsing, completion
//! toggling (with completion dates) and saving.

use std::path::{Path, PathBuf};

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
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b[..4].iter().all(|c| c.is_ascii_digit()) && b[5..7].iter().all(|c| c.is_ascii_digit()) && b[8..].iter().all(|c| c.is_ascii_digit())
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
        TodoItem { line, raw: raw.to_string(), done: true, completion_date, text: text.trim_end().to_string() }
    } else {
        // Open tasks may start with a creation date; strip it for display.
        let text = match trimmed.split_once(' ') {
            Some((first, rest)) if is_date(first) => rest.to_string(),
            _ => trimmed.to_string(),
        };
        TodoItem { line, raw: raw.to_string(), done: false, completion_date: None, text: text.trim_end().to_string() }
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
                return format!("{second} {}", rest2.trim_start()).trim_end().to_string();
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
    let lines: Vec<String> = text.lines().map(|l| l.trim_end_matches('\r').to_string()).collect();
    let items = lines.iter().enumerate().map(|(i, l)| parse_line(i, l)).filter(|it| !it.raw.trim().is_empty()).collect();
    Ok((lines, items))
}

/// Toggle the completion state of line `index`, write the file back, and
/// return the reloaded lines/items.
pub fn toggle_in_file(path: &Path, index: usize, today: &str) -> std::io::Result<(Vec<String>, Vec<TodoItem>)> {
    let (mut lines, _) = load(path)?;
    if index >= lines.len() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "line index out of range"));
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
        assert_eq!(toggle_line("write tests", "2026-12-15"), "x 2026-12-15 write tests");
        assert_eq!(toggle_line("x 2026-12-15 write tests", "2026-12-16"), "write tests");
        // Creation date is preserved when a task is un-completed.
        assert_eq!(toggle_line("x 2026-12-15 2026-12-01 task", "2026-12-16"), "2026-12-01 task");
        // Trailing whitespace is dropped when completing.
        assert_eq!(toggle_line("task   ", "2026-12-15"), "x 2026-12-15 task");
        // Roundtrip open -> done -> open for a plain task.
        let once = toggle_line("plain", "2026-12-15");
        assert_eq!(toggle_line(&once, "2026-12-16"), "plain");
        // A line that merely starts with 'x' without a space is not done.
        assert_eq!(toggle_line("xylophone", "2026-12-15"), "x 2026-12-15 xylophone");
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
        std::fs::write(&path, "first task\r\n\nx 2026-01-01 done task\n+project no dates\n").unwrap();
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
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "x 2026-12-15 first task\n\nx 2026-01-01 done task\n+project no dates\n");
        let (_, items) = toggle_in_file(&path, 2, "2026-12-15").unwrap();
        assert!(!items[1].done);
        // Out-of-range toggle is a clean error.
        assert!(toggle_in_file(&path, 99, "2026-12-15").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
