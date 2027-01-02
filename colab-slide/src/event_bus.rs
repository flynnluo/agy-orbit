//! Thread-safe gateway event bus for zero-port UI long-polling, console history, and run waiters.

use crate::mcp_stdio::CancelToken;
use crate::types::{append_exec_output, now_ms};
use crate::util::now_nanos;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const MAX_STATE_EVENTS: usize = 400;
const MAX_CONSOLE_EVENTS: usize = 600;
const MAX_CONSOLE_ITEMS: usize = 120;
const MAX_RUN_RESULTS: usize = 100;

const ALLOWED_WORKER_EVENTS: &[&str] = &[
    "overview_updated",
    "session_updated",
    "session_removed",
    "session_renamed",
    "usage_updated",
    "probe_updated",
    "keepalive_updated",
    "queue_updated",
    "job_updated",
    "profile_updated",
    "settings_updated",
    "diagnostics_updated",
    "web_watch_updated",
    "alert",
];

struct RingState {
    seq: u64,
    /// Highest `seq` evicted due to capacity overflow (coalesced older snapshots do NOT advance this).
    evicted_max_seq: u64,
    /// Control-plane / state events: (seq, optional coalescing key, event json).
    state_entries: VecDeque<(u64, Option<String>, Value)>,
    /// High-volume `console_output` stream chunks isolated from state events.
    console_entries: VecDeque<(u64, Value)>,
}

struct SplitEventRing {
    inner: Mutex<RingState>,
    cv: Arc<Condvar>,
}

impl SplitEventRing {
    fn new() -> Self {
        Self {
            inner: Mutex::new(RingState {
                seq: 0,
                evicted_max_seq: 0,
                state_entries: VecDeque::new(),
                console_entries: VecDeque::new(),
            }),
            cv: Arc::new(Condvar::new()),
        }
    }

    fn coalesce_key(event_type: &str, payload: &Value) -> Option<String> {
        match event_type {
            "usage_updated" => Some("usage_updated".to_owned()),
            "probe_updated" => payload
                .get("sessionName")
                .and_then(Value::as_str)
                .map(|s| format!("probe:{s}")),
            "keepalive_updated" => payload
                .get("sessionName")
                .and_then(Value::as_str)
                .map(|s| format!("ka:{s}")),
            _ => None,
        }
    }

    fn push(&self, event_type: &str, payload: Value) -> u64 {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.seq += 1;
        let seq = g.seq;
        let item = json!({
            "seq": seq,
            "type": event_type,
            "timestamp": now_ms(),
            "payload": payload,
        });
        if event_type == "console_output" {
            g.console_entries.push_back((seq, item));
            while g.console_entries.len() > MAX_CONSOLE_EVENTS {
                if let Some((ev_seq, _)) = g.console_entries.pop_front() {
                    g.evicted_max_seq = g.evicted_max_seq.max(ev_seq);
                }
            }
        } else {
            let key = Self::coalesce_key(event_type, &item["payload"]);
            if let Some(ref k) = key {
                // Replacing an older snapshot of the exact same key does not advance `evicted_max_seq`:
                // any client behind it will receive this strictly newer snapshot at `seq`.
                g.state_entries.retain(|(_, existing_key, _)| existing_key.as_deref() != Some(k.as_str()));
            }
            g.state_entries.push_back((seq, key, item));
            while g.state_entries.len() > MAX_STATE_EVENTS {
                if let Some((ev_seq, _, _)) = g.state_entries.pop_front() {
                    g.evicted_max_seq = g.evicted_max_seq.max(ev_seq);
                }
            }
        }
        drop(g);
        self.cv.notify_all();
        seq
    }

    fn cursor(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).seq
    }

    fn snapshot_since(&self, cursor: u64, force_reset: bool) -> (u64, bool, Vec<Value>) {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let reset = force_reset || (cursor > 0 && (cursor > g.seq || cursor < g.evicted_max_seq));
        if reset {
            return (g.seq, true, Vec::new());
        }
        let mut s_it = g.state_entries.iter().filter(|(s, _, _)| *s > cursor).peekable();
        let mut c_it = g.console_entries.iter().filter(|(s, _)| *s > cursor).peekable();
        let mut merged = Vec::new();
        loop {
            match (s_it.peek(), c_it.peek()) {
                (Some((ss, _, _)), Some((cs, _))) => {
                    if ss <= cs {
                        merged.push(s_it.next().unwrap().2.clone());
                    } else {
                        merged.push(c_it.next().unwrap().1.clone());
                    }
                }
                (Some(_), None) => merged.push(s_it.next().unwrap().2.clone()),
                (None, Some(_)) => merged.push(c_it.next().unwrap().1.clone()),
                (None, None) => break,
            }
        }
        (g.seq, false, merged)
    }

    fn wait_for_change(&self, cursor: u64, timeout: Duration, cancel: &CancelToken) {
        if timeout.is_zero() {
            return;
        }
        let _guard = cancel.register_condvar(&self.cv);
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.seq > cursor || cancel.is_cancelled() {
            return;
        }
        let _ = self.cv.wait_timeout(g, timeout);
    }
}

