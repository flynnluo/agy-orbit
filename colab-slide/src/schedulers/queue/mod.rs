//! Thread-native candidate fallback/queue scheduler with race-safe late-alloc cancellation.

use crate::schedulers::short_id;
use crate::types::{format_candidate_label, normalize_candidates, now_ms, slug_alnum};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub(super) const ACTIVE_STATES: &[&str] = &["queued", "running", "paused_412"];
mod runner;

pub(super) const TERMINAL_OR_PAUSED: &[&str] = &["succeeded", "failed", "cancelled", "paused_412"];

pub struct QueueCallbacks {
    pub assign_once: Arc<dyn Fn(&str, &Value, Option<&[String]>, &str, Arc<AtomicBool>) -> Value + Send + Sync>,
    pub snapshot_endpoints: Arc<dyn Fn() -> Option<Vec<String>> + Send + Sync>,
    pub get_eligibility: Arc<dyn Fn() -> (Vec<String>, Vec<String>) + Send + Sync>,
    pub on_update: Arc<dyn Fn(Value) + Send + Sync>,
    pub on_allocated: Arc<dyn Fn(Value, Value) + Send + Sync>,
    pub on_late_allocated: Arc<dyn Fn(Value, Value, Option<Vec<String>>, String) + Send + Sync>,
    pub on_alert: Arc<dyn Fn(&str, &str, &str) + Send + Sync>,
    pub on_log: Arc<dyn Fn(&str, &str) + Send + Sync>,
    pub persist: Arc<dyn Fn(Vec<Value>) + Send + Sync>,
}

pub(super) struct QueueState {
    pub(super) tasks: HashMap<String, Value>,
    pub(super) cancel_flags: HashMap<String, Arc<AtomicBool>>,
    auto_suffix: HashMap<String, String>,
    pub(super) closing: bool,
}

pub struct QueueScheduler {
    cb: Arc<QueueCallbacks>,
    state: Arc<Mutex<QueueState>>,
    cv: Arc<Condvar>,
}

impl QueueScheduler {
    pub fn new(cb: QueueCallbacks) -> Arc<Self> {
        Arc::new(Self {
            cb: Arc::new(cb),
            state: Arc::new(Mutex::new(QueueState {
                tasks: HashMap::new(),
                cancel_flags: HashMap::new(),
                auto_suffix: HashMap::new(),
                closing: false,
            })),
            cv: Arc::new(Condvar::new()),
        })
    }

    pub(super) fn sleep_cancellable(&self, dur: Duration, flag: &AtomicBool) {
        let deadline = Instant::now() + dur;
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while !flag.load(Ordering::SeqCst) && !g.closing {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (next, _) = self.cv.wait_timeout(g, deadline - now).unwrap_or_else(|e| e.into_inner());
            g = next;
        }
    }

