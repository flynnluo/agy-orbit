//! Single Rust owner of Colab Slide state, schedulers, persistence, probes, notebooks, and events.

mod backend;
mod files;
mod sync;
#[cfg(test)]
mod tests;

pub use backend::ShimBackend;

use crate::event_bus::EventBus;
use crate::notebook::{apply_cell_outputs_and_write, extract_title, parse_ipynb_text};
use crate::schedulers::jobs::{JobCallbacks, JobRunner};
use crate::schedulers::keepalive::{KeepAliveCallbacks, KeepAliveScheduler};
use crate::schedulers::queue::{QueueCallbacks, QueueScheduler};
use crate::schedulers::{short_id, ColabBackend};
use crate::store::SlideStore;
use crate::types::{
    abs_expand_path, normalize_ccu_history, normalize_settings_patch, now_ms, redact_secrets,
};
use orbit_mcp::CancelToken;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

const MAX_ALERTS: usize = 30;
const ASSIGN_TIMEOUT_SEC: u64 = 90;

struct AssignSnapshot {
    before_endpoints: HashSet<String>,
    pre_owners: HashMap<String, String>,
}

struct EngineState {
    settings: Value,
    ccu_history: Vec<Value>,
    profiles: Vec<Value>,
    bindings: BTreeMap<String, Value>,
    usage: Value,
    diagnostics: Option<Value>,
    sessions: BTreeMap<String, Value>,
    orphans: Vec<Value>,
    probes: HashMap<String, Value>,
    alerts: Vec<Value>,
    assign_snapshots: HashMap<String, AssignSnapshot>,
    probe_in_flight: HashSet<String>,
    stop_in_flight: HashSet<String>,
    sync_epoch: u64,
    control_in_flight: bool,
    probe_loop_in_flight: bool,
    last_probe_at: u64,
    last_low_ccu_alert_at: u64,
    auto_stop_triggered: bool,
}

pub struct RuntimeEngine {
    pub store: Arc<SlideStore>,
    pub backend: Arc<dyn ColabBackend>,
    pub bus: Arc<EventBus>,
    state: Mutex<EngineState>,
    last_viewer_poll_at: AtomicU64,
    stopping: Arc<(Mutex<bool>, Condvar)>,
    ticker_join: Mutex<Option<thread::JoinHandle<()>>>,
    pub queues: Arc<QueueScheduler>,
    pub keep_alive: Arc<KeepAliveScheduler>,
    pub jobs: Arc<JobRunner>,
}

