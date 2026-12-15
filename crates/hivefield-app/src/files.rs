//! Directory listing and path quoting for the file explorer panel.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
}

/// List a directory: directories first, then files, each alphabetically
/// (case-insensitive). Hidden entries are included; `.`/`..` are not.
pub fn list_dir(dir: &Path) -> std::io::Result<Vec<FileEntry>> {
    let mut entries = Vec::new();
    for item in std::fs::read_dir(dir)? {
        let Ok(item) = item else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        if name == "." || name == ".." {
            continue;
        }
        let path = item.path();
        let meta = std::fs::metadata(&path);
        let is_symlink = item.file_type().map(|t| t.is_symlink()).unwrap_or(false);
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        entries.push(FileEntry { name, path, is_dir, is_symlink });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

/// Parent directory for navigation (never above the filesystem root).
pub fn parent_dir(dir: &Path) -> Option<PathBuf> {
    dir.parent().filter(|p| *p != dir).map(|p| p.to_path_buf())
}

/// Quote a path for insertion into a shell command line when it contains
/// characters the shell would split or interpret; leave plain paths alone.
pub fn shell_quote(path: &str) -> String {
    let safe = !path.is_empty()
        && path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | '@' | '%' | ':' | ',' | '=' | '~'));
    if safe {
        path.to_string()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

/// `~/…` style shortening for display when the path is inside `$HOME`.
pub fn display_path(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home {
        if let Ok(rest) = path.strip_prefix(home) {
            if rest.as_os_str().is_empty() {
                return "~".to_string();
            }
            return format!("~/{}", rest.display());
        }
    }
    path.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hivefield-files-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lists_dirs_first_then_files_alphabetically_including_hidden() {
        let dir = temp_dir("list");
        std::fs::create_dir_all(dir.join("zeta")).unwrap();
        std::fs::create_dir_all(dir.join("Alpha")).unwrap();
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        std::fs::write(dir.join("A.txt"), "a").unwrap();
        std::fs::write(dir.join(".hidden"), "h").unwrap();
        let entries = list_dir(&dir).unwrap();
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "zeta", ".hidden", "A.txt", "b.txt"]);
        assert!(entries[0].is_dir && entries[1].is_dir);
        assert!(entries.iter().skip(2).all(|e| !e.is_dir));
        assert_eq!(entries[3].path, dir.join("A.txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_dir_reports_errors_for_missing_or_non_directory() {
        let dir = temp_dir("errors");
        assert!(list_dir(&dir.join("nope")).is_err());
        std::fs::write(dir.join("file"), "x").unwrap();
        assert!(list_dir(&dir.join("file")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_to_directories_are_listed_as_directories_and_marked() {
        let dir = temp_dir("symlink");
        std::fs::create_dir_all(dir.join("real")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();
        std::os::unix::fs::symlink(dir.join("missing"), dir.join("broken")).unwrap();
        let entries = list_dir(&dir).unwrap();
        let link = entries.iter().find(|e| e.name == "link").unwrap();
        assert!(link.is_symlink && link.is_dir, "{link:?}");
        let broken = entries.iter().find(|e| e.name == "broken").unwrap();
        assert!(broken.is_symlink && !broken.is_dir, "{broken:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parent_dir_stops_at_root() {
        assert_eq!(parent_dir(Path::new("/a/b")), Some(PathBuf::from("/a")));
        assert_eq!(parent_dir(Path::new("/")), None);
        assert_eq!(parent_dir(Path::new("/a")), Some(PathBuf::from("/")));
    }

    #[test]
    fn shell_quote_leaves_plain_paths_and_quotes_special_ones() {
        assert_eq!(shell_quote("src/main.rs"), "src/main.rs");
        assert_eq!(shell_quote("/tmp/a-b_c+d@e%f:g,h=i~j"), "/tmp/a-b_c+d@e%f:g,h=i~j");
        assert_eq!(shell_quote("my file.txt"), "'my file.txt'");
        assert_eq!(shell_quote("it's.txt"), "'it'\\''s.txt'");
        assert_eq!(shell_quote("a$b;c"), "'a$b;c'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("tab\there"), "'tab\there'");
    }

    #[test]
    fn display_path_shortens_home() {
        let home = Path::new("/home/alice");
        assert_eq!(display_path(Path::new("/home/alice/projects/x"), Some(home)), "~/projects/x");
        assert_eq!(display_path(Path::new("/home/alice"), Some(home)), "~");
        assert_eq!(display_path(Path::new("/home/alice2/x"), Some(home)), "/home/alice2/x");
        assert_eq!(display_path(Path::new("/opt/x"), None), "/opt/x");
    }
}
