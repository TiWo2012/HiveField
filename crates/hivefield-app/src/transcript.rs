//! Plain-text transcript export paths and safe file writing.
//!
//! The terminal core produces the transcript text itself; this module handles
//! default file names, `~`/relative path resolution for the save form, and
//! refusing to clobber an existing file.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Turn a pane title into a safe, short file-name component.
pub fn sanitize_title(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.trim().chars() {
        let mapped = if c.is_ascii_alphanumeric() {
            c.to_ascii_lowercase()
        } else if matches!(c, '-' | '_' | '.') {
            c
        } else {
            '-'
        };
        if mapped == '-' && (out.is_empty() || out.ends_with('-')) {
            continue;
        }
        out.push(mapped);
        if out.len() >= 40 {
            break;
        }
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '.' || c == '_');
    if trimmed.is_empty() {
        "session".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Default export name: `hivefield-<title>-<timestamp>.txt`.
pub fn default_file_name(title: &str, timestamp: &str) -> String {
    format!("hivefield-{}-{timestamp}.txt", sanitize_title(title))
}

/// Format Unix seconds as a compact UTC timestamp (`YYYYMMDD-HHMMSSZ`).
pub fn utc_timestamp_from_secs(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // Howard Hinnant's civil-from-days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}Z")
}

/// Current UTC timestamp for default export names.
pub fn utc_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    utc_timestamp_from_secs(secs)
}

/// Expand `~` / `~/…` and resolve relative save paths against `cwd`.
pub fn resolve_export_path(
    input: &str,
    cwd: &Path,
    home: Option<&Path>,
) -> Result<PathBuf, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Enter a file path".to_string());
    }
    let expanded = if trimmed == "~" {
        home.ok_or_else(|| "Home directory unavailable".to_string())?
            .to_path_buf()
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        home.ok_or_else(|| "Home directory unavailable".to_string())?
            .join(rest)
    } else {
        PathBuf::from(trimmed)
    };
    let path = if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    };
    if path.is_dir() {
        return Err(format!("Path is a directory: {}", path.display()));
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.is_dir() {
            return Err(format!("Directory does not exist: {}", parent.display()));
        }
    }
    Ok(path)
}

/// Pick `dir/name`, or `dir/<stem>-2.<ext>`, `-3`, … when it already exists.
pub fn unique_path(dir: &Path, file_name: &str) -> PathBuf {
    let first = dir.join(file_name);
    if !first.exists() {
        return first;
    }
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name);
    let ext = path.extension().and_then(|s| s.to_str());
    for n in 2u32.. {
        let candidate = match ext {
            Some(ext) => dir.join(format!("{stem}-{n}.{ext}")),
            None => dir.join(format!("{stem}-{n}")),
        };
        if !candidate.exists() {
            return candidate;
        }
    }
    first
}

/// Write a new transcript file, refusing to overwrite an existing path.
pub fn write_new(path: &Path, content: &str) -> Result<(), String> {
    let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            return Err(format!("File already exists: {}", path.display()));
        }
        Err(e) => return Err(format!("Could not create {}: {e}", path.display())),
    };
    if let Err(e) = file
        .write_all(content.as_bytes())
        .and_then(|()| file.flush())
    {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(format!("Could not write {}: {e}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hivefield-transcript-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn titles_and_default_names_are_sanitized() {
        assert_eq!(sanitize_title("  My Shell / dev:1  "), "my-shell-dev-1");
        assert_eq!(sanitize_title("///"), "session");
        assert_eq!(sanitize_title(""), "session");
        assert_eq!(
            sanitize_title(
                "a very long title that keeps going well past the forty character limit"
            ),
            "a-very-long-title-that-keeps-going-well"
        );
        let name = default_file_name("opencode: project", "20261223-115500Z");
        assert_eq!(name, "hivefield-opencode-project-20261223-115500Z.txt");
        assert_eq!(
            name,
            default_file_name("opencode: project", "20261223-115500Z")
        );
    }

    #[test]
    fn utc_timestamps_format_known_epochs() {
        assert_eq!(utc_timestamp_from_secs(0), "19700101-000000Z");
        assert_eq!(utc_timestamp_from_secs(1_700_000_000), "20231114-221320Z");
        assert_eq!(utc_timestamp_from_secs(1_798_000_000), "20261223-042640Z");
    }

    #[test]
    fn export_paths_expand_home_and_resolve_relative_to_cwd() {
        let root = temp_dir("paths");
        let home = root.join("home");
        let cwd = root.join("work");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(cwd.join("out")).unwrap();
        assert_eq!(
            resolve_export_path("notes.txt", &cwd, Some(&home)).unwrap(),
            cwd.join("notes.txt")
        );
        assert_eq!(
            resolve_export_path(" ~/notes.txt ", &cwd, Some(&home)).unwrap(),
            home.join("notes.txt")
        );
        assert_eq!(
            resolve_export_path("out/log.txt", &cwd, Some(&home)).unwrap(),
            cwd.join("out/log.txt")
        );
        assert_eq!(
            resolve_export_path("/tmp/abs.txt", &cwd, Some(&home)).unwrap(),
            PathBuf::from("/tmp/abs.txt")
        );
        assert!(resolve_export_path("  ", &cwd, Some(&home)).is_err());
        assert!(resolve_export_path("missing/notes.txt", &cwd, Some(&home)).is_err());
        assert!(resolve_export_path("out", &cwd, Some(&home)).is_err());
        assert!(resolve_export_path("~/notes.txt", &cwd, None).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unique_paths_avoid_existing_files_and_writes_refuse_overwrite() {
        let dir = temp_dir("write");
        let first = dir.join("hivefield-shell-20261223-115500Z.txt");
        assert_eq!(
            unique_path(&dir, "hivefield-shell-20261223-115500Z.txt"),
            first
        );
        write_new(&first, "first\n").unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "first\n");
        assert!(write_new(&first, "second\n").is_err());
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "first\n");
        let second = unique_path(&dir, "hivefield-shell-20261223-115500Z.txt");
        assert_eq!(second, dir.join("hivefield-shell-20261223-115500Z-2.txt"));
        write_new(&second, "second\n").unwrap();
        assert_eq!(
            unique_path(&dir, "hivefield-shell-20261223-115500Z.txt"),
            dir.join("hivefield-shell-20261223-115500Z-3.txt")
        );
        assert_eq!(unique_path(&dir, "plain"), dir.join("plain"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
