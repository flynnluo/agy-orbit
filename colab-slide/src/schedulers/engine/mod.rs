//! Single Rust owner of Colab Slide state, schedulers, persistence, probes, notebooks, and events.

mod backend;
mod files;
mod sync;
mod ops;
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
    abs_expand_path, normalize_ccu_history, now_ms, redact_secrets, SlideSettings, UsageSnapshot,
    WebWatchState,
};
use crate::mcp_stdio::CancelToken;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    settings: SlideSettings,
    ccu_history: Vec<Value>,
    profiles: Vec<Value>,
    bindings: BTreeMap<String, Value>,
    usage: UsageSnapshot,
    diagnostics: Option<Value>,
    sessions: BTreeMap<String, Value>,
    orphans: Vec<Value>,
    probes: HashMap<String, Value>,
    alerts: Vec<Value>,
    assign_snapshots: HashMap<String, AssignSnapshot>,
    probe_in_flight: HashSet<String>,
    stop_in_flight: HashSet<String>,
    sync_epoch: u64,
    /// True once a control-plane session sync has succeeded at least once. Until then an absent session is
    /// "unknown", not "missing" (keep-alive must not drop saved state for sessions we simply haven't listed yet).
    sessions_synced: bool,
    control_in_flight: bool,
    probe_loop_in_flight: bool,
    last_probe_at: u64,
    last_low_ccu_alert_at: u64,
    auto_stop_triggered: bool,
    web_watch: Option<WebWatchState>,
    watch_cancel: Option<Arc<AtomicBool>>,
}

pub struct RuntimeEngine {
    pub store: Arc<SlideStore>,
    pub backend: Arc<dyn ColabBackend>,
    pub bus: Arc<EventBus>,
    state: Mutex<EngineState>,
    last_viewer_poll_at: AtomicU64,
    stopping: Arc<(Mutex<bool>, Condvar)>,
    watch_cv: (Mutex<u64>, Arc<Condvar>),
    ticker_join: Mutex<Option<thread::JoinHandle<()>>>,
    pub queues: Arc<QueueScheduler>,
    pub keep_alive: Arc<KeepAliveScheduler>,
    pub jobs: Arc<JobRunner>,
}

impl RuntimeEngine {
    pub fn new(store: Arc<SlideStore>, backend: Arc<dyn ColabBackend>, bus: Arc<EventBus>, start_loop: bool) -> Arc<Self> {
        let settings = SlideSettings::from_value(&store.load_settings());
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
                        .map(|e| {
                            let g = e.state.lock().unwrap_or_else(|x| x.into_inner());
                            match g.sessions.get(n) {
                                Some(s) => s.get("status").and_then(Value::as_str).unwrap_or("idle").to_owned(),
                                None if g.sessions_synced => "missing".to_owned(),
                                None => "unknown".to_owned(),
                            }
                        })
                        .unwrap_or_else(|| "unknown".to_owned())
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
                                g.settings.default_keep_alive_mode.clone(),
                                g.settings.default_keep_alive_interval_min,
                                g.settings.default_keep_alive_max_hours,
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
                            (g.usage.eligible_gpus.clone(), g.usage.eligible_tpus.clone())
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
                    usage: UsageSnapshot::empty(),
                    diagnostics: None,
                    sessions: BTreeMap::new(),
                    orphans: Vec::new(),
                    probes: HashMap::new(),
                    alerts: Vec::new(),
                    assign_snapshots: HashMap::new(),
                    probe_in_flight: HashSet::new(),
                    stop_in_flight: HashSet::new(),
                    sync_epoch: 0,
                    sessions_synced: false,
                    control_in_flight: false,
                    probe_loop_in_flight: false,
                    last_probe_at: 0,
                    last_low_ccu_alert_at: 0,
                    auto_stop_triggered: false,
                    web_watch: None,
                    watch_cancel: None,
                }),
                last_viewer_poll_at: AtomicU64::new(0),
                stopping: Arc::new((Mutex::new(false), Condvar::new())),
                watch_cv: (Mutex::new(0), Arc::new(Condvar::new())),
                ticker_join: Mutex::new(None),
                queues,
                keep_alive,
                jobs,
            }
        });

        engine.keep_alive.hydrate(&saved_ka);
        engine.queues.hydrate(&saved_queues);
        engine.jobs.hydrate(&saved_jobs);
        for j in engine.jobs.list_pending_cleanup() {
            if let Some(ep) = j.get("endpoint").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                let jid = j.get("jobId").and_then(Value::as_str).unwrap_or("?");
                engine.push_alert(
                    "warning",
                    "pending_cleanup_job",
                    &format!("Previous job '{jid}' exited before stopping VM ({ep})."),
                );
            }
        }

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
                            let iv = st.settings.probe_interval_sec;
                            (iv > 0 && now.saturating_sub(st.last_probe_at) >= iv * 1000, !st.sessions.is_empty())
                        };
                        if should_probe && has_sessions {
                            let e = Arc::clone(&me);
                            thread::spawn(move || e.probe_all_sessions());
                        }
                    }
                    if tick_count % 3 == 0 {
                        let viewer_active = now.saturating_sub(me.last_viewer_poll_at.load(Ordering::Relaxed)) < 35_000;
                        let last_sampled = {
                            let st = me.state.lock().unwrap_or_else(|e| e.into_inner());
                            st.usage.sampled_at.unwrap_or(0)
                        };
                        // Only poll control plane once a viewer is actively open (lazy startup).
                        if viewer_active && now.saturating_sub(last_sampled) >= 15_000 {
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
        if let Ok(st) = self.state.lock() {
            if let Some(flag) = &st.watch_cancel {
                flag.store(true, Ordering::SeqCst);
            }
        }
        self.notify_watch();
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
        if let Some(name) = raw.get("name").and_then(Value::as_str) {
            if !name.is_empty() {
                self.keep_alive.ensure_default_enabled(name);
            }
        }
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

    /// Direct single-session enriched lookup without building a full overview snapshot.
    pub fn get_session(&self, name: &str) -> Option<Value> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.sessions.get(name).map(|s| self.enrich_session_locked(&st, s))
    }

    /// Fire-and-forget control-plane refresh (deduplicated internally by `control_in_flight`).
    pub fn trigger_background_refresh(self: &Arc<Self>) {
        let me = Arc::clone(self);
        let _ = thread::Builder::new().name("cs-bg-refresh".to_owned()).spawn(move || {
            let _ = me.refresh_control_plane();
        });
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
            "usage": st.usage.to_value(),
            "ccuHistory": normalize_ccu_history(&st.ccu_history, Some(240)),
            "sessions": sessions,
            "orphans": st.orphans,
            "queues": self.queues.list(),
            "jobs": self.jobs.list(),
            "pendingCleanupJobs": self.jobs.list_pending_cleanup(),
            "profiles": st.profiles,
            "settings": st.settings.to_value(),
            "diagnostics": st.diagnostics,
            "alerts": alerts_tail,
            "webWatch": st.web_watch.as_ref().map(WebWatchState::to_value),
            "eventCursor": self.bus.cursor(),
            "eventEpoch": self.bus.epoch(),
            "serverTime": now_ms(),
        })
    }

    pub(super) fn notify_watch(&self) {
        let (lock, cv) = &self.watch_cv;
        if let Ok(mut g) = lock.lock() {
            *g = g.wrapping_add(1);
            cv.notify_all();
        }
    }

}
