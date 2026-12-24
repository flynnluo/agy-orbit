//! Thread-native candidate fallback/queue scheduler with race-safe late-alloc cancellation.

use crate::schedulers::{jitter_factor, short_id};
use crate::types::{format_candidate_label, normalize_candidates, now_ms, redact_secrets, slug_alnum};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const ACTIVE_STATES: &[&str] = &["queued", "running", "paused_412"];
const TERMINAL_OR_PAUSED: &[&str] = &["succeeded", "failed", "cancelled", "paused_412"];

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

struct QueueState {
    tasks: HashMap<String, Value>,
    cancel_flags: HashMap<String, Arc<AtomicBool>>,
    auto_suffix: HashMap<String, String>,
    closing: bool,
}

pub struct QueueScheduler {
    cb: Arc<QueueCallbacks>,
    state: Arc<Mutex<QueueState>>,
    cv: Arc<Condvar>,
    sleep_override: Option<Arc<dyn Fn(Duration, &AtomicBool) + Send + Sync>>,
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
            sleep_override: None,
        })
    }

    fn sleep_cancellable(&self, dur: Duration, flag: &AtomicBool) {
        if let Some(ref custom) = self.sleep_override {
            custom(dur, flag);
            return;
        }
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

    fn list_locked(st: &QueueState) -> Vec<Value> {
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

    fn emit_task(&self, task: Value, all: Vec<Value>) {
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
            let t = st.tasks.get_mut(queue_id).expect("checked active");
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

    pub fn wait_for_terminal(&self, queue_id: &str, timeout: Duration) -> Result<Value, String> {
        let deadline = Instant::now() + timeout;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let Some(t) = st.tasks.get(queue_id) else {
                return Err(format!("Queue task not found: {queue_id}"));
            };
            let status = t.get("status").and_then(Value::as_str).unwrap_or("");
            if TERMINAL_OR_PAUSED.contains(&status) || st.closing {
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
        thread::Builder::new()
            .name(format!("cs-queue-{queue_id}"))
            .spawn(move || me.run_task(&queue_id))
            .ok();
    }

    fn mutate_and_emit<F: FnOnce(&mut QueueState, &mut Value)>(&self, queue_id: &str, f: F) -> Option<Value> {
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

    fn run_task(self: &Arc<Self>, queue_id: &str) {
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (created_at, max_wait_min, poll_interval_sec, mode, task_name) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.closing || !st.tasks.contains_key(queue_id) {
                return;
            }
            st.cancel_flags.insert(queue_id.to_owned(), Arc::clone(&cancel_flag));
            let t = st.tasks.get_mut(queue_id).expect("checked exists");
            if let Some(obj) = t.as_object_mut() {
                obj.insert("status".to_owned(), json!("running"));
                obj.remove("nextAttemptAt");
                obj.insert("updatedAt".to_owned(), json!(now_ms()));
            }
            let snap = t.clone();
            let all = Self::list_locked(&st);
            let created = snap.get("createdAt").and_then(Value::as_u64).unwrap_or_else(now_ms);
            let max_w = snap.get("maxWaitMin").and_then(Value::as_u64).unwrap_or(60);
            let poll_s = snap.get("pollIntervalSec").and_then(Value::as_u64).unwrap_or(45);
            let mode = snap.get("mode").and_then(Value::as_str).unwrap_or("fallback").to_owned();
            let name = snap.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
            drop(st);
            self.emit_task(snap, all);
            (created, max_w, poll_s, mode, name)
        };

        let deadline_ms = created_at.saturating_add(max_wait_min.saturating_mul(60_000));
        let mut other_err_streak: HashMap<String, u32> = HashMap::new();
        (self.cb.on_log)("info", &format!("Queue {queue_id} started (name={task_name}, mode={mode})"));

        while !cancel_flag.load(Ordering::SeqCst) {
            let round = self
                .mutate_and_emit(queue_id, |_, t| {
                    let r = t.get("round").and_then(Value::as_u64).unwrap_or(0) + 1;
                    t["round"] = json!(r);
                })
                .and_then(|t| t.get("round").and_then(Value::as_u64))
                .unwrap_or(1);

            let mut eligible_remaining = 0i64;
            let mut hit_429 = false;
            let before_endpoints = (self.cb.snapshot_endpoints)();
            let (elig_gpus, elig_tpus) = (self.cb.get_eligibility)();

            let cand_count = self
                .get(queue_id)
                .and_then(|t| t.get("candidates").and_then(Value::as_array).map(Vec::len))
                .unwrap_or(0);

            for idx in 0..cand_count {
                if cancel_flag.load(Ordering::SeqCst) {
                    self.cleanup_flag(queue_id, &cancel_flag);
                    return;
                }
                let Some(entry) = self
                    .get(queue_id)
                    .and_then(|t| t.get("candidates")?.get(idx).cloned())
                else {
                    continue;
                };
                let status = entry.get("status").and_then(Value::as_str).unwrap_or("");
                if matches!(status, "skipped_400" | "skipped_ineligible" | "invalid") {
                    continue;
                }
                let cand = entry.get("candidate").cloned().unwrap_or_else(|| json!({}));
                let label = entry.get("label").and_then(Value::as_str).unwrap_or("CPU").to_owned();

                if let Some(gpu) = cand.get("gpu").and_then(Value::as_str) {
                    let gup = gpu.to_ascii_uppercase();
                    if !elig_gpus.is_empty() && !elig_gpus.iter().any(|x| x == &gup) {
                        self.mutate_and_emit(queue_id, |_, t| {
                            if let Some(c) = t.get_mut("candidates").and_then(|a| a.get_mut(idx)) {
                                c["status"] = json!("skipped_ineligible");
                                c["lastError"] = json!(format!("Account eligibleGpus ({}) excludes {gup}.", elig_gpus.join(",")));
                            }
                            t["updatedAt"] = json!(now_ms());
                        });
                        continue;
                    }
                }
                if let Some(tpu) = cand.get("tpu").and_then(Value::as_str) {
                    let tup = tpu.to_ascii_uppercase();
                    if !elig_tpus.is_empty() && !elig_tpus.iter().any(|x| x == &tup) {
                        self.mutate_and_emit(queue_id, |_, t| {
                            if let Some(c) = t.get_mut("candidates").and_then(|a| a.get_mut(idx)) {
                                c["status"] = json!("skipped_ineligible");
                                c["lastError"] = json!(format!("Account eligibleTpus ({}) excludes {tup}.", elig_tpus.join(",")));
                            }
                            t["updatedAt"] = json!(now_ms());
                        });
                        continue;
                    }
                }

                eligible_remaining += 1;
                let started_at = now_ms();
                let attempt_name = {
                    let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    match st.auto_suffix.get(queue_id) {
                        Some(suf) => format!("colab-{}-{suf}", slug_alnum(&label)).chars().take(40).collect(),
                        None => task_name.clone(),
                    }
                };
                self.mutate_and_emit(queue_id, |_, t| {
                    if let Some(c) = t.get_mut("candidates").and_then(|a| a.get_mut(idx)) {
                        c["status"] = json!("trying");
                        let att = c.get("attempts").and_then(Value::as_u64).unwrap_or(0) + 1;
                        c["attempts"] = json!(att);
                        c["attemptedAt"] = json!(started_at);
                    }
                    t["updatedAt"] = json!(started_at);
                });

                let nbh_key = format!("{queue_id}:{label}");
                let res = (self.cb.assign_once)(
                    &attempt_name,
                    &cand,
                    before_endpoints.as_deref(),
                    &nbh_key,
                    Arc::clone(&cancel_flag),
                );
                let dur_ms = now_ms().saturating_sub(started_at);

                // Race-safe late cancellation handling: assign_once returned after cancel fired.
                if cancel_flag.load(Ordering::SeqCst) {
                    let ok = res.get("ok").and_then(Value::as_bool) == Some(true);
                    let sess_opt = res.get("session").filter(|v| v.is_object()).cloned();
                    let task_snap = self
                        .mutate_and_emit(queue_id, |_, t| {
                            if let Some(obj) = t.as_object_mut() {
                                obj.remove("cancellingInFlight");
                                obj.insert("updatedAt".to_owned(), json!(now_ms()));
                            }
                            if let Some(c) = t.get_mut("candidates").and_then(|a| a.get_mut(idx)) {
                                c["durationMs"] = json!(dur_ms);
                                if let Some(hs) = res.get("status").and_then(Value::as_i64) {
                                    c["httpStatus"] = json!(hs);
                                }
                                if ok && sess_opt.is_some() {
                                    c["lastError"] = json!("Allocated late after cancel; triggered auto-stop.");
                                } else {
                                    let err = res.get("error").and_then(Value::as_str).unwrap_or("");
                                    c["lastError"] = json!(if err.is_empty() {
                                        "Cancelled in flight.".to_owned()
                                    } else {
                                        format!("Cancelled in flight ({err})")
                                    });
                                }
                            }
                        })
                        .unwrap_or_else(|| json!({ "queueId": queue_id, "name": attempt_name }));
                    if ok {
                        if let Some(sess) = sess_opt {
                            (self.cb.on_log)(
                                "warn",
                                &format!("Queue {queue_id} late-allocated {} ({}) in {dur_ms}ms; triggering auto-stop.",
                                    sess.get("hardwareLabel").and_then(Value::as_str).unwrap_or("?"),
                                    sess.get("endpoint").and_then(Value::as_str).unwrap_or("?")),
                            );
                            (self.cb.on_late_allocated)(task_snap, sess, before_endpoints, nbh_key);
                        }
                    } else {
                        let kind = res.get("errorKind").and_then(Value::as_str).unwrap_or("other");
                        (self.cb.on_log)(
                            "info",
                            &format!("Queue {queue_id} cancelled in-flight {label} settled ({kind}) in {dur_ms}ms"),
                        );
                    }
                    self.cleanup_flag(queue_id, &cancel_flag);
                    return;
                }

                let ok = res.get("ok").and_then(Value::as_bool) == Some(true);
                if ok {
                    if let Some(sess) = res.get("session").filter(|v| v.is_object()).cloned() {
                        other_err_streak.remove(&nbh_key);
                        let sess_name = sess.get("name").and_then(Value::as_str).unwrap_or(&attempt_name).to_owned();
                        let hw = sess.get("hardwareLabel").and_then(Value::as_str).unwrap_or("?").to_owned();
                        let warn = res.get("warning").cloned();
                        let task_snap = self
                            .mutate_and_emit(queue_id, |st, t| {
                                st.auto_suffix.remove(queue_id);
                                if let Some(c) = t.get_mut("candidates").and_then(|a| a.get_mut(idx)) {
                                    c["durationMs"] = json!(dur_ms);
                                    if let Some(hs) = res.get("status").and_then(Value::as_i64) {
                                        c["httpStatus"] = json!(hs);
                                    }
                                    c["status"] = json!("allocated");
                                    if let Some(co) = c.as_object_mut() {
                                        co.remove("lastError");
                                    }
                                }
                                if let Some(obj) = t.as_object_mut() {
                                    obj.insert("name".to_owned(), json!(sess_name));
                                    obj.insert("status".to_owned(), json!("succeeded"));
                                    obj.insert("allocatedSession".to_owned(), sess.clone());
                                    if let Some(w) = warn.filter(|v| !v.is_null()) {
                                        obj.insert("warning".to_owned(), w);
                                    }
                                    obj.remove("nextAttemptAt");
                                    obj.insert("updatedAt".to_owned(), json!(now_ms()));
                                }
                            })
                            .unwrap_or_else(|| json!({ "queueId": queue_id }));
                        (self.cb.on_log)("info", &format!("Queue {queue_id} allocated {hw} as '{sess_name}' in {dur_ms}ms"));
                        (self.cb.on_allocated)(task_snap, sess);
                        self.cleanup_flag(queue_id, &cancel_flag);
                        return;
                    }
                }

                let kind = res.get("errorKind").and_then(Value::as_str).unwrap_or("other").to_owned();
                if kind != "other" {
                    other_err_streak.remove(&nbh_key);
                }
                let err_msg = redact_secrets(res.get("error").and_then(Value::as_str).unwrap_or("Allocation failed."));
                (self.cb.on_log)("warn", &format!("Queue {queue_id} {label} failed ({kind}) in {dur_ms}ms: {err_msg}"));

                let http_status = res.get("status").and_then(Value::as_i64);
                match kind.as_str() {
                    "ineligible_400" => {
                        eligible_remaining -= 1;
                        self.mutate_and_emit(queue_id, |_, t| {
                            if let Some(c) = t.get_mut("candidates").and_then(|a| a.get_mut(idx)) {
                                c["durationMs"] = json!(dur_ms);
                                if let Some(hs) = http_status { c["httpStatus"] = json!(hs); }
                                c["status"] = json!("skipped_400");
                                c["lastError"] = json!(err_msg);
                            }
                            t["updatedAt"] = json!(now_ms());
                        });
                    }
                    "invalid" => {
                        eligible_remaining -= 1;
                        self.mutate_and_emit(queue_id, |_, t| {
                            if let Some(c) = t.get_mut("candidates").and_then(|a| a.get_mut(idx)) {
                                c["durationMs"] = json!(dur_ms);
                                if let Some(hs) = http_status { c["httpStatus"] = json!(hs); }
                                c["status"] = json!("invalid");
                                c["lastError"] = json!(err_msg);
                            }
                            t["updatedAt"] = json!(now_ms());
                        });
                    }
                    "rate_limit_429" => {
                        hit_429 = true;
                        self.mutate_and_emit(queue_id, |_, t| {
                            if let Some(c) = t.get_mut("candidates").and_then(|a| a.get_mut(idx)) {
                                c["durationMs"] = json!(dur_ms);
                                if let Some(hs) = http_status { c["httpStatus"] = json!(hs); }
                                c["status"] = json!("rate_limit_429");
                                c["lastError"] = json!(err_msg);
                            }
                            t["updatedAt"] = json!(now_ms());
                        });
                    }
                    "limit_412" => {
                        let msg = if err_msg.is_empty() { "HTTP 412: too many active sessions.".to_owned() } else { err_msg };
                        self.mutate_and_emit(queue_id, |_, t| {
                            if let Some(c) = t.get_mut("candidates").and_then(|a| a.get_mut(idx)) {
                                c["durationMs"] = json!(dur_ms);
                                if let Some(hs) = http_status { c["httpStatus"] = json!(hs); }
                                c["status"] = json!("limit_412");
                                c["lastError"] = json!(msg);
                            }
                            if let Some(obj) = t.as_object_mut() {
                                obj.insert("status".to_owned(), json!("paused_412"));
                                obj.insert("error".to_owned(), json!(msg));
                                obj.remove("nextAttemptAt");
                                obj.insert("updatedAt".to_owned(), json!(now_ms()));
                            }
                        });
                        (self.cb.on_alert)("warning", "queue_paused_412", &format!("Queue '{task_name}' paused on {label} (HTTP 412)."));
                        self.cleanup_flag(queue_id, &cancel_flag);
                        return;
                    }
                    "auth" => {
                        let msg = if err_msg.is_empty() { "Authentication failed.".to_owned() } else { err_msg };
                        self.mutate_and_emit(queue_id, |st, t| {
                            st.auto_suffix.remove(queue_id);
                            if let Some(c) = t.get_mut("candidates").and_then(|a| a.get_mut(idx)) {
                                c["durationMs"] = json!(dur_ms);
                                if let Some(hs) = http_status { c["httpStatus"] = json!(hs); }
                                c["lastError"] = json!(msg);
                            }
                            t["status"] = json!("failed");
                            t["error"] = json!(msg);
                            t["updatedAt"] = json!(now_ms());
                        });
                        (self.cb.on_alert)("error", "queue_auth_error", &format!("Queue '{task_name}' stopped: {msg}"));
                        self.cleanup_flag(queue_id, &cancel_flag);
                        return;
                    }
                    _ => {
                        let streak = if kind == "other" {
                            let c = other_err_streak.entry(nbh_key.clone()).or_insert(0);
                            *c += 1;
                            *c
                        } else {
                            0
                        };
                        let stop_invalid = kind == "other" && streak >= 3;
                        if stop_invalid {
                            eligible_remaining -= 1;
                        }
                        self.mutate_and_emit(queue_id, |_, t| {
                            if let Some(c) = t.get_mut("candidates").and_then(|a| a.get_mut(idx)) {
                                c["durationMs"] = json!(dur_ms);
                                if let Some(hs) = http_status { c["httpStatus"] = json!(hs); }
                                if stop_invalid {
                                    c["status"] = json!("invalid");
                                    c["lastError"] = json!(format!("{err_msg} (stopped after {streak} consecutive errors)"));
                                } else {
                                    c["status"] = json!("transient_failed");
                                    c["lastError"] = json!(err_msg);
                                }
                            }
                            t["updatedAt"] = json!(now_ms());
                        });
                    }
                }
            }

            if eligible_remaining <= 0 {
                self.mutate_and_emit(queue_id, |st, t| {
                    st.auto_suffix.remove(queue_id);
                    t["status"] = json!("failed");
                    t["error"] = json!("All candidate accelerators were ineligible (HTTP 400) or invalid.");
                    t["updatedAt"] = json!(now_ms());
                });
                self.cleanup_flag(queue_id, &cancel_flag);
                return;
            }

            if mode == "fallback" {
                self.mutate_and_emit(queue_id, |st, t| {
                    st.auto_suffix.remove(queue_id);
                    let summary = t
                        .get("candidates")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .map(|c| {
                                    let lbl = c.get("label").and_then(Value::as_str).unwrap_or("?");
                                    let cst = c.get("status").and_then(Value::as_str).unwrap_or("?");
                                    match c.get("lastError").and_then(Value::as_str) {
                                        Some(e) if !e.is_empty() => format!("{lbl}: {cst} ({e})"),
                                        _ => format!("{lbl}: {cst}"),
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join("; ")
                        })
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "No candidate accelerator could be allocated.".to_owned());
                    t["status"] = json!("failed");
                    t["error"] = json!(summary);
                    t["updatedAt"] = json!(now_ms());
                });
                self.cleanup_flag(queue_id, &cancel_flag);
                return;
            }

            let now = now_ms();
            if now >= deadline_ms {
                self.mutate_and_emit(queue_id, |st, t| {
                    st.auto_suffix.remove(queue_id);
                    if let Some(obj) = t.as_object_mut() {
                        obj.insert("status".to_owned(), json!("failed"));
                        obj.insert("error".to_owned(), json!(format!("Queue timed out after {max_wait_min} minute(s).")));
                        obj.remove("nextAttemptAt");
                        obj.insert("updatedAt".to_owned(), json!(now));
                    }
                });
                self.cleanup_flag(queue_id, &cancel_flag);
                return;
            }

            let exp = 2u64.pow((round.saturating_sub(1) as u32).min(2)).min(3);
            let mut base_ms = (poll_interval_sec * 1000 * exp).min(180_000);
            if hit_429 {
                base_ms = (base_ms * 2).max(120_000).min(300_000);
            }
            let wait_ms = ((base_ms as f64) * jitter_factor()).round() as u64;
            let clamped = wait_ms.min(deadline_ms.saturating_sub(now).max(1_000));
            self.mutate_and_emit(queue_id, |_, t| {
                t["nextAttemptAt"] = json!(now + clamped);
                t["updatedAt"] = json!(now);
            });
            self.sleep_cancellable(Duration::from_millis(clamped), &cancel_flag);
        }

        self.cleanup_flag(queue_id, &cancel_flag);
    }

    fn cleanup_flag(&self, queue_id: &str, flag: &Arc<AtomicBool>) {
        if let Ok(mut st) = self.state.lock() {
            if st.cancel_flags.get(queue_id).is_some_and(|cur| Arc::ptr_eq(cur, flag)) {
                st.cancel_flags.remove(queue_id);
            }
        }
    }
}
