//! Session manager, bounded event bus with delta coalescing, long-poll, and idle maintenance.

use crate::models::{get_cached_models, list_models_offline};
use crate::rpc_session::{CreateSessionOpts, EmitFn, PiRpcSession};
use crate::sessions::{
    assert_safe_session_path, delete_historical_session_file, list_historical_sessions,
    load_historical_session, LoadedHistoricalSession,
};
use crate::shared::{gen_id, now_ms};
use crate::types::{
    HistoricalSessionInfo, ModelInfo, PollResponse, RunResult, ServerEvent, SessionDetail,
    SessionMode, SessionSource, SessionStatus, SessionStatusSnapshot, SessionSummary,
};
use orbit_mcp::{CancelToken, RingEventLog};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const MAX_WARM_SESSIONS: usize = 5;
const IDLE_TTL_MS: i64 = 30 * 60 * 1000;
const VIEWER_HEARTBEAT_TTL_MS: i64 = 15 * 1000;
const DIALOG_AUTOCANCEL_GRACE_MS: i64 = 15 * 1000;
const EVENT_BUFFER_LIMIT: usize = 2000;
const MAINTENANCE_INTERVAL_MS: u64 = 5_000;
const STREAM_BATCH_WINDOW_MS: u64 = 16;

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
            .snapshot_since(cursor, |e| session_key.is_none_or(|sk| e.session_key == sk));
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

pub struct PiSessionManager {
    sessions: Arc<Mutex<HashMap<String, Arc<PiRpcSession>>>>,
    bus: Arc<EventBus>,
    last_viewer_poll_ms: Arc<AtomicI64>,
    shutting_down: Arc<AtomicBool>,
    maint_stop: Arc<(Mutex<bool>, Condvar)>,
    maint_handle: Mutex<Option<thread::JoinHandle<()>>>,
}

impl PiSessionManager {
    pub fn new() -> Arc<Self> {
        let sessions: Arc<Mutex<HashMap<String, Arc<PiRpcSession>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let bus = Arc::new(EventBus::new());
        let last_viewer_poll_ms = Arc::new(AtomicI64::new(0));
        let shutting_down = Arc::new(AtomicBool::new(false));
        let maint_stop = Arc::new((Mutex::new(false), Condvar::new()));

        let mgr = Arc::new(Self {
            sessions,
            bus,
            last_viewer_poll_ms,
            shutting_down,
            maint_stop: Arc::clone(&maint_stop),
            maint_handle: Mutex::new(None),
        });

        let weak = Arc::downgrade(&mgr);
        let handle = thread::spawn(move || {
            loop {
                {
                    let g = maint_stop.0.lock().unwrap_or_else(|e| e.into_inner());
                    if *g {
                        break;
                    }
                    let (g, _) = maint_stop
                        .1
                        .wait_timeout(g, Duration::from_millis(MAINTENANCE_INTERVAL_MS))
                        .unwrap_or_else(|e| e.into_inner());
                    if *g {
                        break;
                    }
                }
                let Some(m) = weak.upgrade() else {
                    break;
                };
                if m.shutting_down.load(Ordering::SeqCst) {
                    break;
                }
                m.run_maintenance();
            }
        });
        *mgr.maint_handle.lock().unwrap() = Some(handle);
        mgr
    }

    fn emit_fn(&self) -> EmitFn {
        let bus = Arc::clone(&self.bus);
        Arc::new(move |ev_type, sk, payload| {
            bus.emit(ev_type, sk, payload);
        })
    }

    fn is_viewer_active(&self) -> bool {
        let last = self.last_viewer_poll_ms.load(Ordering::Relaxed);
        last > 0 && now_ms() - last <= VIEWER_HEARTBEAT_TTL_MS
    }

    fn run_maintenance(&self) {
        let now = now_ms();
        let viewer_active = self.is_viewer_active();
        let list: Vec<Arc<PiRpcSession>> = self.sessions.lock().unwrap().values().cloned().collect();
        let mut to_close = Vec::new();
        for s in list {
            if !viewer_active {
                s.auto_cancel_stale_dialogs(DIALOG_AUTOCANCEL_GRACE_MS);
            }
            if !s.is_busy() && s.is_alive() && now - s.last_activity_at() > IDLE_TTL_MS {
                to_close.push(s.session_key.clone());
            }
        }
        for key in to_close {
            let _ = self.close_session(&key);
        }
    }

