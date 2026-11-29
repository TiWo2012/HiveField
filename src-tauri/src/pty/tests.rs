use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use tauri::test::MockRuntime;

use crate::pty::{OUTPUT_FRAME_MAX_BYTES, OUTPUT_LOG_MAX_BYTES};
use crate::{PtyState, Unpoisoned};

use super::decoder::*;
use super::log::*;
use super::output::*;
use super::session::*;
use super::spawn::*;

// ---- PTY session registry (error paths, no real PTY needed) ----

fn empty_state() -> PtyState<MockRuntime> {
    PtyState::<MockRuntime>::default()
}

// ---- output log (bounded transcript for the local HTTP API) ----

#[test]
fn output_log_reads_incrementally() {
    let log = OutputLog::new();
    log.append("hello ");
    log.append("world");
    let chunk = log.read(Some(0), None);
    assert_eq!(chunk.start, 0);
    assert_eq!(chunk.next, 11);
    assert_eq!(chunk.data, "hello world");
    assert!(!chunk.truncated);
    assert_eq!(log.read(Some(6), None).data, "world");
    assert_eq!(log.end(), 11);
}

#[test]
fn output_log_evicts_old_bytes_and_reports_truncation() {
    let log = OutputLog::new();
    let big = "x".repeat(OUTPUT_LOG_MAX_BYTES + 10);
    log.append(&big);
    let chunk = log.read(Some(0), Some(16));
    assert!(chunk.truncated, "reader behind the buffer must be told");
    assert_eq!(chunk.start, 10);
    assert_eq!(chunk.data, "x".repeat(16));
    assert_eq!(log.read(None, Some(4)).data, "xxxx");
}

#[test]
fn output_log_never_splits_a_utf8_character() {
    let log = OutputLog::new();
    log.append("aé");
    // "a" is 1 byte, "é" is 2; a 2-byte window must stop after "a".
    let chunk = log.read(Some(0), Some(2));
    assert_eq!(chunk.data, "a");
    assert_eq!(chunk.next, 1);
    assert_eq!(log.read(Some(1), Some(2)).data, "é");
}

