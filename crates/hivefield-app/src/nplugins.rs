//! Native plugin command host.
//!
//! The Tauri app's plugin host (`src-tauri/src/plugins.rs` + `docs/PLUGINS.md`)
//! runs JavaScript modules in the webview. The native Vulkan app has no
//! webview, so this module defines a small, documented, *declarative* plugin
//! manifest instead: shell-command templates offered as command-palette
//! entries. See `docs/NATIVE_PLUGINS.md`.
//!
//! Plugins live in `<config>/dev.hivefield.terminal/plugins/<plugin-dir>/plugin.json`:
//!
//! ```json
//! {
//!   "id": "hello",                 // optional; defaults to the directory name
//!   "name": "Hello hiveField",     // required
//!   "version": "1.0.0",            // optional
//!   "description": "Example",      // optional
//!   "enabled": true,               // optional, default true
//!   "commands": [
//!     { "id": "greet", "title": "Greet", "description": "Say hi",
//!       "command": "echo hello {selection} in {cwd}" }
//!   ]
//! }
//! ```
//!
//! `{cwd}` expands to the active pane's working directory and `{selection}`
//! to the active pane's selected text; both are shell-quoted with
//! `files::shell_quote`. Selecting a palette entry writes the expanded command
//! to the active pane's PTY with a trailing carriage return, so it runs
//! immediately. Invalid plugins/commands are skipped (and logged) rather than
//! failing startup; duplicate plugin or command ids keep the first entry and
//! the final list is sorted by `(plugin id, command id)`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::files;

/// Directory (inside the app config dir) holding plugin directories.
pub const PLUGINS_DIR: &str = "plugins";
/// Manifest file name inside each plugin directory.
pub const MANIFEST_FILE: &str = "plugin.json";

/// One runnable plugin command, flattened for the palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginCommand {
    pub plugin_id: String,
    pub plugin_name: String,
    pub plugin_version: String,
    pub id: String,
    pub title: String,
    pub description: String,
    /// Shell command template with optional `{cwd}` / `{selection}` placeholders.
    pub command: String,
}

impl PluginCommand {
    /// Palette label: `Plugin: <plugin name>: <title>`.
    pub fn palette_label(&self) -> String {
        format!("Plugin: {}: {}", self.plugin_name, self.title)
    }

    /// Palette filter: every whitespace-separated query term must appear
    /// (case-insensitively) in `plugin <id> <name> <title>`.
    pub fn matches(&self, query: &str) -> bool {
        let hay = format!(
            "plugin {} {} {}",
            self.plugin_id, self.plugin_name, self.title
        )
        .to_lowercase();
        query
            .split_whitespace()
            .all(|term| hay.contains(&term.to_lowercase()))
    }
}

fn valid_plugin_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Parse one plugin manifest. Returns `None` when the plugin itself should be
/// skipped (malformed JSON, missing name, disabled, invalid id); invalid
/// commands inside a valid plugin are skipped individually, duplicate command
/// ids keep the first definition.
pub fn parse_manifest(dir_name: &str, json: &str) -> Option<Vec<PluginCommand>> {
    let value: Value = serde_json::from_str(json).ok()?;
    let object = value.as_object()?;
    if object.get("enabled").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(dir_name);
    if !valid_plugin_id(id) {
        return None;
    }
    let version = object
        .get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("0.0.0")
        .to_string();
    let mut seen_ids = HashSet::new();
    let mut commands = Vec::new();
    let Some(list) = object.get("commands").and_then(Value::as_array) else {
        return Some(commands);
    };
    for entry in list {
        let Some(cmd) = entry.as_object() else {
            continue;
        };
        let Some(cmd_id) = cmd
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(title) = cmd
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        // A command template must be a non-empty string; an empty template
        // would just send a bare newline to the shell.
        let Some(command) = cmd
            .get("command")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        if !seen_ids.insert(cmd_id.to_string()) {
            continue;
        }
        let description = cmd
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        commands.push(PluginCommand {
            plugin_id: id.to_string(),
            plugin_name: name.to_string(),
            plugin_version: version.clone(),
            id: cmd_id.to_string(),
            title: title.to_string(),
            description,
            command: command.to_string(),
        });
    }
    Some(commands)
}