    fn enforce_warm_limit(&self) {
        let live: Vec<Arc<PiRpcSession>> = self
            .sessions
            .lock()
            .unwrap()
            .values()
            .filter(|s| s.is_alive())
            .cloned()
            .collect();
        if live.len() < MAX_WARM_SESSIONS {
            return;
        }
        let mut idle: Vec<Arc<PiRpcSession>> = live.into_iter().filter(|s| !s.is_busy()).collect();
        idle.sort_by_key(|s| s.last_activity_at());
        let mut excess = (self
            .sessions
            .lock()
            .unwrap()
            .values()
            .filter(|s| s.is_alive())
            .count()
            + 1)
            .saturating_sub(MAX_WARM_SESSIONS);
        for s in idle {
            if excess == 0 {
                break;
            }
            let _ = self.close_session(&s.session_key);
            excess = excess.saturating_sub(1);
        }
    }

    pub fn list_active_summaries(&self) -> Vec<SessionSummary> {
        let mut out: Vec<SessionSummary> = self
            .sessions
            .lock()
            .unwrap()
            .values()
            .map(|s| s.get_summary())
            .collect();
        out.sort_by(|a, b| b.last_activity_at.cmp(&a.last_activity_at));
        out
    }

    pub fn get_active_by_file_map(&self) -> HashMap<String, String> {
        let mut map = HashMap::new();
        for s in self.sessions.lock().unwrap().values() {
            if s.get_summary().status != SessionStatus::Closed {
                if let Some(fp) = s.session_file() {
                    map.insert(fp, s.session_key.clone());
                }
            }
        }
        map
    }

    pub fn list_historical(&self, limit: usize) -> Vec<HistoricalSessionInfo> {
        list_historical_sessions(limit, &self.get_active_by_file_map())
    }

    pub fn list_models(&self, force: bool) -> Vec<ModelInfo> {
        if !force {
            if let Some(cached) = get_cached_models() {
                return cached;
            }
        }
        let warm = self
            .sessions
            .lock()
            .unwrap()
            .values()
            .find(|s| s.is_alive() && s.get_summary().status != SessionStatus::Starting)
            .cloned();
        if let Some(s) = warm {
            if let Ok(models) = s.query_available_models() {
                if !models.is_empty() {
                    return models;
                }
            }
        }
        list_models_offline(force)
    }

    pub fn find_session(&self, id_or_key: &str) -> Option<Arc<PiRpcSession>> {
        let guard = self.sessions.lock().unwrap();
        if let Some(s) = guard.get(id_or_key) {
            return Some(Arc::clone(s));
        }
        guard.values().find(|s| s.session_id() == id_or_key).cloned()
    }

