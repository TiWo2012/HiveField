//! Prompt snippets: named text blocks stored in
//! `<config>/dev.hivefield.terminal/snippets.json` and offered in the
//! command palette.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub name: String,
    pub text: String,
}

pub fn snippets_path(config_dir: &Path) -> std::path::PathBuf {
    config_dir.join("snippets.json")
}

/// Parse a snippets file. Invalid JSON or entries without a name are
/// skipped rather than failing startup.
pub fn parse_snippets(json: &str) -> Vec<Snippet> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(array) = value.as_array() else {
        return Vec::new();
    };
    array
        .iter()
        .filter_map(|v| {
            let name = v.get("name")?.as_str()?.trim();
            let text = v.get("text")?.as_str()?;
            if name.is_empty() {
                return None;
            }
            Some(Snippet {
                name: name.to_string(),
                text: text.to_string(),
            })
        })
        .collect()
}

/// Load snippets, returning an empty list when the file is absent or broken.
pub fn load_snippets(config_dir: &Path) -> Vec<Snippet> {
    let path = snippets_path(config_dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => parse_snippets(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            log::warn!("could not read snippets at {}: {e}", path.display());
            Vec::new()
        }
    }
}

/// Save snippets as pretty JSON.
pub fn save_snippets(config_dir: &Path, snippets: &[Snippet]) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let json = serde_json::to_string_pretty(snippets).map_err(std::io::Error::other)?;
    std::fs::write(snippets_path(config_dir), json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_entries_and_skips_malformed_ones() {
        let json = r#"[
            {"name": "git status", "text": "git status -sb"},
            {"name": "  spaced  ", "text": "echo hi\necho there"},
            {"name": "", "text": "nameless"},
            {"text": "missing name"},
            {"name": "missing text"},
            "not an object"
        ]"#;
        let s = parse_snippets(json);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].name, "git status");
        assert_eq!(s[0].text, "git status -sb");
        assert_eq!(s[1].name, "spaced");
        assert_eq!(s[1].text, "echo hi\necho there");
        assert!(parse_snippets("not json").is_empty());
        assert!(parse_snippets("{}").is_empty());
        assert!(parse_snippets("[]").is_empty());
    }

    #[test]
    fn load_save_roundtrip_and_missing_file() {
        let dir = std::env::temp_dir().join(format!("hivefield-snippets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(load_snippets(&dir).is_empty());
        let snippets = vec![
            Snippet {
                name: "status".into(),
                text: "git status -sb".into(),
            },
            Snippet {
                name: "list".into(),
                text: "ls -la".into(),
            },
        ];
        save_snippets(&dir, &snippets).unwrap();
        assert_eq!(load_snippets(&dir), snippets);
        // Corrupt file yields an empty list instead of an error.
        std::fs::write(snippets_path(&dir), "{broken").unwrap();
        assert!(load_snippets(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
