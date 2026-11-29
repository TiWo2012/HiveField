use std::path::{Path, PathBuf};

use super::window_cwd;
/// One entry in the right sidebar's file explorer.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileEntry {
    /// File or directory name (no path).
    name: String,
    /// Absolute path, suitable for `file_list` / `file_read`.
    path: String,
    is_dir: bool,
    is_symlink: bool,
    /// Dotfile / dot-directory.
    hidden: bool,
}

/// Resolve `requested` (or the workspace root) to a canonical directory inside
/// `root`. Refuses paths outside the launch directory, matching the scoping of
/// `file_read` / `file_write`.
pub(crate) fn resolve_scoped_dir(root: &Path, requested: Option<&str>) -> Result<PathBuf, String> {
    let root = root
        .canonicalize()
        .map_err(|e| format!("failed to resolve workspace root {}: {e}", root.display()))?;
    let raw = requested.map(str::trim).filter(|p| !p.is_empty());
    let dir = match raw {
        Some(path) => std::path::Path::new(path)
            .canonicalize()
            .map_err(|e| format!("failed to resolve directory {path}: {e}"))?,
        None => root.clone(),
    };
    if !dir.starts_with(&root) {
        return Err(format!(
            "refusing file access outside the workspace: {} is outside {}",
            dir.display(),
            root.display()
        ));
    }
    if !dir.is_dir() {
        return Err(format!("not a directory: {}", dir.display()));
    }
    Ok(dir)
}

/// IPC command: list the immediate children of a directory inside the
/// invoking window's launch directory (`path` omitted = the workspace root).
/// Directories come first, then files, case-insensitively. Symlinks are
/// reported but never followed while listing.
#[tauri::command]
pub(crate) fn file_list(
    window: tauri::WebviewWindow,
    path: Option<String>,
) -> Result<Vec<FileEntry>, String> {
    let root = window_cwd(&window).map(PathBuf::from)?;
    let dir = resolve_scoped_dir(&root, path.as_deref())?;
    let read = std::fs::read_dir(&dir)
        .map_err(|e| format!("failed to read directory {}: {e}", dir.display()))?;
    let mut entries = Vec::new();
    for entry in read.flatten().take(5000) {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        entries.push(FileEntry {
            hidden: name.starts_with('.'),
            path: entry.path().to_string_lossy().into_owned(),
            is_dir: file_type.is_dir(),
            is_symlink: file_type.is_symlink(),
            name,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

/// Resolve `requested` to a path that is guaranteed to stay inside `root`.
///
/// The webview is trusted today, but `file_read` / `file_write` are the two
/// commands a future XSS or compromised-webview bug would weaponize, so they
/// refuse arbitrary paths. `root` is the invoking window's launch directory.
///
/// The parent directory is canonicalized first (following symlinked parents)
/// and the file name is appended, so a not-yet-created file (a write creating
/// `todo.txt`) can still be scoped. When the target itself exists it is
/// canonicalized too, so a final symlink pointing outside the workspace is
/// rejected instead of followed. Relative paths and paths naming no file are
/// rejected outright.
pub(crate) fn resolve_scoped_path(root: &Path, requested: &str) -> Result<PathBuf, String> {
    let requested = Path::new(requested);
    if requested.as_os_str().is_empty() {
        return Err("refusing file access: empty path".to_string());
    }
    if !requested.is_absolute() {
        return Err(format!(
            "refusing file access outside the workspace: {} is not an absolute path",
            requested.display()
        ));
    }
    let root = root
        .canonicalize()
        .map_err(|e| format!("failed to resolve workspace root {}: {e}", root.display()))?;
    let Some(file_name) = requested.file_name() else {
        return Err(format!(
            "refusing file access: {} does not name a file",
            requested.display()
        ));
    };
    let Some(parent) = requested.parent() else {
        return Err(format!(
            "refusing file access: {} has no parent directory",
            requested.display()
        ));
    };
    let parent = parent.canonicalize().map_err(|e| {
        format!(
            "failed to resolve parent directory of {}: {e}",
            requested.display()
        )
    })?;
    let candidate = parent.join(file_name);
    // A missing target is allowed (a write may create it); its parent is
    // already canonicalized, so the candidate is as scoped as the directory.
    let resolved = candidate.canonicalize().unwrap_or(candidate);
    if !resolved.starts_with(&root) {
        return Err(format!(
            "refusing file access outside the workspace: {} is outside {}",
            resolved.display(),
            root.display()
        ));
    }
    Ok(resolved)
}

/// IPC command: read the entire contents of a file at `path` as a UTF-8
/// string. Used by the todo.txt renderer and other custom panels that need
/// direct file access without spawning a shell. `path` must resolve inside the
/// invoking window's launch directory (see [`resolve_scoped_path`]).
#[tauri::command]
pub(crate) fn file_read(window: tauri::WebviewWindow, path: String) -> Result<String, String> {
    let root = window_cwd(&window).map(PathBuf::from)?;
    let resolved = resolve_scoped_path(&root, &path)?;
    std::fs::read_to_string(&resolved)
        .map_err(|e| format!("failed to read {}: {e}", resolved.display()))
}

/// IPC command: write `content` into the file at `path`, overwriting it.
/// Creates the file if it does not exist; parent directories must exist.
/// `path` must resolve inside the invoking window's launch directory (see
/// [`resolve_scoped_path`]).
#[tauri::command]
pub(crate) fn file_write(
    window: tauri::WebviewWindow,
    path: String,
    content: String,
) -> Result<(), String> {
    let root = window_cwd(&window).map(PathBuf::from)?;
    let resolved = resolve_scoped_path(&root, &path)?;
    std::fs::write(&resolved, &content)
        .map_err(|e| format!("failed to write {}: {e}", resolved.display()))
}