#[test]
fn output_log_offset_past_end_is_empty_not_a_panic() {
    let log = OutputLog::new();
    log.append("abc");
    let chunk = log.read(Some(99), None);
    assert_eq!(chunk.data, "");
    assert_eq!(chunk.next, 3);
    assert!(!chunk.truncated);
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

// ---- Utf8StreamDecoder ----

#[test]
fn decoder_passes_ascii_through() {
    let mut d = Utf8StreamDecoder::new();
    assert_eq!(d.push(b"hello world"), "hello world");
}

#[test]
fn decoder_empty_input_returns_empty() {
    let mut d = Utf8StreamDecoder::new();
    assert_eq!(d.push(b""), "");
}

#[test]
fn decoder_buffers_split_two_byte_sequence() {
    let mut d = Utf8StreamDecoder::new();
    // 'é' = 0xC3 0xA9
    assert_eq!(d.push(b"caf"), "caf");
    assert_eq!(d.push(&[0xC3]), "", "incomplete lead byte is buffered");
    assert_eq!(d.push(&[0xA9]), "é");
}

#[test]
fn decoder_buffers_split_three_byte_sequence() {
    let mut d = Utf8StreamDecoder::new();
    // '中' = 0xE4 0xB8 0xAD
    assert_eq!(d.push(&[0xE4]), "");
    assert_eq!(d.push(&[0xB8]), "");
    assert_eq!(d.push(&[0xAD]), "中");
}

#[test]
fn decoder_buffers_split_four_byte_emoji() {
    let mut d = Utf8StreamDecoder::new();
    // '😀' = 0xF0 0x9F 0x98 0x80
    assert_eq!(d.push(&[0xF0]), "");
    assert_eq!(d.push(&[0x9F, 0x98]), "");
    assert_eq!(d.push(&[0x80]), "😀");
}

#[test]
fn decoder_replaces_invalid_bytes() {
    let mut d = Utf8StreamDecoder::new();
    assert_eq!(d.push(b"a\xFFb"), "a\u{FFFD}b");
}

#[test]
fn decoder_handles_invalid_continuation_after_pending_lead() {
    let mut d = Utf8StreamDecoder::new();
    assert_eq!(d.push(&[0xC3]), "");
    // 0xFF is not a valid continuation for a 2-byte lead: both bytes
    // decode to U+FFFD.
    assert_eq!(d.push(&[0xFF]), "\u{FFFD}\u{FFFD}");
}

#[test]
fn decoder_handles_truncated_lead_followed_by_invalid_byte() {
    let mut d = Utf8StreamDecoder::new();
    // 0xF0 starts a 4-byte sequence; 0x41 ('A') is not a continuation.
    assert_eq!(d.push(&[0xF0]), "");
    assert_eq!(d.push(b"A"), "\u{FFFD}A");
}

#[test]
fn decoder_mixed_stream_with_splits() {
    let mut d = Utf8StreamDecoder::new();
    assert_eq!(d.push(b"h"), "h");
    assert_eq!(d.push(&[0xF0]), "");
    assert_eq!(d.push(&[0x9F, 0x98, 0x80]), "😀");
    assert_eq!(d.push(b"!"), "!");
    assert_eq!(d.push("世界".as_bytes()), "世界");
}

/// Feed bytes one at a time (the worst-case chunking) and reconstruct.
fn decode_bytewise(input: &[u8]) -> String {
    let mut d = Utf8StreamDecoder::new();
    let mut out = String::new();
    for b in input {
        out.push_str(&d.push(&[*b]));
    }
    out.push_str(&d.push(b""));
    out
}

#[test]
fn decoder_bytewise_reconstructs_utf8() {
    for case in [
        "hello",
        "café",
        "中文",
        "😀",
        "👨\u{200D}👩\u{200D}👧",
        "aé中😀",
    ] {
        assert_eq!(
            decode_bytewise(case.as_bytes()),
            case,
            "round-trip failed for {case:?}"
        );
    }
}

#[test]
fn decoder_bytewise_zwj_family_emoji() {
    let fam = "👨\u{200D}👩\u{200D}👧";
    assert_eq!(decode_bytewise(fam.as_bytes()), fam);
}

// ---- output frame batching ----

#[test]
fn take_batch_takes_everything_below_the_cap() {
    let mut pending = "hello".to_string();
    assert_eq!(take_batch(&mut pending), "hello");
    assert!(pending.is_empty());
}

#[test]
fn take_batch_leaves_the_remainder_for_the_next_frame() {
    let mut pending = "x".repeat(OUTPUT_FRAME_MAX_BYTES + 5);
    let batch = take_batch(&mut pending);
    assert_eq!(batch.len(), OUTPUT_FRAME_MAX_BYTES);
    assert_eq!(pending.len(), 5);
}

#[test]
fn take_batch_never_splits_a_multibyte_character() {
    // Fill up to just before the cap with ASCII, then an emoji that would
    // straddle the cut. The batch must back off to the character boundary.
    let mut pending = "a".repeat(OUTPUT_FRAME_MAX_BYTES - 1);
    pending.push('😀'); // 4 bytes
    pending.push('b');

    let batch = take_batch(&mut pending);
    assert_eq!(batch.len(), OUTPUT_FRAME_MAX_BYTES - 1);
    assert!(batch.chars().all(|c| c == 'a'));
    assert_eq!(pending, "😀b");
    assert_eq!(
        batch + &pending,
        format!("{}😀b", "a".repeat(OUTPUT_FRAME_MAX_BYTES - 1))
    );
}

#[test]
fn floor_char_boundary_snaps_back_to_a_boundary() {
    let s = "aé"; // 'a' = 1 byte, 'é' = 2 bytes
    assert_eq!(floor_char_boundary(s, 0), 0);
    assert_eq!(floor_char_boundary(s, 1), 1);
    // Byte 2 is inside 'é', so it snaps back to its start.
    assert_eq!(floor_char_boundary(s, 2), 1);
    assert_eq!(floor_char_boundary(s, 3), 3);
    assert_eq!(floor_char_boundary(s, 99), 3);
}

// ---- output hub (frame batching + flow control) ----

/// Build a hub over a mock app and record every `pty://output` payload.
fn mock_hub() -> (
    Arc<OutputHub<MockRuntime>>,
    Arc<Mutex<Vec<serde_json::Value>>>,
) {
    use tauri::Listener;

    let app = tauri::test::mock_app();
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    app.listen("pty://output", move |event| {
        let payload: serde_json::Value =
            serde_json::from_str(event.payload()).expect("valid output payload");
        sink.lock().unwrap().push(payload);
    });
    (Arc::new(OutputHub::new(app.handle().clone())), events)
}

#[test]
fn hub_buffers_until_ready_then_emits_one_batch() {
    let (hub, events) = mock_hub();
    hub.register(1, None, Arc::new(OutputLog::new()));
    hub.push(1, "hello".into());
    hub.flush_frame();
    assert!(
        events.lock().unwrap().is_empty(),
        "output must stay buffered until the frontend is ready"
    );

    hub.mark_ready(1);
    hub.flush_frame();
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1, "one event per frame");
    let output = &events[0]["outputs"][0];
    assert_eq!(output["sessionId"], 1);
    assert_eq!(output["data"], "hello");
    assert_eq!(output["sent"], 5);
}

