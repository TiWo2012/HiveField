//! Plug-in discovery and source loading.
//!
//! Plug-ins live in `<app_config_dir>/plugins/<name>/` and consist of a
//! `plugin.json` manifest plus an ES module entry point (default
//! `index.js`). The backend only discovers manifests and reads the entry
//! file — the frontend owns validation, activation and the runtime API.
//!
//! Everything here is deliberately path-scoped: a plug-in may only read files
//! that resolve inside its own directory, so a malformed manifest or a
//! compromised frontend request cannot turn `plugin_read` into arbitrary
//! file access.

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager};

/// Directory (inside the app config dir) that holds all plug-ins.
pub const PLUGINS_DIR: &str = "plugins";
/// Manifest file name inside each plug-in directory.
pub const MANIFEST_FILE: &str = "plugin.json";
/// Largest entry module we will hand to the frontend (1 MiB).
const MAX_PLUGIN_SOURCE_BYTES: u64 = 1024 * 1024;

/// One discovered plug-in directory, as sent to the frontend. `manifest` is
/// raw JSON (the frontend validates the shape) and `error` explains why a
/// directory could not be loaded at all.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PluginEntry {
    /// Absolute path to the plug-in directory (passed back to `plugin_read`).
    pub dir: String,
    /// Directory name; used as the fallback plug-in id.
    pub name: String,
    /// Parsed `plugin.json`, or `null` when it is missing/invalid.
    pub manifest: Option<Value>,
    /// Human-readable discovery error, when `manifest` is null.
    pub error: Option<String>,
}

/// Resolve `<app_config_dir>/plugins`, creating the directory if needed.
pub(crate) fn plugins_root(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("failed to resolve the app config directory: {e}"))?;
    let root = dir.join(PLUGINS_DIR);
    fs::create_dir_all(&root)
        .map_err(|e| format!("failed to create plug-in directory {}: {e}", root.display()))?;
    Ok(root)
}

/// Scan `root` for plug-in directories. Directories without a readable
/// manifest are still reported (with `error`) so the UI can explain what is
/// wrong instead of silently hiding them. Results are sorted by folder name.
pub(crate) fn scan_plugins(root: &Path) -> Vec<PluginEntry> {
    let mut entries = Vec::new();
    let Ok(read) = fs::read_dir(root) else {
        return entries;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let manifest_path = path.join(MANIFEST_FILE);
        let (manifest, error) = match fs::read_to_string(&manifest_path) {
            Ok(text) => match serde_json::from_str::<Value>(&text) {
                Ok(value) => (Some(value), None),
                Err(e) => (None, Some(format!("invalid {MANIFEST_FILE}: {e}"))),
            },
            Err(e) => (None, Some(format!("cannot read {MANIFEST_FILE}: {e}"))),
        };
        entries.push(PluginEntry {
            dir: path.to_string_lossy().into_owned(),
            name,
            manifest,
            error,
        });
    }
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    entries
}

/// Reject entry paths that could escape the plug-in directory: absolute
/// paths, `..`, `.`, and platform prefixes are all refused. Only JavaScript
/// module entry points are loadable.
fn checked_relative_file(file: &str) -> Result<&Path, String> {
    let path = Path::new(file);
    if path.as_os_str().is_empty() {
        return Err("plug-in entry file is empty".to_string());
    }
    if path.is_absolute() {
        return Err(format!("plug-in entry file must be relative: {file}"));
    }
    if !path
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(format!("plug-in entry file escapes its directory: {file}"));
    }
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default();
    if !matches!(extension, "js" | "mjs") {
        return Err(format!(
            "plug-in entry file must be a .js or .mjs module: {file}"
        ));
    }
    Ok(path)
}

/// Read a plug-in's entry module. `dir` must be a direct child of `root` and
/// `file` must resolve inside that directory, so neither argument can point
/// at arbitrary files on disk.
pub(crate) fn read_plugin_file(root: &Path, dir: &str, file: &str) -> Result<String, String> {
    let root = root
        .canonicalize()
        .map_err(|e| format!("failed to resolve plug-in root {}: {e}", root.display()))?;
    let dir_path = Path::new(dir);
    if !dir_path.is_absolute() {
        return Err(format!("plug-in directory must be absolute: {dir}"));
    }
    let dir = dir_path
        .canonicalize()
        .map_err(|e| format!("failed to resolve plug-in directory {dir}: {e}"))?;
    if dir.parent() != Some(root.as_path()) {
        return Err(format!(
            "refusing to read outside the plug-in directory: {}",
            dir.display()
        ));
    }

    let relative = checked_relative_file(file)?;
    let path = dir.join(relative);
    let canonical = path
        .canonicalize()
        .map_err(|e| format!("failed to resolve plug-in entry {}: {e}", path.display()))?;
    if !canonical.starts_with(&dir) {
        return Err(format!(
            "refusing to read outside the plug-in directory: {}",
            canonical.display()
        ));
    }
    let metadata = fs::metadata(&canonical)
        .map_err(|e| format!("failed to stat plug-in entry {}: {e}", canonical.display()))?;
    if !metadata.is_file() {
        return Err(format!("not a file: {}", canonical.display()));
    }
    if metadata.len() > MAX_PLUGIN_SOURCE_BYTES {
        return Err(format!(
            "plug-in entry is too large ({} bytes, maximum {MAX_PLUGIN_SOURCE_BYTES})",
            metadata.len()
        ));
    }
    fs::read_to_string(&canonical)
        .map_err(|e| format!("failed to read plug-in entry {}: {e}", canonical.display()))
}

