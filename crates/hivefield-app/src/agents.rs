//! Built-in coding-agent definitions plus optional user-defined agents
//! (`<config>/dev.hivefield.terminal/native-agents.json`).

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub id: String,
    pub label: String,
    /// Program to run (`$EDITOR` is resolved at spawn time).
    pub program: String,
    pub args: Vec<String>,
    /// Whether the session would normally get an isolated git worktree.
    /// Kept for display/palette hints; the native app does not create
    /// worktrees yet.
    pub worktree: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomAgent {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default = "default_true")]
    pub worktree: bool,
}

fn default_true() -> bool {
    true
}

/// Built-in agents, mirroring `src/agents.json` (the terminal-only Todo.txt
/// panel entry is not a program, so it is omitted).
pub fn builtin_agents() -> Vec<Agent> {
    let a = |id: &str, label: &str, program: &str| Agent {
        id: id.to_string(),
        label: label.to_string(),
        program: program.to_string(),
        args: Vec::new(),
        worktree: true,
    };
    vec![
        a("opencode", "opencode", "opencode"),
        a("pi", "pi agent", "pi"),
        a("codex", "Codex", "codex"),
        a("copilot", "Copilot", "copilot"),
        a("claude", "Claude Code", "claude"),
        a("gemini", "Gemini CLI", "gemini"),
        a("aider", "Aider", "aider"),
        a("cursor", "Cursor Agent", "cursor-agent"),
        a("amp", "Amp", "amp"),
        a("qwen", "Qwen Code", "qwen-code"),
        a("goose", "Goose", "goose"),
        a("crush", "Crush", "crush"),
        a("cody", "Cody", "cody"),
        a("openhands", "OpenHands", "openhands"),
        Agent {
            worktree: false,
            ..a("editor", "Editor", "$EDITOR")
        },
    ]
}

/// Parse user-defined agents; malformed entries are skipped.
pub fn parse_custom_agents(json: &str) -> Vec<Agent> {
    let Ok(list) = serde_json::from_str::<Vec<CustomAgent>>(json) else {
        return Vec::new();
    };
    list.into_iter()
        .filter(|c| !c.id.trim().is_empty() && !c.command.trim().is_empty())
        .map(|c| Agent {
            label: c
                .label
                .filter(|l| !l.trim().is_empty())
                .unwrap_or_else(|| c.id.clone()),
            id: c.id.trim().to_string(),
            program: c.command.trim().to_string(),
            args: c.args,
            worktree: c.worktree,
        })
        .collect()
}

/// Parse the raw custom-agent definitions (preserving the editable fields).
pub fn parse_custom_agent_entries(json: &str) -> Vec<CustomAgent> {
    let Ok(list) = serde_json::from_str::<Vec<CustomAgent>>(json) else {
        return Vec::new();
    };
    list.into_iter()
        .filter(|c| !c.id.trim().is_empty() && !c.command.trim().is_empty())
        .map(|mut c| {
            c.id = c.id.trim().to_string();
            c.command = c.command.trim().to_string();
            c.label = c.label.and_then(|l| {
                let l = l.trim().to_string();
                (!l.is_empty()).then_some(l)
            });
            c
        })
        .collect()
}

/// Load only the user-defined agent entries from `native-agents.json`.
pub fn load_custom_agents(config_dir: Option<&Path>) -> Vec<CustomAgent> {
    config_dir
        .map(agents_path)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|text| parse_custom_agent_entries(&text))
        .unwrap_or_default()
}

/// Save custom agents as pretty JSON, preserving the file's documented shape.
pub fn save_custom_agents(config_dir: &Path, agents: &[CustomAgent]) -> std::io::Result<()> {
    std::fs::create_dir_all(config_dir)?;
    let path = agents_path(config_dir);
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(agents).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, format!("{json}\n"))?;
    std::fs::rename(&tmp, &path)
}

/// Build the custom definition used when editing an existing (built-in or
/// custom) agent. `None` label keeps the built-in label when overridden.
#[allow(dead_code)]
pub fn custom_from_agent(agent: &Agent) -> CustomAgent {
    CustomAgent {
        id: agent.id.clone(),
        label: Some(agent.label.clone()),
        command: agent.program.clone(),
        args: agent.args.clone(),
        worktree: agent.worktree,
    }
}