impl RuntimeEngine {
    pub fn new(store: Arc<SlideStore>, backend: Arc<dyn ColabBackend>, bus: Arc<EventBus>, start_loop: bool) -> Arc<Self> {
        let settings = store.load_settings();
        let ccu_history = store.load_ccu_history();
        let profiles = store.load_profiles();
        let bindings = store.load_bindings();
        let saved_ka = store.load_keepalive();
        let saved_queues = store.load_queues();
        let saved_jobs = store.load_jobs();

        // Placeholder weak-wired construction using Arc::new_cyclic.
        let engine = Arc::new_cyclic(|weak: &std::sync::Weak<Self>| {
            let w1 = weak.clone();
            let w2 = weak.clone();
            let w3 = weak.clone();
            let w4 = weak.clone();
            let w5 = weak.clone();
            let w6 = weak.clone();
            let bus_ka = Arc::clone(&bus);
            let store_ka = Arc::clone(&store);
            let keep_alive = KeepAliveScheduler::new(KeepAliveCallbacks {
                get_session_status: Arc::new(move |n| {
                    w1.upgrade()
                        .and_then(|e| e.state.lock().ok().and_then(|g| g.sessions.get(n)?.get("status")?.as_str().map(str::to_owned)))
                        .unwrap_or_else(|| "missing".to_owned())
                }),
                ping: Arc::new(move |n, mode| {
                    w2.upgrade()
                        .map(|e| e.keepalive_ping(n, mode))
                        .unwrap_or_else(|| json!({ "ok": false, "error": "engine stopped" }))
                }),
                stop_session: Arc::new(move |n, r| {
                    w3.upgrade()
                        .map(|e| e.stop_session(Some(n), None, r))
                        .unwrap_or_else(|| json!({ "ok": false, "error": "engine stopped" }))
                }),
                get_defaults: Arc::new(move || {
                    w4.upgrade()
                        .map(|e| {
                            let g = e.state.lock().unwrap_or_else(|x| x.into_inner());
                            (
                                g.settings.get("defaultKeepAliveMode").and_then(Value::as_str).unwrap_or("kernel").to_owned(),
                                g.settings.get("defaultKeepAliveIntervalMin").and_then(Value::as_i64).unwrap_or(10),
                                g.settings.get("defaultKeepAliveMaxHours").and_then(Value::as_f64).unwrap_or(4.0),
                            )
                        })
                        .unwrap_or_else(|| ("kernel".to_owned(), 10, 4.0))
                }),
                on_update: Arc::new(move |n, st| {
                    if let Some(e) = w5.upgrade() {
                        if let Ok(mut g) = e.state.lock() {
                            if let Some(s) = g.sessions.get_mut(n) {
                                s["keepAlive"] = st.clone();
                            }
                        }
                    }
                    bus_ka.emit("keepalive_updated", json!({ "sessionName": n, "keepAlive": st }));
                }),
                on_alert: Arc::new(move |lvl, code, msg| {
                    if let Some(e) = w6.upgrade() {
                        e.push_alert(lvl, code, msg);
                    }
                }),
                persist: Arc::new(move |all| store_ka.save_keepalive(&all)),
            });

            let qa1 = weak.clone();
            let qa2 = weak.clone();
            let qa3 = weak.clone();
            let qa4 = weak.clone();
            let qa5 = weak.clone();
            let qa6 = weak.clone();
            let bus_q = Arc::clone(&bus);
            let store_q_log = Arc::clone(&store);
            let store_q_save = Arc::clone(&store);
            let queues = QueueScheduler::new(QueueCallbacks {
                assign_once: Arc::new(move |name, cand, before, nbh, flag| {
                    qa1.upgrade()
                        .map(|e| e.assign_once_guarded(name, cand, before, nbh, flag, Duration::from_secs(ASSIGN_TIMEOUT_SEC)))
                        .unwrap_or_else(|| json!({ "ok": false, "errorKind": "other", "error": "engine stopped" }))
                }),
                snapshot_endpoints: Arc::new(move || {
                    qa2.upgrade().and_then(|e| {
                        let res = e.backend.list_endpoints();
                        if res.get("ok").and_then(Value::as_bool) == Some(true) {
                            res.get("endpoints").and_then(Value::as_array).map(|a| {
                                a.iter().filter_map(Value::as_str).map(str::to_owned).collect()
                            })
                        } else {
                            None
                        }
                    })
                }),
                get_eligibility: Arc::new(move || {
                    qa3.upgrade()
                        .map(|e| {
                            let g = e.state.lock().unwrap_or_else(|x| x.into_inner());
                            let gpus = g.usage.get("eligibleGpus").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
                            let tpus = g.usage.get("eligibleTpus").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
                            (gpus, tpus)
                        })
                        .unwrap_or_default()
                }),
                on_update: Arc::new(move |q| bus_q.emit("queue_updated", q)),
                on_allocated: Arc::new(move |task, sess| {
                    if let Some(e) = qa4.upgrade() {
                        e.on_queue_allocated(&task, sess);
                    }
                }),
                on_late_allocated: Arc::new(move |task, sess, before, nbh| {
                    if let Some(e) = qa5.upgrade() {
                        e.on_late_allocated(&task, sess, before, &nbh, "queue_cancelled_late_alloc");
                    }
                }),
                on_alert: Arc::new(move |lvl, code, msg| {
                    if let Some(e) = qa6.upgrade() {
                        e.push_alert(lvl, code, msg);
                    }
                }),
                on_log: Arc::new(move |lvl, msg| store_q_log.append_log(lvl, "queue", msg)),
                persist: Arc::new(move |all| store_q_save.save_queues(&all)),
            });

            let jb1 = weak.clone();
            let jb2 = weak.clone();
            let jb3 = weak.clone();
            let jb4 = weak.clone();
            let jb5 = weak.clone();
            let jb6 = weak.clone();
            let bus_j = Arc::clone(&bus);
            let store_j = Arc::clone(&store);
            let jobs = JobRunner::new(JobCallbacks {
                queues: Arc::clone(&queues),
                upload: Arc::new(move |s, l, r| {
                    jb1.upgrade()
                        .map(|e| e.backend.files_upload(s, l, r))
                        .unwrap_or_else(|| json!({ "ok": false, "error": "engine stopped" }))
                }),
                execute_file: Arc::new(move |s, run_id, fp, argv, env, origin| {
                    jb2.upgrade()
                        .map(|e| e.execute_run(s, Some(run_id), None, Some(fp), None, argv, env, origin, None, true, true, None))
                        .unwrap_or_else(|| json!({ "ok": false, "error": "engine stopped" }))
                }),
                download: Arc::new(move |s, rp, lp, tg| {
                    jb3.upgrade()
                        .map(|e| {
                            if tg {
                                e.pack_and_download_dir(s, rp, lp)
                            } else {
                                e.backend.files_download(s, rp, lp)
                            }
                        })
                        .unwrap_or_else(|| json!({ "ok": false, "error": "engine stopped" }))
                }),
                stop_session: Arc::new(move |n, r| {
                    jb4.upgrade()
                        .map(|e| e.stop_session(Some(n), None, r))
                        .unwrap_or_else(|| json!({ "ok": false, "error": "engine stopped" }))
                }),
                interrupt_session: Arc::new(move |n| {
                    jb5.upgrade()
                        .map(|e| e.backend.interrupt(n))
                        .unwrap_or_else(|| json!({ "ok": false, "error": "engine stopped" }))
                }),
                on_update: Arc::new(move |j| bus_j.emit("job_updated", j)),
                on_alert: Arc::new(move |lvl, code, msg| {
                    if let Some(e) = jb6.upgrade() {
                        e.push_alert(lvl, code, msg);
                    }
                }),
                persist: Arc::new(move |all| store_j.save_jobs(&all)),
            });

            Self {
                store: Arc::clone(&store),
                backend: Arc::clone(&backend),
                bus: Arc::clone(&bus),
                state: Mutex::new(EngineState {
                    settings,
                    ccu_history,
                    profiles,
                    bindings,
                    usage: json!({ "ok": false }),
                    diagnostics: None,
                    sessions: BTreeMap::new(),
                    orphans: Vec::new(),
                    probes: HashMap::new(),
                    alerts: Vec::new(),
                    assign_snapshots: HashMap::new(),
                    probe_in_flight: HashSet::new(),
                    stop_in_flight: HashSet::new(),
                    sync_epoch: 0,
                    control_in_flight: false,
                    probe_loop_in_flight: false,
                    last_probe_at: 0,
                    last_low_ccu_alert_at: 0,
                    auto_stop_triggered: false,
                }),
                last_viewer_poll_at: AtomicU64::new(now_ms()),
                stopping: Arc::new((Mutex::new(false), Condvar::new())),
                ticker_join: Mutex::new(None),
                queues,
                keep_alive,
                jobs,
            }
        });

        engine.keep_alive.hydrate(&saved_ka);
        engine.queues.hydrate(&saved_queues);
        for j in &saved_jobs {
            if j.get("pendingCleanup").and_then(Value::as_bool) == Some(true) {
                if let Some(ep) = j.get("endpoint").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    let jid = j.get("jobId").and_then(Value::as_str).unwrap_or("?");
                    engine.push_alert(
                        "warning",
                        "pending_cleanup_job",
                        &format!("Previous job '{jid}' exited before stopping VM ({ep})."),
                    );
                }
            }
        }
        engine.jobs.hydrate(&saved_jobs);

