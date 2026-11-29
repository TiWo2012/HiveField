use std::io;
use std::path::Path;

use tauri::test::MockRuntime;

use crate::PtyState;

use super::super::session::*;
use super::super::spawn::*;

// ---- PTY session registry (error paths, no real PTY needed) ----

fn empty_state() -> PtyState<MockRuntime> {
    PtyState::<MockRuntime>::default()
}

#[test]
fn write_to_unknown_session_returns_not_found() {
    let state = empty_state();
    let err = write(&state, 42, "hello").expect_err("write should fail");
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    assert!(err.to_string().contains("42"), "unexpected error: {err}");
}

#[test]
fn resize_unknown_session_returns_not_found() {
    let state = empty_state();
    let err = resize(&state, 42, 80, 24).expect_err("resize should fail");
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
}

#[test]
fn kill_unknown_session_is_idempotent() {
    let state = empty_state();
    assert!(kill(&state, 42).is_ok(), "first kill should be a no-op");
    assert!(
        kill(&state, 42).is_ok(),
        "second kill should also be a no-op"
    );
}

#[test]
fn kill_window_sessions_on_empty_state_is_a_noop() {
    let state = empty_state();
    kill_window_sessions(&state, "win-1");
    assert!(state.sessions.lock().unwrap().is_empty());
}

#[test]
fn session_map_starts_empty() {
    assert!(empty_state().sessions.lock().unwrap().is_empty());
}

// ---- autorun_command ----

#[test]
fn autorun_command_runs_any_agent_mode() {
    for mode in ["opencode", "pi", "codex", "copilot", "claude", "gemini"] {
        assert_eq!(autorun_command(mode, None).as_deref(), Some(mode), "{mode}");
    }
}

#[test]
fn autorun_command_never_runs_for_raw() {
    assert_eq!(autorun_command("raw", None), None);
    assert_eq!(autorun_command("raw", Some("codex")), None);
}

#[test]
fn autorun_command_honors_override() {
    // Mode id differs from the CLI binary (e.g. cursor -> cursor-agent).
    assert_eq!(
        autorun_command("cursor", Some("cursor-agent")).as_deref(),
        Some("cursor-agent")
    );
    assert_eq!(
        autorun_command("qwen", Some("qwen-code")).as_deref(),
        Some("qwen-code")
    );
}

#[test]
fn autorun_command_rejects_shell_syntax_in_mode_fallback() {
    // No explicit autorun → the mode id itself must be a bare command
    // word, so a crafted workspace layout cannot smuggle shell syntax.
    assert_eq!(autorun_command("codex; rm -rf /", None), None);
    assert_eq!(autorun_command("codex --dangerous", None), None);
    assert_eq!(autorun_command("$(evil)", None), None);
    assert_eq!(autorun_command("", None), None);
    assert_eq!(autorun_command(" ", None), None);
    assert_eq!(autorun_command("pi", None).as_deref(), Some("pi"));
}

#[test]
fn autorun_command_accepts_full_custom_command_lines() {
    // Custom agents (and the Editor) pass their full command line as the
    // explicit autorun; arguments and shell expansions are allowed.
    assert_eq!(
        autorun_command("custom-x", Some("opencode --model gpt-5")).as_deref(),
        Some("opencode --model gpt-5")
    );
    assert_eq!(
        autorun_command("custom-x", Some("aider --model sonnet --architect")).as_deref(),
        Some("aider --model sonnet --architect")
    );
    assert_eq!(
        autorun_command("editor", Some("${EDITOR:-vi}")).as_deref(),
        Some("${EDITOR:-vi}")
    );
    assert_eq!(autorun_command("custom-x", Some("")), None);
    assert_eq!(autorun_command("custom-x", Some("   ")), None);
}

// ---- built-in agent registry contract (shared with the frontend) ----

#[test]
fn registered_agent_modes_are_safe_bare_commands() {
    // The backend deliberately does not embed the built-in agent registry:
    // `spawn` auto-runs any non-`raw` mode as its command so new agents
    // work without a Rust change. This test is the contract that keeps
    // the two sides from silently disagreeing — it reads the single
    // source of truth (../src/agents.json, imported by the frontend) and
    // verifies every registered mode id stays runnable and safe.
    let registry_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/agents.json");
    let text = std::fs::read_to_string(&registry_path).unwrap_or_else(|e| {
            panic!(
                "cannot read the shared agent registry at {}: {e} — the frontend registry must live at src/agents.json",
                registry_path.display()
            )
        });
    let entries: serde_json::Value =
        serde_json::from_str(&text).expect("src/agents.json is not valid JSON");
    let agents = entries
        .as_array()
        .expect("src/agents.json must be a JSON array of agent definitions");
    assert!(!agents.is_empty(), "src/agents.json has no built-in agents");

    let mut ids = std::collections::BTreeSet::new();
    for entry in agents {
        let id = entry
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or_else(|| panic!("every agent in src/agents.json needs an \"id\": {entry}"));
        assert_ne!(
            id, "raw",
            "the plain-shell mode \"raw\" must never be registered as an agent"
        );
        assert!(
            ids.insert(id),
            "duplicate agent mode id in src/agents.json: {id}"
        );
        // The mode id is the fallback command when no `command` override
        // exists, so it must be a bare command word: no whitespace or
        // shell metacharacters (see `autorun_command`).
        let safe = !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        assert!(
                safe,
                "agent mode id {id:?} is not a safe bare command word — fix the id or give the agent a `command` override"
            );
    }
}

#[cfg(not(windows))]
#[test]
fn editor_command_returns_shell_expandable_on_unix() {
    // Unix: let the session shell expand $EDITOR (profile-set values
    // honored) with the POSIX fallback vi.
    assert_eq!(editor_command(), "${EDITOR:-vi}");
}
