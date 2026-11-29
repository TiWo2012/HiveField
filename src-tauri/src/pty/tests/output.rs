use std::sync::{Arc, Mutex};

use tauri::test::MockRuntime;

use crate::pty::OUTPUT_FRAME_MAX_BYTES;
use crate::Unpoisoned;

use super::super::log::*;
use super::super::output::*;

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
        output: Arc::new(OutputLog::new()),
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
        output: Arc::new(OutputLog::new()),
        ready: true,
        pending: String::new(),
        sent: 10,
        acked: 99,
    };
    assert_eq!(session.outstanding(), 0);
}