/// IPC command: list every plug-in directory in the app config dir.
#[tauri::command]
pub(crate) fn plugins_list(app: AppHandle) -> Result<Vec<PluginEntry>, String> {
    let root = plugins_root(&app)?;
    let entries = scan_plugins(&root);
    log::debug!(
        "found {} plug-in director(ies) in {}",
        entries.len(),
        root.display()
    );
    Ok(entries)
}

/// IPC command: the absolute plug-ins directory (created on demand) so the UI
/// can tell users where to install plug-ins.
#[tauri::command]
pub(crate) fn plugins_dir(app: AppHandle) -> Result<String, String> {
    Ok(plugins_root(&app)?.to_string_lossy().into_owned())
}

/// IPC command: read a plug-in's entry module for activation in the webview.
#[tauri::command]
pub(crate) fn plugin_read(app: AppHandle, dir: String, file: String) -> Result<String, String> {
    let root = plugins_root(&app)?;
    read_plugin_file(&root, &dir, &file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write_plugin(root: &Path, name: &str, manifest: &str, source: &str) -> PathBuf {
        let dir = root.join(name);
        fs::create_dir_all(&dir).expect("create plug-in dir");
        fs::write(dir.join(MANIFEST_FILE), manifest).expect("write manifest");
        fs::write(dir.join("index.js"), source).expect("write entry");
        dir
    }

    #[test]
    fn scan_reads_manifests_and_reports_invalid_ones() {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path();
        write_plugin(
            root,
            "alpha",
            r#"{"id":"alpha"}"#,
            "export function activate(){}",
        );
        write_plugin(root, "broken", "not json", "");
        // A directory with no manifest at all is reported too.
        fs::create_dir_all(root.join("empty")).unwrap();

        let entries = scan_plugins(root);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "broken", "empty"]);

        let alpha = &entries[0];
        assert_eq!(alpha.manifest.as_ref().unwrap()["id"], json!("alpha"));
        assert!(alpha.error.is_none());
        assert!(alpha.dir.ends_with("alpha"));

        assert!(entries[1].manifest.is_none());
        assert!(entries[1]
            .error
            .as_deref()
            .unwrap()
            .contains("invalid plugin.json"));
        assert!(entries[2]
            .error
            .as_deref()
            .unwrap()
            .contains("cannot read plugin.json"));
    }

    #[test]
    fn read_plugin_file_returns_source_inside_directory() {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path();
        let dir = write_plugin(root, "alpha", "{}", "export const ok = true;\n");
        let source = read_plugin_file(root, dir.to_str().unwrap(), "index.js").unwrap();
        assert_eq!(source, "export const ok = true;\n");
    }

    #[test]
    fn read_plugin_file_allows_nested_modules() {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path();
        let dir = write_plugin(root, "alpha", "{}", "");
        fs::create_dir_all(dir.join("lib")).unwrap();
        fs::write(dir.join("lib/util.mjs"), "export const n = 1;").unwrap();
        assert_eq!(
            read_plugin_file(root, dir.to_str().unwrap(), "lib/util.mjs").unwrap(),
            "export const n = 1;"
        );
    }

    #[test]
    fn read_plugin_file_rejects_traversal() {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path();
        let dir = write_plugin(root, "alpha", "{}", "");
        for file in [
            "../secret.js",
            "/etc/passwd.js",
            "./index.js",
            "lib/../../x.js",
        ] {
            assert!(
                read_plugin_file(root, dir.to_str().unwrap(), file).is_err(),
                "{file} should be rejected"
            );
        }
    }

    #[test]
    fn read_plugin_file_rejects_other_directories() {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path();
        let alpha = write_plugin(root, "alpha", "{}", "");
        let beta = write_plugin(root, "beta", "{}", "");
        // A directory that is not a direct child of the plug-in root.
        assert!(read_plugin_file(root, temp.path().to_str().unwrap(), "index.js").is_err());
        // alpha's file cannot be read through beta's directory argument.
        assert!(read_plugin_file(root, beta.to_str().unwrap(), "../alpha/index.js").is_err());
        // Relative directory arguments are refused outright.
        assert!(read_plugin_file(root, "alpha", "index.js").is_err());
        // Sanity: the valid pair still works.
        assert!(read_plugin_file(root, alpha.to_str().unwrap(), "index.js").is_ok());
    }

    #[test]
    fn read_plugin_file_rejects_non_module_extensions() {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path();
        let dir = write_plugin(root, "alpha", "{}", "");
        fs::write(dir.join("notes.txt"), "nope").unwrap();
        assert!(read_plugin_file(root, dir.to_str().unwrap(), "notes.txt").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn read_plugin_file_rejects_symlinks_that_escape() {
        let temp = tempfile::tempdir().expect("temp dir");
        let root = temp.path();
        let dir = write_plugin(root, "alpha", "{}", "");
        let secret = temp.path().join("secret.js");
        fs::write(&secret, "export const leaked = true;").unwrap();
        std::os::unix::fs::symlink(&secret, dir.join("leak.js")).unwrap();
        assert!(read_plugin_file(root, dir.to_str().unwrap(), "leak.js").is_err());
    }
}