/// Convert a raw custom definition into the runtime agent shape.
pub fn agent_from_custom(c: &CustomAgent) -> Agent {
    Agent {
        id: c.id.trim().to_string(),
        label: c
            .label
            .clone()
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| c.id.trim().to_string()),
        program: c.command.trim().to_string(),
        args: c.args.clone(),
        worktree: c.worktree,
    }
}

/// Merge built-ins with a list of raw custom definitions.
pub fn merge_custom(base: Vec<Agent>, custom: &[CustomAgent]) -> Vec<Agent> {
    let custom: Vec<Agent> = custom
        .iter()
        .filter(|c| !c.id.trim().is_empty() && !c.command.trim().is_empty())
        .map(agent_from_custom)
        .collect();
    merge_agents(base, custom)
}

/// Built-in agents with custom agents merged in (a custom agent with the
/// same id replaces the built-in one; new ids are appended).
pub fn merge_agents(mut base: Vec<Agent>, custom: Vec<Agent>) -> Vec<Agent> {
    for c in custom {
        if let Some(existing) = base.iter_mut().find(|a| a.id == c.id) {
            *existing = c;
        } else {
            base.push(c);
        }
    }
    base
}

pub fn agents_path(config_dir: &Path) -> std::path::PathBuf {
    config_dir.join("native-agents.json")
}

pub fn load_agents(config_dir: Option<&Path>) -> Vec<Agent> {
    let custom = config_dir
        .map(agents_path)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|text| parse_custom_agents(&text))
        .unwrap_or_default();
    merge_agents(builtin_agents(), custom)
}

/// Resolve the program and arguments to spawn for an agent. `$EDITOR` uses
/// `editor` (resolved from `$EDITOR` or a platform fallback) and appends any
/// agent args afterwards.
pub fn resolve_program(agent: &Agent, editor: &str) -> (String, Vec<String>) {
    if agent.program == "$EDITOR" {
        let mut args = Vec::new();
        // A fallback like `code --wait` carries its own arguments.
        let mut parts = editor.split_whitespace();
        let program = parts.next().unwrap_or("vi").to_string();
        args.extend(parts.map(String::from));
        args.extend(agent.args.iter().cloned());
        (program, args)
    } else {
        (agent.program.clone(), agent.args.clone())
    }
}