/// Scan `<config_dir>/plugins/*/plugin.json` and return the valid plugin
/// commands, sorted deterministically by `(plugin id, command id)`. A missing
/// or unreadable plugins directory yields an empty list. Duplicate plugin ids
/// keep the first directory in case-insensitive folder-name order.
pub fn discover_plugins(plugins_root: &Path) -> Vec<PluginCommand> {
    let Ok(read) = std::fs::read_dir(plugins_root) else {
        return Vec::new();
    };
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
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
        dirs.push((name, path));
    }
    dirs.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });

    let mut seen_plugins = HashSet::new();
    let mut out = Vec::new();
    for (dir_name, dir) in dirs {
        let manifest_path = dir.join(MANIFEST_FILE);
        let text = match std::fs::read_to_string(&manifest_path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                log::warn!(
                    "skipping plugin at {}: cannot read {MANIFEST_FILE}: {e}",
                    dir.display()
                );
                continue;
            }
        };
        let Some(commands) = parse_manifest(&dir_name, &text) else {
            log::warn!(
                "skipping plugin at {}: invalid or disabled manifest",
                dir.display()
            );
            continue;
        };
        let plugin_id = commands
            .first()
            .map(|c| c.plugin_id.clone())
            .unwrap_or_else(|| dir_name.clone());
        // `parse_manifest` defaults the id to the directory name; recover the
        // manifest id for plugins with zero commands to dedupe consistently.
        let effective_id = commands
            .first()
            .map(|c| c.plugin_id.clone())
            .or_else(|| {
                serde_json::from_str::<Value>(&text).ok().and_then(|v| {
                    v.get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
            })
            .unwrap_or(plugin_id);
        if !seen_plugins.insert(effective_id) {
            log::warn!("skipping plugin at {}: duplicate plugin id", dir.display());
            continue;
        }
        out.extend(commands);
    }
    out.sort_by(|a, b| {
        a.plugin_id
            .to_lowercase()
            .cmp(&b.plugin_id.to_lowercase())
            .then_with(|| a.plugin_id.cmp(&b.plugin_id))
            .then_with(|| a.id.to_lowercase().cmp(&b.id.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

/// Load plugin commands from a config directory (None -> empty list).
pub fn load_plugins(config_dir: Option<&Path>) -> Vec<PluginCommand> {
    let Some(dir) = config_dir else {
        return Vec::new();
    };
    discover_plugins(&dir.join(PLUGINS_DIR))
}

/// Substitute `{cwd}` and `{selection}` in a command template.
///
/// Both replacements are shell-quoted with `files::shell_quote`. A missing
/// working directory becomes `.`; an absent or empty selection becomes the
/// empty string (the template should quote it itself if an empty argument is
/// needed). The result is a command line ready to send to the shell.
pub fn substitute(template: &str, cwd: Option<&Path>, selection: Option<&str>) -> String {
    let cwd_text = cwd
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ".".to_string());
    let cwd_sub = files::shell_quote(&cwd_text);
    let selection_sub = match selection {
        Some(text) if !text.is_empty() => files::shell_quote(text),
        _ => String::new(),
    };
    template
        .replace("{cwd}", &cwd_sub)
        .replace("{selection}", &selection_sub)
}

/// Expand a plugin command for execution: placeholders substituted and a
/// trailing `\r` appended (unless the template already ends with `\r`/`\n`)
/// so writing it to the PTY submits the line.
pub fn expand_command(cmd: &PluginCommand, cwd: Option<&Path>, selection: Option<&str>) -> String {
    let mut out = substitute(&cmd.command, cwd, selection);
    if !out.ends_with(['\r', '\n']) {
        out.push('\r');
    }
    out
}

/// Summary of one plugin directory manifest, including disabled/broken
/// manifests so the settings editor can list and fix them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginManifestSummary {
    pub dir: String,
    pub path: PathBuf,
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub enabled: bool,
    pub command_count: usize,
    pub error: Option<String>,
    pub json: String,
}

/// Validate the plugin folder name used when creating/editing a manifest.
pub fn valid_plugin_dir(dir: &str) -> bool {
    let dir = dir.trim();
    if dir.is_empty() || dir == "." || dir == ".." || dir.starts_with('.') {
        return false;
    }
    valid_plugin_id(dir)
}

/// Validate a plugin manifest for editor saves. Unlike [`parse_manifest`],
/// disabled manifests are still valid (they are simply not loaded), and the
/// error message points at the first problem so the form can show it.
pub fn validate_manifest_json(json: &str) -> Result<(), String> {
    let value: Value = serde_json::from_str(json).map_err(|e| format!("invalid JSON: {e}"))?;
    let Some(object) = value.as_object() else {
        return Err("manifest must be a JSON object".into());
    };
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if name.is_empty() {
        return Err("plugin needs a non-empty \"name\"".into());
    }
    if let Some(id) = object.get("id") {
        let Some(id) = id.as_str() else {
            return Err("\"id\" must be a string".into());
        };
        let id = id.trim();
        if !id.is_empty() && !valid_plugin_id(id) {
            return Err(format!("invalid plugin id {id:?}"));
        }
    }
    if let Some(commands) = object.get("commands") {
        let Some(list) = commands.as_array() else {
            return Err("\"commands\" must be an array".into());
        };
        for (i, entry) in list.iter().enumerate() {
            let Some(cmd) = entry.as_object() else {
                return Err(format!("command {} must be an object", i + 1));
            };
            let ok_id = cmd
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|s| !s.is_empty());
            let ok_title = cmd
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|s| !s.is_empty());
            let ok_command = cmd
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if !ok_id || !ok_title || !ok_command {
                return Err(format!(
                    "command {} needs non-empty \"id\", \"title\" and \"command\"",
                    i + 1
                ));
            }
        }
    }
    Ok(())
}

/// Read every plugin manifest directory under `plugins_root`, sorted by
/// folder name. Missing directory yields an empty list.
pub fn list_plugin_manifests(plugins_root: &Path) -> Vec<PluginManifestSummary> {
    let Ok(read) = std::fs::read_dir(plugins_root) else {
        return Vec::new();
    };
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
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
        dirs.push((name, path));
    }
    dirs.sort_by(|a, b| {
        a.0.to_lowercase()
            .cmp(&b.0.to_lowercase())
            .then_with(|| a.0.cmp(&b.0))
    });
    let mut out = Vec::new();
    for (dir, path) in dirs {
        let manifest_path = path.join(MANIFEST_FILE);
        let json = match std::fs::read_to_string(&manifest_path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                out.push(PluginManifestSummary {
                    dir: dir.clone(),
                    path: manifest_path,
                    id: dir.clone(),
                    name: dir,
                    version: String::new(),
                    description: String::new(),
                    enabled: true,
                    command_count: 0,
                    error: Some(format!("cannot read {MANIFEST_FILE}: {e}")),
                    json: String::new(),
                });
                continue;
            }
        };
        let value: Value = serde_json::from_str(&json).unwrap_or(Value::Null);
        let object = value.as_object();
        let string = |key: &str| {
            object
                .and_then(|o| o.get(key))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let id = string("id").unwrap_or_else(|| dir.clone());
        let name = string("name").unwrap_or_else(|| dir.clone());
        let version = string("version").unwrap_or_else(|| "0.0.0".into());
        let description = string("description").unwrap_or_default();
        let enabled = object
            .and_then(|o| o.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let command_count = object
            .and_then(|o| o.get("commands"))
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        let error = validate_manifest_json(&json).err();
        out.push(PluginManifestSummary {
            dir,
            path: manifest_path,
            id,
            name,
            version,
            description,
            enabled,
            command_count,
            error,
            json,
        });
    }
    out
}

/// Write (create or overwrite) `<plugins_root>/<dir>/plugin.json`, formatted
/// as pretty JSON after validation.
pub fn write_plugin_manifest(plugins_root: &Path, dir: &str, json: &str) -> Result<(), String> {
    let dir = dir.trim();
    if !valid_plugin_dir(dir) {
        return Err(format!("invalid plugin folder name {dir:?}"));
    }
    validate_manifest_json(json)?;
    let value: Value = serde_json::from_str(json).map_err(|e| format!("invalid JSON: {e}"))?;
    let pretty = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    let plugin_dir = plugins_root.join(dir);
    std::fs::create_dir_all(&plugin_dir)
        .map_err(|e| format!("could not create {}: {e}", plugin_dir.display()))?;
    let path = plugin_dir.join(MANIFEST_FILE);
    let tmp = plugin_dir.join("plugin.json.tmp");
    std::fs::write(&tmp, format!("{pretty}\n"))
        .map_err(|e| format!("could not write manifest: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("could not save manifest: {e}"))?;
    Ok(())
}

/// Delete a plugin directory (manifest and any files inside it).
pub fn remove_plugin_manifest(plugins_root: &Path, dir: &str) -> Result<(), String> {
    let dir = dir.trim();
    if !valid_plugin_dir(dir) {
        return Err(format!("invalid plugin folder name {dir:?}"));
    }
    let path = plugins_root.join(dir);
    if !path.is_dir() {
        return Err(format!("plugin folder {dir:?} does not exist"));
    }
    std::fs::remove_dir_all(&path).map_err(|e| format!("could not remove {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "hivefield-nplugins-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_plugin(root: &Path, dir: &str, json: &str) {
        let p = root.join(dir);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join(MANIFEST_FILE), json).unwrap();
    }

    #[test]
    fn parses_manifest_tolerates_extra_fields_and_skips_bad_commands() {
        let json = r#"{
            "id": "hello",
            "name": "Hello hiveField",
            "version": "1.2.3",
            "description": "x",
            "extra": { "anything": [1, 2, 3] },
            "commands": [
                { "id": "greet", "title": "Greet", "description": "Say hi", "command": "echo hi", "icon": "x" },
                { "id": "greet", "title": "Duplicate id", "command": "echo dup" },
                { "id": "", "title": "No id", "command": "echo x" },
                { "id": "notitle", "command": "echo x" },
                { "id": "nocmd", "title": "No command" },
                { "id": "blankcmd", "title": "Blank", "command": "   " },
                { "id": "ok", "title": "Second", "command": "ls {cwd}" },
                "not an object"
            ]
        }"#;
        let cmds = parse_manifest("folder", json).expect("valid plugin");
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].plugin_id, "hello");
        assert_eq!(cmds[0].plugin_name, "Hello hiveField");
        assert_eq!(cmds[0].plugin_version, "1.2.3");
        assert_eq!(cmds[0].id, "greet");
        assert_eq!(cmds[0].title, "Greet");
        assert_eq!(cmds[0].description, "Say hi");
        assert_eq!(cmds[0].command, "echo hi");
        assert_eq!(cmds[1].id, "ok");
        assert_eq!(cmds[1].description, "");
        // Missing optional fields: id defaults to the folder, version to 0.0.0.
        let cmds = parse_manifest(
            "my-plugin",
            r#"{"name":"Mine","commands":[{"id":"a","title":"A","command":"true"}]}"#,
        )
        .unwrap();
        assert_eq!(cmds[0].plugin_id, "my-plugin");
        assert_eq!(cmds[0].plugin_version, "0.0.0");
        // No commands key is valid, just empty.
        assert_eq!(
            parse_manifest("empty", r#"{"name":"Empty"}"#).unwrap(),
            vec![]
        );
        // Invalid manifests are skipped rather than panicking.
        assert!(parse_manifest("x", "not json").is_none());
        assert!(parse_manifest("x", "[]").is_none());
        assert!(parse_manifest("x", r#"{"name":""}"#).is_none());
        assert!(parse_manifest("x", r#"{"id":"-bad","name":"Bad"}"#).is_none());
        assert!(parse_manifest("x", r#"{"id":"a/b","name":"Bad"}"#).is_none());
        assert!(parse_manifest("x", r#"{"id":"ok","name":"Off","enabled":false}"#).is_none());
        assert!(parse_manifest("x", r#"{"id":"ok","name":"On","enabled":true}"#).is_some());
    }

    #[test]
    fn discovery_skips_invalid_disabled_nested_and_duplicate_plugins() {
        let config = temp_dir("discover");
        let root = config.join(PLUGINS_DIR);
        write_plugin(
            &root,
            "zeta",
            r#"{"id":"zeta","name":"Zeta","commands":[{"id":"b","title":"B","command":"echo b"}]}"#,
        );
        write_plugin(
            &root,
            "alpha",
            r#"{"id":"alpha","name":"Alpha","commands":[{"id":"z","title":"Z","command":"echo z"},{"id":"a","title":"A","command":"echo a"}]}"#,
        );
        write_plugin(
            &root,
            "beta",
            r#"{"id":"alpha","name":"Duplicate id","commands":[{"id":"x","title":"X","command":"echo dup"}]}"#,
        );
        write_plugin(&root, "broken", "{ not json");
        write_plugin(
            &root,
            "disabled",
            r#"{"id":"off","name":"Off","enabled":false,"commands":[{"id":"x","title":"X","command":"echo x"}]}"#,
        );
        std::fs::create_dir_all(root.join("missing-manifest")).unwrap();
        write_plugin(
            &root.join("nested"),
            "inner",
            r#"{"id":"inner","name":"Inner","commands":[{"id":"x","title":"X","command":"echo inner"}]}"#,
        );
        std::fs::write(root.join("stray.txt"), "not a dir").unwrap();
        // A plugin with no commands still reserves its id for dedupe.
        write_plugin(
            &root,
            "empty",
            r#"{"id":"gamma","name":"Gamma","commands":[]}"#,
        );
        write_plugin(
            &root,
            "gamma2",
            r#"{"id":"gamma","name":"Gamma dup","commands":[{"id":"x","title":"X","command":"echo gamma"}]}"#,
        );

        let found = load_plugins(Some(&config));
        let keys: Vec<(&str, &str)> = found
            .iter()
            .map(|c| (c.plugin_id.as_str(), c.id.as_str()))
            .collect();
        assert_eq!(keys, vec![("alpha", "a"), ("alpha", "z"), ("zeta", "b")]);
        // Deterministic regardless of creation order: repeat after rewriting in
        // a different order and compare.
        let dir = temp_dir("order");
        let root2 = dir.join(PLUGINS_DIR);
        write_plugin(
            &root2,
            "c",
            r#"{"id":"c","name":"C","commands":[{"id":"b","title":"B","command":"echo b"},{"id":"a","title":"A","command":"echo a"}]}"#,
        );
        write_plugin(
            &root2,
            "a",
            r#"{"id":"a","name":"A","commands":[{"id":"z","title":"Z","command":"echo z"}]}"#,
        );
        write_plugin(
            &root2,
            "b",
            r#"{"id":"b","name":"B","commands":[{"id":"a","title":"A","command":"echo a"}]}"#,
        );
        let f1: Vec<_> = load_plugins(Some(&dir))
            .iter()
            .map(|c| format!("{}:{}", c.plugin_id, c.id))
            .collect();
        assert_eq!(f1, vec!["a:z", "b:a", "c:a", "c:b"]);
        let _ = std::fs::remove_dir_all(&config);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_or_empty_plugin_dir_yields_no_commands() {
        let dir = temp_dir("empty");
        assert!(load_plugins(None).is_empty());
        assert!(load_plugins(Some(&dir)).is_empty());
        std::fs::create_dir_all(dir.join(PLUGINS_DIR)).unwrap();
        assert!(load_plugins(Some(&dir)).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn substitution_quotes_cwd_and_selection() {
        let cwd = Path::new("/tmp/my project");
        assert_eq!(
            substitute("cd {cwd}", Some(cwd), None),
            "cd '/tmp/my project'"
        );
        assert_eq!(
            substitute("echo {cwd}", Some(Path::new("/tmp/plain")), None),
            "echo /tmp/plain"
        );
        assert_eq!(
            substitute("echo {selection}", None, Some("it's a test")),
            "echo 'it'\\''s a test'"
        );
        assert_eq!(
            substitute("echo {selection}", None, Some("plain")),
            "echo plain"
        );
        assert_eq!(substitute("echo [{selection}]", None, None), "echo []");
        assert_eq!(substitute("echo [{selection}]", None, Some("")), "echo []");
        assert_eq!(substitute("echo {cwd}", None, None), "echo .");
        // Multiple placeholders and literal braces survive.
        assert_eq!(
            substitute(
                "grep {selection} {cwd}/{selection} $$",
                Some(Path::new("/a b")),
                Some("x y")
            ),
            "grep 'x y' '/a b'/'x y' $$"
        );
    }

    #[test]
    fn expanded_command_appends_carriage_return_once() {
        let cmd = PluginCommand {
            plugin_id: "p".into(),
            plugin_name: "P".into(),
            plugin_version: "0".into(),
            id: "c".into(),
            title: "C".into(),
            description: String::new(),
            command: "echo hi {selection}".into(),
        };
        assert_eq!(expand_command(&cmd, None, Some("a b")), "echo hi 'a b'\r");
        let mut with_cr = cmd.clone();
        with_cr.command = "echo hi\r".into();
        assert_eq!(expand_command(&with_cr, None, None), "echo hi\r");
        let mut with_nl = cmd.clone();
        with_nl.command = "echo hi\n".into();
        assert_eq!(expand_command(&with_nl, None, None), "echo hi\n");
    }

    #[test]
    fn labels_and_query_matching() {
        let cmd = PluginCommand {
            plugin_id: "hello".into(),
            plugin_name: "Hello hiveField".into(),
            plugin_version: "1.0.0".into(),
            id: "greet".into(),
            title: "Greet user".into(),
            description: String::new(),
            command: "echo hi".into(),
        };
        assert_eq!(cmd.palette_label(), "Plugin: Hello hiveField: Greet user");
        assert!(cmd.matches(""));
        assert!(cmd.matches("plugin"));
        assert!(cmd.matches("plugin hello"));
        assert!(cmd.matches("PLUGIN hello greet"));
        assert!(cmd.matches("hivefield user"));
        assert!(!cmd.matches("plugin world"));
        assert!(!cmd.matches("hello world"));
    }

    #[cfg(unix)]
    #[test]
    fn expanded_command_runs_through_the_session_write_path() {
        use crate::session::{spawn_session, SpawnOptions, UserEvent};
        use std::time::{Duration, Instant};

        let dir = temp_dir("pty");
        // A directory with a space exercises {cwd} quoting end-to-end.
        let cwd = dir.join("work dir");
        std::fs::create_dir_all(&cwd).unwrap();
        let cmd = PluginCommand {
            plugin_id: "p".into(),
            plugin_name: "P".into(),
            plugin_version: "0".into(),
            id: "show".into(),
            title: "Show".into(),
            description: String::new(),
            command: "printf 'PLUGIN:%s|%s\\n' {cwd} {selection}".into(),
        };
        let expanded = expand_command(&cmd, Some(&cwd), Some("a b"));
        let (tx, rx) = std::sync::mpsc::channel();
        let mut opts = SpawnOptions::default_shell(120, 24, Some(cwd.clone()));
        opts.program = "/bin/sh".into();
        opts.args = vec![
            "-c".into(),
            "read line; eval \"$line\"; printf 'PLUGIN-DONE\\n'".into(),
        ];
        let mut session = spawn_session(42, &opts, tx).expect("spawn");
        session.write(expanded.as_bytes());
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut out = Vec::new();
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(UserEvent::Output { pane: 42 }) => {
                    out.extend_from_slice(&session.take_output());
                    session.ack_output();
                }
                Ok(UserEvent::Exit { pane: 42, .. }) => {
                    out.extend_from_slice(&session.take_output());
                    break;
                }
                _ => {}
            }
            if String::from_utf8_lossy(&out).contains("PLUGIN-DONE") {
                break;
            }
        }
        let text = String::from_utf8_lossy(&out);
        let expected = format!("PLUGIN:{}|a b", cwd.display());
        assert!(
            text.contains(&expected),
            "output: {text:?} (expanded: {expanded:?})"
        );
        session.kill();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn manifest_editor_validates_writes_lists_and_removes() {
        let config = temp_dir("editor");
        let root = config.join(PLUGINS_DIR);
        // Valid manifest (including disabled) can be written and listed.
        let json = r#"{
            "id": "hello", "name": "Hello", "version": "1.0.0",
            "description": "Greeting", "enabled": false,
            "commands": [{"id": "greet", "title": "Greet", "command": "echo hi"}]
        }"#;
        write_plugin_manifest(&root, "hello", json).unwrap();
        assert!(
            load_plugins(Some(&config)).is_empty(),
            "disabled plugin not loaded"
        );
        let listed = list_plugin_manifests(&root);
        assert_eq!(listed.len(), 1);
        let entry = &listed[0];
        assert_eq!(
            (entry.dir.as_str(), entry.id.as_str(), entry.name.as_str()),
            ("hello", "hello", "Hello")
        );
        assert_eq!(entry.version, "1.0.0");
        assert_eq!(entry.description, "Greeting");
        assert!(!entry.enabled);
        assert_eq!(entry.command_count, 1);
        assert!(entry.error.is_none());
        // Broken / invalid manifests are listed with an error rather than hidden.
        let broken_dir = root.join("broken");
        std::fs::create_dir_all(&broken_dir).unwrap();
        std::fs::write(broken_dir.join(MANIFEST_FILE), "{ not json").unwrap();
        let listed = list_plugin_manifests(&root);
        assert_eq!(listed.len(), 2);
        assert!(listed
            .iter()
            .any(|e| e.dir == "broken" && e.error.is_some()));
        // Validation catches common mistakes; folder names are checked too.
        assert!(validate_manifest_json(json).is_ok());
        assert!(validate_manifest_json("not json").is_err());
        assert!(validate_manifest_json("[]").is_err());
        assert!(validate_manifest_json(r#"{"name": ""}"#).is_err());
        assert!(validate_manifest_json(r#"{"name": "X", "id": "-bad"}"#).is_err());
        assert!(validate_manifest_json(r#"{"name": "X", "commands": {}}"#).is_err());
        assert!(validate_manifest_json(r#"{"name": "X", "commands": [{"id": "a"}]}"#).is_err());
        assert!(write_plugin_manifest(&root, "../escape", json).is_err());
        assert!(write_plugin_manifest(&root, "bad/name", json).is_err());
        assert!(write_plugin_manifest(&root, "bad", r#"{"name":""}"#).is_err());
        assert!(!valid_plugin_dir("-bad"));
        assert!(valid_plugin_dir("my-plugin_1.0"));
        // Remove deletes the directory and its contents.
        remove_plugin_manifest(&root, "hello").unwrap();
        assert!(!root.join("hello").exists());
        assert!(remove_plugin_manifest(&root, "hello").is_err());
        assert!(remove_plugin_manifest(&root, "../x").is_err());
        let _ = std::fs::remove_dir_all(&config);
    }
}