    fn reuse_active_session(
        &self,
        existing: Arc<PiRpcSession>,
        cwd: Option<&str>,
        mode: Option<SessionMode>,
        model: Option<&str>,
        thinking: Option<&str>,
        source: SessionSource,
    ) -> Result<Arc<PiRpcSession>, String> {
        if mode.is_some() && existing.mode() != mode {
            return Err(format!(
                "Session {} is already active in mode=\"{}\"; close it or start a new session to use mode=\"{}\".",
                existing.session_id(),
                existing.mode().map_or("default", SessionMode::as_str),
                mode.map_or("default", SessionMode::as_str),
            ));
        }
        if let Some(req_cwd) = cwd {
            let req_abs = std::fs::canonicalize(Path::new(req_cwd)).unwrap_or_else(|_| Path::new(req_cwd).to_path_buf());
            let cur_abs = std::fs::canonicalize(Path::new(&existing.cwd())).unwrap_or_else(|_| Path::new(&existing.cwd()).to_path_buf());
            if req_abs != cur_abs {
                existing.add_warning(&format!(
                    "Reused active session keeps cwd=\"{}\" (requested \"{req_cwd}\").",
                    existing.cwd()
                ));
            }
        }
        let origin = if source == SessionSource::Agent {
            crate::types::MessageOrigin::Agent
        } else {
            crate::types::MessageOrigin::Sidebar
        };
        if let Some(m) = model {
            existing.set_model(m, origin)?;
        }
        if let Some(t) = thinking {
            existing.set_thinking(t, origin)?;
        }
        Ok(existing)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_session(
        &self,
        session_id: Option<String>,
        session_file: Option<String>,
        name: Option<String>,
        cwd: Option<String>,
        mode: Option<SessionMode>,
        warnings: Vec<String>,
        model: Option<String>,
        thinking: Option<String>,
        source: SessionSource,
    ) -> Result<Arc<PiRpcSession>, String> {
        self.enforce_warm_limit();
        let session = PiRpcSession::new(CreateSessionOpts {
            session_key: Some(gen_id()),
            session_id,
            session_file,
            name,
            cwd,
            mode,
            warnings,
            model,
            thinking,
            source,
            emit: self.emit_fn(),
        });
        let key = session.session_key.clone();
        self.sessions.lock().unwrap().insert(key.clone(), Arc::clone(&session));
        self.bus.emit("session_added", &key, serde_json::to_value(session.get_summary()).unwrap_or(Value::Null));
        match session.start() {
            Ok(()) => Ok(session),
            Err(err) => {
                self.sessions.lock().unwrap().remove(&key);
                self.bus.emit("session_removed", &key, json!({ "sessionKey": key }));
                Err(err)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn get_or_start_session(
        &self,
        session_id: Option<String>,
        session_file: Option<String>,
        name: Option<String>,
        cwd: Option<String>,
        mode: Option<SessionMode>,
        warnings: Vec<String>,
        model: Option<String>,
        thinking: Option<String>,
        source: SessionSource,
    ) -> Result<Arc<PiRpcSession>, String> {
        if let Some(file) = session_file {
            let safe = assert_safe_session_path(&file)?;
            let existing = self
                .sessions
                .lock()
                .unwrap()
                .values()
                .find(|s| s.session_file().as_deref() == Some(safe.as_str()) && s.is_alive())
                .cloned();
            if let Some(ex) = existing {
                return self.reuse_active_session(ex, cwd.as_deref(), mode, model.as_deref(), thinking.as_deref(), source);
            }
            return self.spawn_session(None, Some(safe), name, cwd, mode, warnings, model, thinking, source);
        }
        if let Some(sid) = session_id.as_deref() {
            if let Some(ex) = self.find_session(sid).filter(|s| s.is_alive()) {
                return self.reuse_active_session(ex, cwd.as_deref(), mode, model.as_deref(), thinking.as_deref(), source);
            }
        }
        self.spawn_session(session_id, None, name, cwd, mode, warnings, model, thinking, source)
    }

    pub fn get_session_detail(&self, id_or_key: &str) -> Result<SessionDetail, String> {
        let s = self
            .find_session(id_or_key)
            .ok_or_else(|| format!("Active session not found: {id_or_key}"))?;
        Ok(s.get_detail())
    }

    pub fn get_historical_detail(&self, file_path: &str, max_items: usize) -> Result<LoadedHistoricalSession, String> {
        load_historical_session(file_path, max_items)
    }

    pub fn get_status_snapshots(&self, ids: Option<&[String]>) -> (usize, usize, Vec<SessionStatusSnapshot>, Vec<String>) {
        let all: Vec<Arc<PiRpcSession>> = self.sessions.lock().unwrap().values().cloned().collect();
        let warm_count = all.iter().filter(|s| s.is_alive()).count();
        let busy_count = all.iter().filter(|s| s.is_busy()).count();
        let mut missing = Vec::new();
        let mut targets = Vec::new();
        if let Some(ids) = ids.filter(|l| !l.is_empty()) {
            let mut seen = std::collections::HashSet::new();
            for id in ids {
                if let Some(found) = self.find_session(id) {
                    if seen.insert(found.session_key.clone()) {
                        targets.push(found);
                    }
                } else {
                    missing.push(id.clone());
                }
            }
        } else {
            targets = all;
            targets.sort_by_key(|s| std::cmp::Reverse(s.last_activity_at()));
        }
        let snaps = targets.into_iter().map(|s| s.get_status_snapshot()).collect();
        (warm_count, busy_count, snaps, missing)
    }

    pub fn close_session(&self, id_or_key: &str) -> (bool, bool, Option<String>, Option<String>) {
        let Some(session) = self.find_session(id_or_key) else {
            return (false, false, None, None);
        };
        let key = session.session_key.clone();
        let sid = session.session_id();
        let was_busy = session.is_busy();
        session.shutdown();
        self.sessions.lock().unwrap().remove(&key);
        self.bus.emit("session_removed", &key, json!({ "sessionKey": key }));
        (true, was_busy, Some(key), Some(sid))
    }

    pub fn delete_historical(&self, file_path: &str) -> Result<(String, &'static str), String> {
        let safe = assert_safe_session_path(file_path)?;
        let active = self
            .sessions
            .lock()
            .unwrap()
            .values()
            .find(|s| s.session_file().as_deref() == Some(safe.as_str()))
            .cloned();
        if let Some(s) = active {
            if s.is_busy() {
                return Err("Cannot delete a running session. Abort or wait for it to finish first.".to_owned());
            }
            let _ = self.close_session(&s.session_key);
        }
        delete_historical_session_file(&safe)
    }

    pub fn wait_for_run(
        &self,
        id_or_key: &str,
        run_id: Option<&str>,
        timeout_ms: u64,
        cancel: Option<&CancelToken>,
    ) -> Result<RunResult, String> {
        let s = self
            .find_session(id_or_key)
            .ok_or_else(|| format!("Session not found: {id_or_key}"))?;
        s.wait_for_run(run_id, timeout_ms, cancel)
    }

    pub fn poll_events(
        &self,
        cursor: u64,
        wait_ms: u64,
        session_key: Option<&str>,
        cancel: Option<&CancelToken>,
        client_sessions_seq: Option<u64>,
    ) -> PollResponse {
        self.last_viewer_poll_ms.store(now_ms(), Ordering::Relaxed);
        let clamped = wait_ms.min(20_000);
        let (imm, has_data, _) = self
            .bus
            .collect(cursor, session_key, client_sessions_seq, || self.list_active_summaries());
        if has_data || clamped == 0 || cancel.is_some_and(CancelToken::is_cancelled) {
            return imm;
        }

        let deadline = Instant::now() + Duration::from_millis(clamped);
        let mut wait_cursor = cursor;
        while Instant::now() < deadline {
            if cancel.is_some_and(CancelToken::is_cancelled) || self.shutting_down.load(Ordering::SeqCst) {
                break;
            }
            let remain = deadline.saturating_duration_since(Instant::now());
            self.bus
                .wait_for_change(wait_cursor, remain, cancel, Some(&self.shutting_down));
            let (snap, found, only_deltas) = self
                .bus
                .collect(cursor, session_key, client_sessions_seq, || self.list_active_summaries());
            if found {
                if only_deltas {
                    thread::sleep(Duration::from_millis(STREAM_BATCH_WINDOW_MS));
                }
                break;
            }
            wait_cursor = snap.cursor;
        }
        self.last_viewer_poll_ms.store(now_ms(), Ordering::Relaxed);
        self.bus
            .collect(cursor, session_key, client_sessions_seq, || self.list_active_summaries())
            .0
    }

    pub fn shutdown_all(&self) {
        if self.shutting_down.swap(true, Ordering::SeqCst) {
            return;
        }
        {
            let mut stop = self.maint_stop.0.lock().unwrap_or_else(|e| e.into_inner());
            *stop = true;
            self.maint_stop.1.notify_all();
        }
        self.bus.wake_all();
        if let Some(handle) = self.maint_handle.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
        let list: Vec<Arc<PiRpcSession>> = self.sessions.lock().unwrap().drain().map(|(_, s)| s).collect();
        for s in list {
            s.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
