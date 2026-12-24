//! Bounded ring event bus with delta coalescing and global broadcast support.

use crate::shared::now_ms;
use crate::types::{PollResponse, ServerEvent, SessionSummary};
use orbit_mcp::{CancelToken, RingEventLog};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

const EVENT_BUFFER_LIMIT: usize = 2000;

pub fn coalesce_events(events: Vec<ServerEvent>) -> Vec<ServerEvent> {
    if events.len() <= 1 {
        return events;
    }
    let mut out: Vec<ServerEvent> = Vec::with_capacity(events.len());
    for ev in events {
        if ev.event_type == "item_delta" {
            if let Some(prev) = out.last_mut() {
                if prev.event_type == "item_delta" && prev.session_key == ev.session_key {
                    let can_merge = match (prev.payload.as_object(), ev.payload.as_object()) {
                        (Some(p), Some(c)) => {
                            let ck = c.get("kind").and_then(Value::as_str);
                            let pk = p.get("kind").and_then(Value::as_str);
                            matches!(ck, Some("text_delta" | "thinking_delta"))
                                && pk == ck
                                && p.get("itemId") == c.get("itemId")
                                && p.get("contentIndex") == c.get("contentIndex")
                                && p.get("delta").and_then(Value::as_str).is_some()
                                && c.get("delta").and_then(Value::as_str).is_some()
                        }
                        _ => false,
                    };
                    if can_merge {
                        let merged = format!(
                            "{}{}",
                            prev.payload["delta"].as_str().unwrap(),
                            ev.payload["delta"].as_str().unwrap()
                        );
                        prev.seq = ev.seq;
                        prev.timestamp = ev.timestamp;
                        prev.payload.as_object_mut().unwrap().insert("delta".to_owned(), Value::String(merged));
                        continue;
                    }
                }
            }
        }
        out.push(ev);
    }
    out
}

pub struct EventBus {
    log: RingEventLog<ServerEvent>,
    sessions_seq: AtomicU64,
}

impl EventBus {
    pub fn new() -> Self {
        Self {
            log: RingEventLog::new(EVENT_BUFFER_LIMIT),
            sessions_seq: AtomicU64::new(0),
        }
    }

    pub fn emit(&self, event_type: &str, session_key: &str, payload: Value) {
        if matches!(event_type, "session_added" | "session_updated" | "session_removed") {
            self.sessions_seq.fetch_add(1, Ordering::SeqCst);
        }
        self.log.push_with(|seq| ServerEvent {
            seq,
            event_type: event_type.to_owned(),
            session_key: session_key.to_owned(),
            timestamp: now_ms(),
            payload,
        });
    }

    pub fn collect(
        &self,
        cursor: u64,
        session_key: Option<&str>,
        client_sessions_seq: Option<u64>,
        active_fn: impl FnOnce() -> Vec<SessionSummary>,
    ) -> (PollResponse, bool, bool) {
        let (cursor_out, reset, matched) = self
            .log
            .snapshot_since(cursor, |e| session_key.is_none_or(|sk| e.session_key.is_empty() || e.session_key == sk));
        let sessions_seq = self.sessions_seq.load(Ordering::SeqCst);
        let need_sessions = reset || client_sessions_seq.is_none_or(|s| s != sessions_seq);
        if reset {
            return (
                PollResponse {
                    cursor: cursor_out,
                    reset: true,
                    events: Vec::new(),
                    sessions: Some(active_fn()),
                    sessions_seq,
                    server_time: now_ms(),
                },
                true,
                false,
            );
        }
        let only_deltas = !matched.is_empty() && matched.iter().all(|e| e.event_type == "item_delta");
        let has_data = !matched.is_empty();
        (
            PollResponse {
                cursor: cursor_out,
                reset: false,
                events: coalesce_events(matched),
                sessions: need_sessions.then(active_fn),
                sessions_seq,
                server_time: now_ms(),
            },
            has_data,
            only_deltas,
        )
    }

    pub fn wait_for_change(
        &self,
        cursor: u64,
        timeout: Duration,
        cancel: Option<&CancelToken>,
        stop: Option<&AtomicBool>,
    ) {
        self.log.wait_for_change(cursor, timeout, cancel, stop);
    }

    pub fn wake_all(&self) {
        self.log.wake_all();
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn coalesces_consecutive_text_deltas() {
        let mk = |seq, kind, idx, d| ServerEvent {
            seq,
            event_type: "item_delta".to_owned(),
            session_key: "k1".to_owned(),
            timestamp: 1,
            payload: json!({"itemId": "a1", "contentIndex": idx, "kind": kind, "delta": d}),
        };
        let out = coalesce_events(vec![
            mk(1, "text_delta", 0, "Hel"),
            mk(2, "text_delta", 0, "lo "),
            mk(3, "thinking_delta", 1, "hmm"),
            mk(4, "text_delta", 0, "world"),
        ]);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].payload["delta"], "Hello ");
        assert_eq!(out[0].seq, 2);
        assert_eq!(out[2].payload["delta"], "world");
    }

    #[test]
    fn event_bus_long_poll_and_reset() {
        let bus = Arc::new(EventBus::new());
        let b2 = Arc::clone(&bus);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            b2.emit("item_upsert", "s1", json!({"id": "m1"}));
        });
        bus.wait_for_change(0, Duration::from_secs(1), None, None);
        let (poll, has_data, _) = bus.collect(0, None, None, Vec::new);
        assert!(has_data);
        assert_eq!(poll.cursor, 1);
        assert_eq!(poll.events.len(), 1);
    }

    #[test]
    fn global_event_delivers_with_session_filter() {
        let bus = EventBus::new();
        bus.emit("item_upsert", "s1", json!({"id": "m1"}));
        bus.emit("item_upsert", "s2", json!({"id": "m2"}));
        bus.emit("models_updated", "", json!({"models": []}));
        let (poll, has_data, _) = bus.collect(0, Some("s1"), None, Vec::new);
        assert!(has_data);
        let types: Vec<&str> = poll.events.iter().map(|e| e.event_type.as_str()).collect();
        assert_eq!(types, vec!["item_upsert", "models_updated"]);
    }
}