#[test]
fn hub_batches_every_streaming_session_into_one_event() {
    let (hub, events) = mock_hub();
    for id in [1, 2, 3] {
        hub.register(id, None, Arc::new(OutputLog::new()));
        hub.mark_ready(id);
        hub.push(id, format!("pane-{id}"));
        hub.push(id, "!".into());
    }
    hub.flush_frame();
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1, "all panes share one frame event");
    let outputs = events[0]["outputs"].as_array().unwrap();
    assert_eq!(outputs.len(), 3);
    // Per-session order is preserved and the cumulative `sent` counts both
    // chunks.
    let mut data: Vec<(u64, String, u64)> = outputs
        .iter()
        .map(|o| {
            (
                o["sessionId"].as_u64().unwrap(),
                o["data"].as_str().unwrap().to_string(),
                o["sent"].as_u64().unwrap(),
            )
        })
        .collect();
    data.sort();
    assert_eq!(
        data,
        vec![
            (1, "pane-1!".to_string(), 7),
            (2, "pane-2!".to_string(), 7),
            (3, "pane-3!".to_string(), 7),
        ]
    );
}

#[test]
fn hub_acks_release_flow_control() {
    let (hub, _events) = mock_hub();
    hub.register(1, None, Arc::new(OutputLog::new()));
    hub.mark_ready(1);
    hub.push(1, "abcdef".into());
    hub.flush_frame();
    assert_eq!(hub.state.lock_unpoisoned().sessions[&1].outstanding(), 6);

    hub.ack(&[OutputAck {
        session_id: 1,
        sent: 6,
    }]);
    assert_eq!(hub.state.lock_unpoisoned().sessions[&1].outstanding(), 0);
}

#[test]
fn hub_close_flushes_the_last_chunk_and_forgets_the_session() {
    let (hub, events) = mock_hub();
    hub.register(1, None, Arc::new(OutputLog::new()));
    hub.mark_ready(1);
    hub.push(1, "last words".into());
    hub.close(1);

    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["outputs"][0]["data"], "last words");
    drop(events);
    assert!(!hub.state.lock_unpoisoned().sessions.contains_key(&1));
}

#[test]
fn hub_remove_drops_buffered_output() {
    let (hub, events) = mock_hub();
    hub.register(1, None, Arc::new(OutputLog::new()));
    hub.mark_ready(1);
    hub.push(1, "gone".into());
    hub.remove(1);
    hub.flush_frame();
    assert!(events.lock().unwrap().is_empty());
    assert!(!hub.state.lock_unpoisoned().sessions.contains_key(&1));
}

// ---- flow-control bookkeeping ----

#[test]
fn outstanding_bytes_are_sent_minus_acked() {
    let session = SessionOutput {
        window_label: None,
        ready: true,
        pending: String::new(),
        sent: 100,
        acked: 40,
    };
    assert_eq!(session.outstanding(), 60);
}

#[test]
fn outstanding_bytes_never_underflow() {
    let session = SessionOutput {
        window_label: None,
        ready: true,
        pending: String::new(),
        sent: 10,
        acked: 99,
    };
    assert_eq!(session.outstanding(), 0);
}