/// Path used for a display title: the agent label unless the program is a
/// multi-word editor command (label still wins).
pub fn palette_labels(agent: &Agent) -> (String, String) {
    (
        format!("New tab: {}", agent.label),
        format!("Split right: {}", agent.label),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_agents_cover_expected_ids_with_unique_ids_and_labels() {
        let agents = builtin_agents();
        let ids: Vec<&str> = agents.iter().map(|a| a.id.as_str()).collect();
        for want in [
            "opencode",
            "pi",
            "codex",
            "copilot",
            "claude",
            "gemini",
            "aider",
            "cursor",
            "amp",
            "qwen",
            "goose",
            "crush",
            "cody",
            "openhands",
            "editor",
        ] {
            assert!(ids.contains(&want), "missing agent {want}");
        }
        let mut set = std::collections::HashSet::new();
        for a in &agents {
            assert!(set.insert(a.id.clone()), "duplicate id {}", a.id);
            assert!(!a.label.is_empty() && !a.program.is_empty());
        }
        let cursor = agents.iter().find(|a| a.id == "cursor").unwrap();
        assert_eq!(cursor.program, "cursor-agent");
        let editor = agents.iter().find(|a| a.id == "editor").unwrap();
        assert_eq!(editor.program, "$EDITOR");
        assert!(!editor.worktree);
        assert!(agents.iter().find(|a| a.id == "opencode").unwrap().worktree);
    }

    #[test]
    fn custom_agents_parse_merge_and_replace() {
        let json = r#"[
            {"id": "codex", "command": "codex --yolo", "label": "Codex YOLO"},
            {"id": "mybot", "command": "mybot", "args": ["--fast", "--quiet"], "worktree": false},
            {"id": "", "command": "x"},
            {"id": "nocmd", "command": "  "}
        ]"#;
        let custom = parse_custom_agents(json);
        assert_eq!(custom.len(), 2);
        assert_eq!(custom[1].label, "mybot");
        assert_eq!(custom[1].args, vec!["--fast", "--quiet"]);
        assert!(!custom[1].worktree);
        let merged = merge_agents(builtin_agents(), custom);
        assert_eq!(merged.len(), builtin_agents().len() + 1);
        let codex = merged.iter().find(|a| a.id == "codex").unwrap();
        assert_eq!(codex.program, "codex --yolo");
        assert_eq!(codex.label, "Codex YOLO");
        assert!(merged.iter().any(|a| a.id == "mybot"));
        assert!(parse_custom_agents("nope").is_empty());
        assert!(parse_custom_agents("{}").is_empty());
    }

    #[test]
    fn editor_command_is_resolved_with_arguments() {
        let editor = builtin_agents()
            .into_iter()
            .find(|a| a.id == "editor")
            .unwrap();
        assert_eq!(resolve_program(&editor, "vim"), ("vim".to_string(), vec![]));
        assert_eq!(
            resolve_program(&editor, "code --wait"),
            ("code".to_string(), vec!["--wait".to_string()])
        );
        let custom = Agent {
            id: "x".into(),
            label: "X".into(),
            program: "$EDITOR".into(),
            args: vec!["file.txt".into()],
            worktree: false,
        };
        assert_eq!(
            resolve_program(&custom, "nano -w"),
            (
                "nano".to_string(),
                vec!["-w".to_string(), "file.txt".to_string()]
            )
        );
        let opencode = builtin_agents()
            .into_iter()
            .find(|a| a.id == "opencode")
            .unwrap();
        assert_eq!(
            resolve_program(&opencode, "vim"),
            ("opencode".to_string(), vec![])
        );
    }

    #[test]
    fn load_agents_merges_file_when_present() {
        let dir = std::env::temp_dir().join(format!("hivefield-agents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(load_agents(Some(&dir)).len(), builtin_agents().len());
        std::fs::write(
            agents_path(&dir),
            r#"[{"id": "local", "command": "local-agent"}]"#,
        )
        .unwrap();
        let agents = load_agents(Some(&dir));
        assert!(agents
            .iter()
            .any(|a| a.id == "local" && a.label == "local" && a.program == "local-agent"));
        assert_eq!(load_agents(None).len(), builtin_agents().len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn palette_labels_are_descriptive() {
        let a = Agent {
            id: "x".into(),
            label: "My Agent".into(),
            program: "x".into(),
            args: vec![],
            worktree: true,
        };
        assert_eq!(
            palette_labels(&a),
            (
                "New tab: My Agent".to_string(),
                "Split right: My Agent".to_string()
            )
        );
    }

    #[test]
    fn custom_agent_entries_roundtrip_and_save() {
        let dir =
            std::env::temp_dir().join(format!("hivefield-agents-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let entries = vec![
            CustomAgent {
                id: "mybot".into(),
                label: Some("My Bot".into()),
                command: "mybot".into(),
                args: vec!["--fast".into(), "two words".into()],
                worktree: false,
            },
            CustomAgent {
                id: "codex".into(),
                label: None,
                command: "codex --yolo".into(),
                args: vec![],
                worktree: true,
            },
        ];
        save_custom_agents(&dir, &entries).unwrap();
        assert_eq!(load_custom_agents(Some(&dir)), entries);
        assert_eq!(load_custom_agents(None), Vec::new());
        // Custom entries replace built-ins when merged.
        let agents = load_agents(Some(&dir));
        assert_eq!(
            agents.iter().find(|a| a.id == "mybot").unwrap().args,
            vec!["--fast", "two words"]
        );
        assert_eq!(
            agents.iter().find(|a| a.id == "codex").unwrap().program,
            "codex --yolo"
        );
        let from = custom_from_agent(&agents.iter().find(|a| a.id == "claude").unwrap().clone());
        assert_eq!(from.id, "claude");
        assert_eq!(from.command, "claude");
        assert_eq!(from.label.as_deref(), Some("Claude Code"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