        if start_loop {
            engine.start_ticker();
        }
        engine
    }

    pub fn start_ticker(self: &Arc<Self>) {
        let mut slot = self.ticker_join.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return;
        }
        let me = Arc::clone(self);
        let stop = Arc::clone(&self.stopping);
        let handle = thread::Builder::new()
            .name("cs-ticker".to_owned())
            .spawn(move || {
                let mut tick_count = 0u64;
                loop {
                    let (lock, cv) = &*stop;
                    let g = lock.lock().unwrap_or_else(|e| e.into_inner());
                    if *g {
                        break;
                    }
                    let (g, _) = cv
                        .wait_timeout(g, Duration::from_secs(5))
                        .unwrap_or_else(|e| e.into_inner());
                    if *g {
                        break;
                    }
                    drop(g);

                    tick_count += 1;
                    let now = now_ms();
                    if tick_count % 3 == 0 {
                        let ka = Arc::clone(&me.keep_alive);
                        thread::spawn(move || ka.tick());
                    }
                    if tick_count % 2 == 0 {
                        let (should_probe, has_sessions) = {
                            let st = me.state.lock().unwrap_or_else(|e| e.into_inner());
                            let iv = st.settings.get("probeIntervalSec").and_then(Value::as_u64).unwrap_or(60);
                            (iv > 0 && now.saturating_sub(st.last_probe_at) >= iv * 1000, !st.sessions.is_empty())
                        };
                        if should_probe && has_sessions {
                            let e = Arc::clone(&me);
                            thread::spawn(move || e.probe_all_sessions());
                        }
                    }
                    if tick_count % 3 == 0 {
                        let viewer_active = now.saturating_sub(me.last_viewer_poll_at.load(Ordering::Relaxed)) < 35_000;
                        let active_work = me.has_active_work();
                        let gap = if viewer_active { 15_000 } else if active_work { 60_000 } else { 300_000 };
                        let last_sampled = {
                            let st = me.state.lock().unwrap_or_else(|e| e.into_inner());
                            st.usage.get("sampledAt").and_then(Value::as_u64).unwrap_or(0)
                        };
                        // Only poll control plane once user or backend has been touched (lazy startup).
                        if viewer_active && now.saturating_sub(last_sampled) >= gap {
                            let e = Arc::clone(&me);
                            thread::spawn(move || {
                                let _ = e.refresh_control_plane();
                            });
                        }
                    }
                }
            })
            .ok();
        *slot = handle;
    }

    pub fn shutdown(&self) {
        {
            let (lock, cv) = &*self.stopping;
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            *g = true;
            cv.notify_all();
        }
        self.queues.shutdown();
        self.jobs.shutdown();
        if let Some(handle) = self.ticker_join.lock().ok().and_then(|mut g| g.take()) {
            let _ = handle.join();
        }
    }

    pub fn touch_viewer(&self) {
        self.last_viewer_poll_at.store(now_ms(), Ordering::Relaxed);
    }

    fn has_active_work(&self) -> bool {
        let has_sess = self.state.lock().ok().is_some_and(|g| !g.sessions.is_empty());
        has_sess || self.queues.has_active() || self.jobs.has_active()
    }

    pub fn on_runtime_event(&self, event_type: &str, data: Value) {
        if event_type == "exec_event" {
            let name = data.get("sessionName").and_then(Value::as_str).unwrap_or("");
            let evt = data.get("event").and_then(Value::as_str).unwrap_or("");
            if !name.is_empty() {
                let updated = {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.sessions.get_mut(name).and_then(|s| match evt {
                        "started" => {
                            s["status"] = json!("busy");
                            s["running"] = data.get("label").cloned().unwrap_or_else(|| json!("exec"));
                            s["activeRunId"] = data.get("runId").cloned().unwrap_or(Value::Null);
                            Some(s.clone())
                        }
                        "finished" | "error" => {
                            s["status"] = json!("idle");
                            s["running"] = Value::Null;
                            s["activeRunId"] = Value::Null;
                            Some(s.clone())
                        }
                        _ => None,
                    })
                };
                if let Some(s) = updated {
                    self.bus.emit("session_updated", s);
                }
                if evt == "finished" {
                    self.keep_alive.record_activity(name, "exec");
                }
            }
        }
        self.bus.handle_runtime_event(event_type, data);
    }

    pub fn push_alert(&self, level: &str, code: &str, message: &str) {
        let alert = json!({
            "id": short_id("al", 8),
            "level": level,
            "code": code,
            "message": redact_secrets(message),
            "timestamp": now_ms(),
        });
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.alerts.push(alert.clone());
            if st.alerts.len() > MAX_ALERTS {
                let drop_n = st.alerts.len() - MAX_ALERTS;
                st.alerts.drain(0..drop_n);
            }
        }
        let log_lvl = match level {
            "error" => "error",
            "warning" => "warn",
            _ => "info",
        };
        self.store.append_log(log_lvl, code, message);
        self.bus.emit("alert", alert);
    }

    fn enrich_session_locked(&self, st: &EngineState, raw: &Value) -> Value {
        let mut out = raw.clone();
        let name = out.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
        if let Some(probe) = st.probes.get(&name) {
            out["probe"] = probe.clone();
        }
        if let Some(ka) = self.keep_alive.get(&name) {
            out["keepAlive"] = ka;
        }
        if let Some(b) = st.bindings.get(&name) {
            out["notebookBinding"] = b.clone();
        }
        out
    }

    fn upsert_session(&self, raw: Value) {
        let enriched = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let enriched = self.enrich_session_locked(&st, &raw);
            if let Some(name) = enriched.get("name").and_then(Value::as_str).map(str::to_owned) {
                st.sessions.insert(name, enriched.clone());
            }
            enriched
        };
        self.bus.emit("session_updated", enriched);
    }

    pub fn get_overview(&self, refresh: bool) -> Value {
        if refresh {
            let _ = self.refresh_control_plane();
        }
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let sessions: Vec<Value> = st
            .sessions
            .values()
            .map(|s| self.enrich_session_locked(&st, s))
            .collect();
        let alerts_tail = if st.alerts.len() > 15 {
            st.alerts[st.alerts.len() - 15..].to_vec()
        } else {
            st.alerts.clone()
        };
        json!({
            "usage": st.usage,
            "ccuHistory": normalize_ccu_history(&st.ccu_history, Some(240)),
            "sessions": sessions,
            "orphans": st.orphans,
            "queues": self.queues.list(),
            "jobs": self.jobs.list(),
            "pendingCleanupJobs": self.jobs.list_pending_cleanup(),
            "profiles": st.profiles,
            "settings": st.settings,
            "diagnostics": st.diagnostics,
            "alerts": alerts_tail,
            "serverTime": now_ms(),
        })
    }

    fn clear_session_binding(&self, name: &str) {
        let save = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.bindings.remove(name).map(|_| st.bindings.clone())
        };
        if let Some(all) = save {
            self.store.save_bindings(&all);
        }
    }

    pub fn stop_session(&self, name: Option<&str>, endpoint: Option<&str>, reason: &str) -> Value {
        let key = name.or(endpoint).unwrap_or("").to_owned();
        if !key.is_empty() {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !st.stop_in_flight.insert(key.clone()) {
                return json!({ "ok": false, "skipped": true, "reason": "stop_in_flight" });
            }
            st.sync_epoch += 1;
        } else if let Ok(mut st) = self.state.lock() {
            st.sync_epoch += 1;
        }

        let res = self.backend.stop_session(name, endpoint, reason);
        let ok = res.get("ok").and_then(Value::as_bool) == Some(true);
        if ok {
            let (cleared, orphans_snap) = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let mut cleared = HashSet::new();
                if let Some(n) = name {
                    cleared.insert(n.to_owned());
                }
                if let Some(ep) = endpoint {
                    for (sn, sv) in &st.sessions {
                        if sv.get("endpoint").and_then(Value::as_str) == Some(ep) {
                            cleared.insert(sn.clone());
                        }
                    }
                    st.orphans.retain(|o| o.get("endpoint").and_then(Value::as_str) != Some(ep));
                }
                for cn in &cleared {
                    st.sessions.remove(cn);
                    st.probes.remove(cn);
                }
                if !key.is_empty() {
                    st.stop_in_flight.remove(&key);
                }
                (cleared, st.orphans.clone())
            };
            for cn in cleared {
                self.keep_alive.remove_session(&cn);
                self.clear_session_binding(&cn);
                self.bus.handle_runtime_event("session_removed", json!({ "name": cn }));
            }
            if let Some(ep) = endpoint {
                self.jobs.clear_cleanup_by_endpoint(ep);
                self.bus.emit("overview_updated", json!({ "orphans": orphans_snap, "serverTime": now_ms() }));
            }
            if let Some(ep) = res.get("endpoint").and_then(Value::as_str) {
                self.jobs.clear_cleanup_by_endpoint(ep);
            }
            self.store.append_log(
                "info",
                "session",
                &format!(
                    "Stopped name={} endpoint={} reason={reason}",
                    name.unwrap_or("-"),
                    res.get("endpoint").and_then(Value::as_str).or(endpoint).unwrap_or("-"),
                ),
            );
        } else {
            if !key.is_empty() {
                if let Ok(mut st) = self.state.lock() {
                    st.stop_in_flight.remove(&key);
                }
            }
            self.store.append_log(
                "warn",
                "session",
                &format!(
                    "Stop failed name={} endpoint={} reason={reason}: {}",
                    name.unwrap_or("-"),
                    endpoint.unwrap_or("-"),
                    res.get("error").and_then(Value::as_str).unwrap_or("unknown"),
                ),
            );
        }
        res
    }

    pub fn stop_all(&self, reason: &str) -> Value {
        let (sess_names, orphan_eps): (Vec<String>, Vec<String>) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.sync_epoch += 1;
            (
                st.sessions.keys().cloned().collect(),
                st.orphans
                    .iter()
                    .filter_map(|o| o.get("endpoint").and_then(Value::as_str).map(str::to_owned))
                    .collect(),
            )
        };
        let mut stopped = Vec::new();
        let mut errors = Vec::new();
        for n in sess_names {
            let r = self.stop_session(Some(&n), None, reason);
            if r.get("ok").and_then(Value::as_bool) == Some(true) {
                stopped.push(n);
            } else {
                errors.push(r.get("error").and_then(Value::as_str).unwrap_or("error").to_owned());
            }
        }
        for ep in orphan_eps {
            let r = self.stop_session(None, Some(&ep), reason);
            if r.get("ok").and_then(Value::as_bool) == Some(true) {
                stopped.push(ep);
            } else {
                errors.push(r.get("error").and_then(Value::as_str).unwrap_or("error").to_owned());
            }
        }
        if errors.is_empty() {
            if let Ok(mut st) = self.state.lock() {
                st.orphans.clear();
            }
        }
        self.store.append_log(
            if errors.is_empty() { "info" } else { "warn" },
            "session",
            &format!("stop_all reason={reason} stopped={} errors={}", stopped.len(), errors.len()),
        );
        json!({ "ok": errors.is_empty(), "stopped": stopped, "errors": errors })
    }

    pub fn adopt_orphan(&self, endpoint: &str, name: Option<&str>) -> Value {
        if let Ok(mut st) = self.state.lock() {
            st.sync_epoch += 1;
        }
        let res = self.backend.adopt_orphan(endpoint, name);
        if res.get("ok").and_then(Value::as_bool) == Some(true) {
            if let Some(sess) = res.get("session").filter(|v| v.is_object()).cloned() {
                let orphans_snap = {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.orphans.retain(|o| o.get("endpoint").and_then(Value::as_str) != Some(endpoint));
                    st.orphans.clone()
                };
                self.upsert_session(sess);
                self.bus.emit("overview_updated", json!({ "orphans": orphans_snap, "serverTime": now_ms() }));
            }
        }
        res
    }

    #[allow(clippy::too_many_arguments)]
    pub fn execute_run(
        &self,
        session_name: &str,
        run_id: Option<&str>,
        code: Option<&str>,
        file_path: Option<&str>,
        cell_id: Option<&str>,
        argv: Option<Vec<String>>,
        env_vars: Option<Map<String, Value>>,
        origin: &str,
        timeout_sec: Option<f64>,
        output_notebook: bool,
        log_history: bool,
        cancel: Option<&CancelToken>,
    ) -> Value {
        let rid = run_id
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| short_id("run", 8));
        let abs_fp = file_path.map(abs_expand_path);

        // Parse .ipynb in pure Rust (zero `nbformat` dependency on Python side).
        let (ipynb_cells, ipynb_path_opt) = if let Some(ref p) = abs_fp {
            if p.to_string_lossy().to_ascii_lowercase().ends_with(".ipynb") {
                match fs::read_to_string(p).and_then(|raw| parse_ipynb_text(&raw).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))) {
                    Ok(nb) => {
                        let cells: Vec<Value> = nb
                            .get("cells")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .enumerate()
                                    .filter_map(|(i, c)| {
                                        if c.get("type").and_then(Value::as_str) != Some("code") {
                                            return None;
                                        }
                                        let src = c.get("source").and_then(Value::as_str).unwrap_or("");
                                        if src.trim().is_empty() {
                                            return None;
                                        }
                                        Some(json!({
                                            "cellIndex": i,
                                            "title": extract_title(src, i),
                                            "code": src,
                                        }))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        (Some(cells), Some(p.clone()))
                    }
                    Err(e) => {
                        return json!({ "ok": false, "runId": rid, "error": format!("Failed to read notebook {}: {e}", p.display()) });
                    }
                }
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        let mut params = json!({
            "name": session_name,
            "runId": rid,
            "code": code,
            "filePath": abs_fp.as_ref().map(|p| p.to_string_lossy().into_owned()),
            "cellId": cell_id,
            "origin": origin,
            "envVars": env_vars,
            "argv": argv,
            "timeoutSec": timeout_sec,
            "saveImagesDir": self.store.images_dir.to_string_lossy(),
            "logHistory": log_history,
        });
        if let Some(cells) = ipynb_cells {
            params["cells"] = Value::Array(cells);
        }

        let mut res = self.backend.execute(params, cancel);
        if output_notebook {
            if let Some(ref ip_path) = ipynb_path_opt {
                if let Some(cell_outs) = res.get("cellOutputs").and_then(Value::as_array) {
                    if let Ok(written) = apply_cell_outputs_and_write(ip_path, cell_outs) {
                        res["outputNotebook"] = json!(written);
                    }
                }
            }
        }
        res
    }

    pub fn upsert_profile(&self, raw: &Map<String, Value>) -> Result<Value, String> {
        let prof = self.store.upsert_profile(raw)?;
        let all = self.store.load_profiles();
        if let Ok(mut st) = self.state.lock() {
            st.profiles = all.clone();
        }
        self.bus.emit("profile_updated", json!({ "profiles": all }));
        Ok(prof)
    }

    pub fn delete_profile(&self, identifier: &str) -> bool {
        let ok = self.store.delete_profile(identifier);
        if ok {
            let all = self.store.load_profiles();
            if let Ok(mut st) = self.state.lock() {
                st.profiles = all.clone();
            }
            self.bus.emit("profile_updated", json!({ "profiles": all }));
        }
        ok
    }

    pub fn update_settings(&self, patch: &Map<String, Value>) -> Value {
        let (nxt, auth, pub_api) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let nxt = normalize_settings_patch(&st.settings, patch);
            st.settings = nxt.clone();
            (
                nxt.clone(),
                nxt.get("authProvider").and_then(Value::as_str).unwrap_or("oauth2").to_owned(),
                nxt.get("publicApi").and_then(Value::as_bool),
            )
        };
        self.store.save_settings(&nxt);
        let _ = self.backend.configure(&auth, pub_api);
        self.bus.emit("settings_updated", nxt.clone());
        nxt
    }

    pub fn refresh_diagnostics(&self, check_tokeninfo: bool) -> Value {
        let mut res = self.backend.diagnostics(check_tokeninfo);
        res["checkedAt"] = json!(now_ms());
        if let Ok(mut st) = self.state.lock() {
            st.diagnostics = Some(res.clone());
        }
        self.bus.emit("diagnostics_updated", res.clone());
        res
    }

    pub fn resolve_profile(&self, profile_ref: Option<&str>) -> Option<Value> {
        let r = profile_ref.filter(|s| !s.trim().is_empty())?;
        self.store.find_profile(r)
    }

    pub fn list_profiles(&self) -> Vec<Value> {
        self.state.lock().map(|g| g.profiles.clone()).unwrap_or_default()
    }

    pub fn is_session_alive(&self, name: &str) -> bool {
        self.state.lock().ok().is_some_and(|g| g.sessions.contains_key(name))
    }

    pub fn active_session_names(&self) -> Vec<String> {
        self.state.lock().map(|g| g.sessions.keys().cloned().collect()).unwrap_or_default()
    }
}