    pub fn hydrate(&self, initial: &[Value]) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.tasks.clear();
        for raw in initial {
            let mut t = raw.clone();
            let Some(obj) = t.as_object_mut() else {
                continue;
            };
            let status = obj.get("status").and_then(Value::as_str).unwrap_or("");
            if matches!(status, "queued" | "running") {
                obj.insert("status".to_owned(), json!("cancelled"));
                obj.insert("error".to_owned(), json!("interrupted_by_restart"));
                obj.remove("nextAttemptAt");
            }
            obj.remove("cancellingInFlight");
            if let Some(cands) = obj.get_mut("candidates").and_then(Value::as_array_mut) {
                for c in cands {
                    if c.get("status").and_then(Value::as_str) == Some("trying") {
                        if let Some(co) = c.as_object_mut() {
                            co.insert("status".to_owned(), json!("cancelled"));
                        }
                    }
                }
            }
            if let Some(qid) = obj.get("queueId").and_then(Value::as_str).map(str::to_owned) {
                st.tasks.insert(qid, t);
            }
        }
    }

    pub(super) fn list_locked(st: &QueueState) -> Vec<Value> {
        let mut items: Vec<Value> = st.tasks.values().cloned().collect();
        items.sort_by(|a, b| {
            let ta = a.get("createdAt").and_then(Value::as_u64).unwrap_or(0);
            let tb = b.get("createdAt").and_then(Value::as_u64).unwrap_or(0);
            tb.cmp(&ta)
        });
        items
    }

    pub fn list(&self) -> Vec<Value> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        Self::list_locked(&st)
    }

    pub fn get(&self, queue_id: &str) -> Option<Value> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.tasks.get(queue_id).cloned()
    }

    pub fn has_active(&self) -> bool {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.tasks
            .values()
            .any(|t| ACTIVE_STATES.contains(&t.get("status").and_then(Value::as_str).unwrap_or("")))
    }

    pub(super) fn emit_task(&self, task: Value, all: Vec<Value>) {
        (self.cb.persist)(all);
        (self.cb.on_update)(task);
        self.cv.notify_all();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn enqueue(
        self: &Arc<Self>,
        name: Option<&str>,
        candidates: &[Value],
        mode: &str,
        poll_interval_sec: i64,
        max_wait_min: i64,
        bound_job_id: Option<&str>,
        profile_meta: Option<Value>,
    ) -> Value {
        let qid = short_id("q", 8);
        let mut norm_cands = normalize_candidates(Some(&Value::Array(candidates.to_vec())));
        if norm_cands.is_empty() {
            norm_cands.push(json!({ "cpu": true }));
        }

        let (task, all) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let chosen = match name.map(str::trim).filter(|s| !s.is_empty()) {
                Some(custom) => custom.chars().take(40).collect::<String>(),
                None => {
                    let suffix = short_id("s", 4).trim_start_matches("s-").to_owned();
                    st.auto_suffix.insert(qid.clone(), suffix.clone());
                    let raw = if norm_cands.len() > 1 {
                        format!("colab-auto-{suffix}")
                    } else {
                        format!("colab-{}-{suffix}", slug_alnum(&format_candidate_label(&norm_cands[0])))
                    };
                    raw.chars().take(40).collect()
                }
            };
            let ts = now_ms();
            let cand_entries: Vec<Value> = norm_cands
                .iter()
                .map(|c| {
                    json!({
                        "label": format_candidate_label(c),
                        "candidate": c,
                        "status": "pending",
                        "attempts": 0,
                    })
                })
                .collect();
            let mut task = json!({
                "queueId": qid,
                "name": chosen,
                "mode": if mode == "queue" { "queue" } else { "fallback" },
                "status": "queued",
                "round": 0,
                "pollIntervalSec": poll_interval_sec.clamp(10, 300),
                "maxWaitMin": max_wait_min.clamp(1, 360),
                "createdAt": ts,
                "updatedAt": ts,
                "candidates": cand_entries,
            });
            if let Some(jid) = bound_job_id {
                task["boundJobId"] = json!(jid);
            }
            if let Some(pm) = profile_meta {
                task["profileMeta"] = pm;
            }
            st.tasks.insert(qid.clone(), task.clone());
            (task, Self::list_locked(&st))
        };

        self.emit_task(task.clone(), all);
        self.spawn(qid);
        task
    }

    pub fn resume(self: &Arc<Self>, queue_id: &str) -> Option<Value> {
        let (task, all) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let t = st.tasks.get_mut(queue_id)?;
            if t.get("status").and_then(Value::as_str) != Some("paused_412") {
                return None;
            }
            if let Some(obj) = t.as_object_mut() {
                obj.insert("status".to_owned(), json!("running"));
                obj.remove("error");
                obj.insert("updatedAt".to_owned(), json!(now_ms()));
            }
            let snap = t.clone();
            (snap, Self::list_locked(&st))
        };
        self.emit_task(task.clone(), all);
        self.spawn(queue_id.to_owned());
        Some(task)
    }

    pub fn cancel(&self, queue_id: &str, reason: Option<&str>) -> bool {
        let (task, all, has_trying) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let is_active = st
                .tasks
                .get(queue_id)
                .is_some_and(|t| ACTIVE_STATES.contains(&t.get("status").and_then(Value::as_str).unwrap_or("")));
            if !is_active {
                return false;
            }
            if let Some(flag) = st.cancel_flags.remove(queue_id) {
                flag.store(true, Ordering::SeqCst);
            }
            st.auto_suffix.remove(queue_id);
            let Some(t) = st.tasks.get_mut(queue_id) else {
                return false;
            };
            let mut has_trying = false;
            if let Some(cands) = t.get_mut("candidates").and_then(Value::as_array_mut) {
                for c in cands {
                    if c.get("status").and_then(Value::as_str) == Some("trying") {
                        has_trying = true;
                        if let Some(co) = c.as_object_mut() {
                            co.insert("status".to_owned(), json!("cancelled"));
                        }
                    }
                }
            }
            if let Some(obj) = t.as_object_mut() {
                obj.insert("status".to_owned(), json!("cancelled"));
                if let Some(r) = reason {
                    obj.insert("error".to_owned(), json!(r));
                }
                obj.remove("nextAttemptAt");
                if has_trying {
                    obj.insert("cancellingInFlight".to_owned(), json!(true));
                } else {
                    obj.remove("cancellingInFlight");
                }
                obj.insert("updatedAt".to_owned(), json!(now_ms()));
            }
            let snap = t.clone();
            (snap, Self::list_locked(&st), has_trying)
        };
        let suffix = reason.map(|r| format!(" ({r})")).unwrap_or_default();
        let inflight = if has_trying { " (assign_once still in flight)" } else { "" };
        (self.cb.on_log)("info", &format!("Queue {queue_id} cancelled{suffix}{inflight}"));
        self.emit_task(task, all);
        true
    }

    pub fn cancel_all(&self, reason: &str) {
        let qids: Vec<String> = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.tasks
                .iter()
                .filter(|(_, t)| ACTIVE_STATES.contains(&t.get("status").and_then(Value::as_str).unwrap_or("")))
                .map(|(k, _)| k.clone())
                .collect()
        };
        for qid in qids {
            self.cancel(&qid, Some(reason));
        }
    }

    pub fn wait_for_terminal(
        &self,
        queue_id: &str,
        timeout: Duration,
        cancel: Option<&crate::mcp_stdio::CancelToken>,
    ) -> Result<Value, String> {
        let deadline = Instant::now() + timeout;
        let _cguard = cancel.map(|c| c.register_condvar(&self.cv));
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let Some(t) = st.tasks.get(queue_id) else {
                return Err(format!("Queue task not found: {queue_id}"));
            };
            let status = t.get("status").and_then(Value::as_str).unwrap_or("");
            if TERMINAL_OR_PAUSED.contains(&status)
                || st.closing
                || cancel.is_some_and(crate::mcp_stdio::CancelToken::is_cancelled)
            {
                return Ok(t.clone());
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(t.clone());
            }
            let (next, _) = self
                .cv
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            st = next;
        }
    }

    pub fn shutdown(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.closing = true;
        for flag in st.cancel_flags.values() {
            flag.store(true, Ordering::SeqCst);
        }
        st.cancel_flags.clear();
        self.cv.notify_all();
    }

    fn spawn(self: &Arc<Self>, queue_id: String) {
        let me = Arc::clone(self);
        let qid_bg = queue_id.clone();
        if let Err(err) = thread::Builder::new()
            .name(format!("cs-queue-{queue_id}"))
            .spawn(move || me.run_task(&qid_bg))
        {
            self.mutate_and_emit(&queue_id, |_, t| {
                t["status"] = json!("failed");
                t["error"] = json!(format!("Failed to spawn queue thread: {err}"));
                t["updatedAt"] = json!(now_ms());
            });
        }
    }

    pub(super) fn mutate_and_emit<F: FnOnce(&mut QueueState, &mut Value)>(&self, queue_id: &str, f: F) -> Option<Value> {
        let (task, all) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut task = st.tasks.remove(queue_id)?;
            f(&mut st, &mut task);
            st.tasks.insert(queue_id.to_owned(), task.clone());
            (task, Self::list_locked(&st))
        };
        self.emit_task(task.clone(), all);
        Some(task)
    }
}