struct BusInner {
    console_by_session: HashMap<String, Vec<Value>>,
    run_results: HashMap<String, Value>,
    run_order: VecDeque<String>,
}

pub struct EventBus {
    epoch: String,
    ring: SplitEventRing,
    inner: Mutex<BusInner>,
    run_cv: Arc<Condvar>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        Self {
            epoch: format!("{}-{}", std::process::id(), now_nanos()),
            ring: SplitEventRing::new(),
            inner: Mutex::new(BusInner {
                console_by_session: HashMap::new(),
                run_results: HashMap::new(),
                run_order: VecDeque::new(),
            }),
            run_cv: Arc::new(Condvar::new()),
        }
    }

    pub fn cursor(&self) -> u64 {
        self.ring.cursor()
    }

    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    pub fn emit(&self, event_type: &str, payload: Value) {
        self.ring.push(event_type, payload);
    }

    fn snapshot(&self, cursor: u64, force_reset: bool) -> (Value, bool) {
        let (seq, reset, filtered) = self.ring.snapshot_since(cursor, force_reset);
        let has_data = reset || !filtered.is_empty();
        let resp = json!({
            "cursor": seq,
            "epoch": self.epoch,
            "reset": reset,
            "events": filtered,
            "serverTime": now_ms(),
        });
        (resp, has_data)
    }

    #[cfg(test)]
    pub fn poll(&self, cursor: u64, wait_ms: u64, cancel: &CancelToken) -> Value {
        self.poll_with_epoch(cursor, None, wait_ms, cancel)
    }

    pub fn poll_with_epoch(
        &self,
        cursor: u64,
        client_epoch: Option<&str>,
        wait_ms: u64,
        cancel: &CancelToken,
    ) -> Value {
        let epoch_mismatch = client_epoch.is_some_and(|e| !e.is_empty() && e != self.epoch);
        let clamped = wait_ms.min(25_000);
        let (imm, has_data) = self.snapshot(cursor, epoch_mismatch);
        if has_data || clamped == 0 || cancel.is_cancelled() {
            return imm;
        }
        self.ring
            .wait_for_change(cursor, Duration::from_millis(clamped), cancel);
        self.snapshot(cursor, false).0
    }

    pub fn handle_runtime_event(&self, event_type: &str, raw_data: Value) {
        let data = if raw_data.is_object() {
            raw_data
        } else {
            json!({})
        };
        if event_type == "exec_event" {
            self.handle_exec_event(&data);
            return;
        }
        if ALLOWED_WORKER_EVENTS.contains(&event_type) {
            if event_type == "session_removed" {
                if let Some(name) = data.get("name").and_then(Value::as_str) {
                    if let Ok(mut inner) = self.inner.lock() {
                        inner.console_by_session.remove(name);
                    }
                }
            }
            self.emit(event_type, data);
        }
    }

    fn handle_exec_event(&self, data: &Value) {
        let name = data.get("sessionName").and_then(Value::as_str).unwrap_or("");
        let run_id = data.get("runId").and_then(Value::as_str).unwrap_or("");
        let evt = data.get("event").and_then(Value::as_str).unwrap_or("");
        if name.is_empty() || run_id.is_empty() {
            return;
        }

        let mut inner = match self.inner.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };

        let list = inner.console_by_session.entry(name.to_owned()).or_default();
        let idx = list
            .iter()
            .position(|it| it.get("runId").and_then(Value::as_str) == Some(run_id));

        let emit_item: Option<(&'static str, Value)> = match evt {
            "started" => {
                if let Some(i) = idx {
                    Some(("console_item", list[i].clone()))
                } else {
                    let item = json!({
                        "id": format!("{name}-{run_id}"),
                        "runId": run_id,
                        "sessionName": name,
                        "origin": data.get("origin").and_then(Value::as_str).unwrap_or("sidebar"),
                        "cellId": data.get("cellId").cloned().unwrap_or(Value::Null),
                        "label": data.get("label").and_then(Value::as_str).unwrap_or("exec"),
                        "code": data.get("code").cloned().unwrap_or(Value::Null),
                        "filePath": data.get("filePath").cloned().unwrap_or(Value::Null),
                        "startedAt": data.get("timestamp").and_then(Value::as_u64).unwrap_or_else(now_ms),
                        "status": "running",
                        "outputs": [],
                        "savedImages": [],
                    });
                    list.push(item.clone());
                    if list.len() > MAX_CONSOLE_ITEMS {
                        let excess = list.len() - MAX_CONSOLE_ITEMS;
                        list.drain(0..excess);
                    }
                    Some(("console_item", item))
                }
            }
            "cell_start" => {
                if let Some(i) = idx {
                    let title = data.get("title").and_then(Value::as_str).unwrap_or("cell");
                    let entry = json!({
                        "type": "stream",
                        "name": "stdout",
                        "text": format!("\n# ── {title} ──\n"),
                    });
                    if let Some(outs) = list[i].get_mut("outputs").and_then(Value::as_array_mut) {
                        append_exec_output(outs, entry.clone());
                    }
                    Some((
                        "console_output",
                        json!({
                            "sessionName": name,
                            "runId": run_id,
                            "cellId": data.get("cellId").cloned().unwrap_or(Value::Null),
                            "output": entry,
                        }),
                    ))
                } else {
                    None
                }
            }
            "output" => {
                if let (Some(i), Some(out)) = (idx, data.get("output")) {
                    let entry = out.clone();
                    if let Some(obj) = list[i].as_object_mut() {
                        if let Some(outs) = obj.get_mut("outputs").and_then(Value::as_array_mut) {
                            append_exec_output(outs, entry.clone());
                        }
                        if let Some(saved) = entry.get("savedPath").and_then(Value::as_str) {
                            if !saved.is_empty() {
                                if let Some(imgs) =
                                    obj.get_mut("savedImages").and_then(Value::as_array_mut)
                                {
                                    imgs.push(json!(saved));
                                }
                            }
                        }
                    }
                    Some((
                        "console_output",
                        json!({
                            "sessionName": name,
                            "runId": run_id,
                            "cellId": data.get("cellId").cloned().unwrap_or(Value::Null),
                            "output": entry,
                        }),
                    ))
                } else {
                    None
                }
            }
            "finished" => {
                if let Some(i) = idx {
                    let res = data.get("result");
                    let ok = res
                        .and_then(|r| r.get("ok"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if let Some(obj) = list[i].as_object_mut() {
                        obj.insert(
                            "endedAt".to_owned(),
                            json!(data.get("timestamp").and_then(Value::as_u64).unwrap_or_else(now_ms)),
                        );
                        obj.insert("status".to_owned(), json!(if ok { "ok" } else { "error" }));
                        if let Some(ec) = res.and_then(|r| r.get("exitCode")).and_then(Value::as_i64) {
                            obj.insert("exitCode".to_owned(), json!(ec));
                        }
                        let nb = res
                            .and_then(|r| r.get("outputNotebook"))
                            .cloned()
                            .unwrap_or(Value::Null);
                        obj.insert("outputNotebook".to_owned(), nb);
                    }
                    Some(("console_item", list[i].clone()))
                } else {
                    None
                }
            }
            "error" => {
                if let Some(i) = idx {
                    if let Some(obj) = list[i].as_object_mut() {
                        obj.insert(
                            "endedAt".to_owned(),
                            json!(data.get("timestamp").and_then(Value::as_u64).unwrap_or_else(now_ms)),
                        );
                        obj.insert("status".to_owned(), json!("error"));
                        obj.insert(
                            "error".to_owned(),
                            json!(data.get("error").and_then(Value::as_str).unwrap_or("Execution error")),
                        );
                    }
                    Some(("console_item", list[i].clone()))
                } else {
                    None
                }
            }
            _ => None,
        };

        drop(inner);
        if let Some((etype, payload)) = emit_item {
            self.emit(etype, payload);
        }
    }

    pub fn has_console_history(&self, name: &str) -> bool {
        self.inner
            .lock()
            .map(|g| g.console_by_session.contains_key(name))
            .unwrap_or(false)
    }

    pub fn get_console_items(&self, name: &str) -> Vec<Value> {
        self.inner
            .lock()
            .map(|g| g.console_by_session.get(name).cloned().unwrap_or_default())
            .unwrap_or_default()
    }

    pub fn rename_session(&self, old_name: &str, new_name: &str) {
        if old_name == new_name {
            return;
        }
        if let Ok(mut inner) = self.inner.lock() {
            if let Some(mut items) = inner.console_by_session.remove(old_name) {
                for it in &mut items {
                    if let Some(obj) = it.as_object_mut() {
                        obj.insert("sessionName".to_owned(), json!(new_name));
                        if let Some(rid) = obj.get("runId").and_then(Value::as_str).map(str::to_owned) {
                            obj.insert("id".to_owned(), json!(format!("{new_name}-{rid}")));
                        }
                    }
                }
                inner.console_by_session.insert(new_name.to_owned(), items);
            }
        }
    }

    pub fn clear_console(&self, session_name: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            if let Some(items) = inner.console_by_session.get_mut(session_name) {
                items.clear();
            }
        }
    }

    pub fn seed_session_history(&self, name: &str, events: &[Value]) -> Vec<Value> {
        let mut inner = match self.inner.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if let Some(existing) = inner.console_by_session.get(name) {
            return existing.clone();
        }
        let mut items = Vec::new();
        for ev in events {
            if ev.get("event_type").and_then(Value::as_str) != Some("execution") {
                continue;
            }
            let run_id = ev
                .get("run_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("hist-{}", items.len()));
            let mut outs = Vec::new();
            let mut has_error = false;
            if let Some(raw_outs) = ev.get("outputs").and_then(Value::as_array) {
                for o in raw_outs {
                    match o.get("output_type").and_then(Value::as_str) {
                        Some("stream") => {
                            append_exec_output(
                                &mut outs,
                                json!({
                                    "type": "stream",
                                    "name": o.get("name").and_then(Value::as_str).unwrap_or("stdout"),
                                    "text": o.get("text").and_then(Value::as_str).unwrap_or(""),
                                }),
                            );
                        }
                        Some("error") => {
                            has_error = true;
                            append_exec_output(
                                &mut outs,
                                json!({
                                    "type": "error",
                                    "ename": o.get("ename").and_then(Value::as_str).unwrap_or("Error"),
                                    "evalue": o.get("evalue").and_then(Value::as_str).unwrap_or(""),
                                    "traceback": o.get("traceback").cloned().unwrap_or_else(|| json!([])),
                                }),
                            );
                        }
                        _ => {}
                    }
                }
            }
            let origin = ev.get("origin").and_then(Value::as_str).unwrap_or("sidebar");
            let label = ev
                .get("file")
                .and_then(Value::as_str)
                .and_then(|p| p.rsplit('/').next())
                .unwrap_or(origin);
            let ts = now_ms();
            items.push(json!({
                "id": format!("{name}-{run_id}"),
                "runId": run_id,
                "sessionName": name,
                "origin": origin,
                "cellId": ev.get("cell").cloned().unwrap_or(Value::Null),
                "label": label,
                "code": ev.get("code").cloned().unwrap_or(Value::Null),
                "filePath": ev.get("file").cloned().unwrap_or(Value::Null),
                "startedAt": ts,
                "endedAt": ts,
                "status": if has_error { "error" } else { "ok" },
                "outputs": outs,
                "savedImages": [],
            }));
        }
        if items.len() > MAX_CONSOLE_ITEMS {
            let excess = items.len() - MAX_CONSOLE_ITEMS;
            items.drain(0..excess);
        }
        inner.console_by_session.insert(name.to_owned(), items.clone());
        items
    }

    pub fn record_run_result(&self, res: Value) {
        let Some(run_id) = res.get("runId").and_then(Value::as_str).map(str::to_owned) else {
            return;
        };
        let mut inner = match self.inner.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if !inner.run_results.contains_key(&run_id) {
            inner.run_order.push_back(run_id.clone());
        }
        inner.run_results.insert(run_id, res);
        while inner.run_order.len() > MAX_RUN_RESULTS {
            if let Some(oldest) = inner.run_order.pop_front() {
                inner.run_results.remove(&oldest);
            }
        }
        self.run_cv.notify_all();
    }

    pub fn wait_for_run(&self, run_id: &str, timeout_ms: u64, cancel: &CancelToken) -> Result<Value, String> {
        let _guard = cancel.register_condvar(&self.run_cv);
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut inner = match self.inner.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        loop {
            if let Some(res) = inner.run_results.get(run_id) {
                return Ok(res.clone());
            }
            if cancel.is_cancelled() {
                return Err(format!("Wait for run '{run_id}' cancelled."));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(format!(
                    "Timed out waiting for run '{run_id}' after {}s.",
                    (timeout_ms / 1000).max(1)
                ));
            }
            let (guard, _) = self
                .run_cv
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            inner = guard;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn poll_returns_events_and_evicts_console_on_session_removed() {
        let bus = EventBus::new();
        let cancel = CancelToken::default();

        bus.handle_runtime_event(
            "exec_event",
            json!({ "sessionName": "s1", "runId": "r1", "event": "started", "label": "cell", "origin": "sidebar" }),
        );
        bus.handle_runtime_event(
            "exec_event",
            json!({ "sessionName": "s1", "runId": "r1", "event": "output", "output": { "type": "stream", "name": "stdout", "text": "hi\n" } }),
        );
        bus.handle_runtime_event(
            "exec_event",
            json!({ "sessionName": "s1", "runId": "r1", "event": "finished", "result": { "ok": true, "exitCode": 0 } }),
        );
        assert_eq!(bus.get_console_items("s1").len(), 1);
        assert_eq!(bus.get_console_items("s1")[0]["status"], "ok");

        let p = bus.poll(0, 0, &cancel);
        assert_eq!(p["reset"], false);
        assert_eq!(p["events"].as_array().unwrap().len(), 3);

        // Future cursor triggers reset
        let p_future = bus.poll(999, 0, &cancel);
        assert_eq!(p_future["reset"], true);

        bus.handle_runtime_event("session_removed", json!({ "name": "s1" }));
        assert!(bus.get_console_items("s1").is_empty());
        assert!(!bus.has_console_history("s1"));
    }

    #[test]
    fn wait_for_run_wakes_on_record_and_respects_cancel() {
        let bus = Arc::new(EventBus::new());
        let bus_bg = Arc::clone(&bus);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(40));
            bus_bg.record_run_result(json!({ "runId": "r42", "ok": true }));
        });
        let res = bus.wait_for_run("r42", 2000, &CancelToken::default()).unwrap();
        assert_eq!(res["ok"], true);

        let cancel = CancelToken::default();
        cancel.cancel();
        let err = bus.wait_for_run("never", 2000, &cancel).unwrap_err();
        assert!(err.contains("cancelled"));
    }

    #[test]
    fn epoch_mismatch_triggers_reset_and_coalescing_prevents_overflow() {
        let bus = EventBus::new();
        let cancel = CancelToken::default();
        bus.emit("session_updated", json!({ "name": "s1" }));
        let c1 = bus.cursor();

        // Wrong epoch (e.g. after gateway restart) must reset even when cursor <= seq.
        let p_stale = bus.poll_with_epoch(c1, Some("old-process-epoch"), 0, &cancel);
        assert_eq!(p_stale["reset"], true);
        assert_eq!(p_stale["epoch"], bus.epoch());

        // Matching epoch does not reset.
        let p_ok = bus.poll_with_epoch(c1, Some(bus.epoch()), 0, &cancel);
        assert_eq!(p_ok["reset"], false);

        // 500 repeated probe updates for the same session coalesce to 1 entry and never evict earlier state events.
        for i in 0..500 {
            bus.emit("probe_updated", json!({ "sessionName": "s1", "probe": { "ok": true, "n": i } }));
        }
        let p_after = bus.poll_with_epoch(c1, Some(bus.epoch()), 0, &cancel);
        assert_eq!(p_after["reset"], false);
        let evs = p_after["events"].as_array().unwrap();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0]["payload"]["probe"]["n"], 499);
    }

    #[test]
    fn console_burst_does_not_evict_state_events() {
        let bus = EventBus::new();
        let cancel = CancelToken::default();
        bus.emit("alert", json!({ "id": "a1", "message": "low ccu" }));
        // 500 console chunks stay inside the 600-slot console ring and do not touch the state ring.
        for i in 0..500 {
            bus.emit("console_output", json!({ "sessionName": "s1", "runId": "r1", "output": { "type": "stream", "text": format!("{i}\n") } }));
        }
        let p = bus.poll(0, 0, &cancel);
        assert_eq!(p["reset"], false);
        let evs = p["events"].as_array().unwrap();
        assert_eq!(evs.len(), 501);
        assert_eq!(evs[0]["type"], "alert");
    }
}
