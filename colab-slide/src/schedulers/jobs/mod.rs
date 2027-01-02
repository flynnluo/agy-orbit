//! Headless batch job pipeline with pre-allocation validation and force-stop cancellation safety.

use crate::schedulers::queue::QueueScheduler;
use crate::schedulers::short_id;
use crate::types::{abs_expand_path, normalize_candidates, now_ms};
use crate::util::format_iso_utc;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub(super) const ACTIVE_STATES: &[&str] = &["queued", "provisioning", "uploading", "executing", "downloading", "stopping"];
mod runner;

pub(super) const TERMINAL_STATES: &[&str] = &["completed", "failed", "cancelled"];
const MAX_JOB_LOGS: usize = 60;

pub struct JobCallbacks {
    pub queues: Arc<QueueScheduler>,
    pub upload: Arc<dyn Fn(&str, &str, &str) -> Value + Send + Sync>,
    pub execute_file: Arc<dyn Fn(&str, &str, &str, Option<Vec<String>>, Option<Map<String, Value>>, &str) -> Value + Send + Sync>,
    pub download: Arc<dyn Fn(&str, &str, &str, bool) -> Value + Send + Sync>,
    pub stop_session: Arc<dyn Fn(&str, &str) -> Value + Send + Sync>,
    pub interrupt_session: Arc<dyn Fn(&str) -> Value + Send + Sync>,
    pub on_update: Arc<dyn Fn(Value) + Send + Sync>,
    pub on_alert: Arc<dyn Fn(&str, &str, &str) + Send + Sync>,
    pub persist: Arc<dyn Fn(Vec<Value>) + Send + Sync>,
}

pub struct JobCreateOpts {
    pub script_path: String,
    pub args: Vec<String>,
    pub candidates: Vec<Value>,
    pub queue_mode: String,
    pub poll_interval_sec: i64,
    pub max_wait_min: i64,
    pub uploads: Vec<Value>,
    pub outputs: Vec<Value>,
    pub keep: bool,
    pub keep_on_error: bool,
    pub session_name: Option<String>,
    pub env_vars: Option<Map<String, Value>>,
}

pub(super) struct JobState {
    pub(super) jobs: HashMap<String, Value>,
    pub(super) closing: bool,
}

pub struct JobRunner {
    cb: Arc<JobCallbacks>,
    state: Arc<Mutex<JobState>>,
    cv: Arc<Condvar>,
}

impl JobRunner {
    pub fn new(cb: JobCallbacks) -> Arc<Self> {
        Arc::new(Self {
            cb: Arc::new(cb),
            state: Arc::new(Mutex::new(JobState {
                jobs: HashMap::new(),
                closing: false,
            })),
            cv: Arc::new(Condvar::new()),
        })
    }

    pub fn hydrate(&self, initial: &[Value]) {
        let now = now_ms();
        let (changed, snap) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.jobs.clear();
            let mut changed = false;
            for raw in initial {
                let Some(jid) = raw.get("jobId").and_then(Value::as_str).map(str::to_owned) else {
                    continue;
                };
                let mut j = raw.clone();
                let status = j.get("status").and_then(Value::as_str).unwrap_or("");
                if ACTIVE_STATES.contains(&status) {
                    // No runner thread survives a process restart: transition stale active jobs to failed
                    // so `has_active()` does not stay stuck true, while preserving any allocated endpoint for cleanup.
                    if let Some(obj) = j.as_object_mut() {
                        obj.insert("status".to_owned(), json!("failed"));
                        obj.insert("error".to_owned(), json!("Interrupted by gateway restart."));
                        obj.insert("finishedAt".to_owned(), json!(now));
                        obj.insert("updatedAt".to_owned(), json!(now));
                        if obj
                            .get("endpoint")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty())
                        {
                            obj.insert("pendingCleanup".to_owned(), json!(true));
                        }
                    }
                    changed = true;
                }
                st.jobs.insert(jid, j);
            }
            (changed, Self::list_locked(&st))
        };
        if changed {
            (self.cb.persist)(snap);
        }
    }

    pub(super) fn list_locked(st: &JobState) -> Vec<Value> {
        let mut items: Vec<Value> = st.jobs.values().cloned().collect();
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

    pub fn list_pending_cleanup(&self) -> Vec<Value> {
        self.list()
            .into_iter()
            .filter(|j| {
                j.get("pendingCleanup").and_then(Value::as_bool) == Some(true)
                    && j.get("endpoint").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
            })
            .collect()
    }

    pub fn get(&self, job_id: &str) -> Option<Value> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.jobs.get(job_id).cloned()
    }

    pub fn has_active(&self) -> bool {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.jobs
            .values()
            .any(|j| ACTIVE_STATES.contains(&j.get("status").and_then(Value::as_str).unwrap_or("")))
    }

    pub(super) fn push_log(job: &mut Value, line: &str) {
        let iso = format_iso_utc(crate::util::now_epoch());
        let hhmmss = iso.get(11..19).unwrap_or("00:00:00");
        if let Some(arr) = job.get_mut("logTail").and_then(Value::as_array_mut) {
            arr.push(json!(format!("[{hhmmss}] {line}")));
            if arr.len() > MAX_JOB_LOGS {
                let excess = arr.len() - MAX_JOB_LOGS;
                arr.drain(0..excess);
            }
        }
    }

    pub(super) fn emit_job(&self, job: Value, all: Vec<Value>) {
        (self.cb.persist)(all);
        (self.cb.on_update)(job);
        self.cv.notify_all();
    }

    pub(super) fn mutate_and_emit<F: FnOnce(&mut Value)>(&self, job_id: &str, f: F) -> Option<Value> {
        let (snap, all) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let j = st.jobs.get_mut(job_id)?;
            f(j);
            let snap = j.clone();
            (snap, Self::list_locked(&st))
        };
        self.emit_job(snap.clone(), all);
        Some(snap)
    }

    pub fn dismiss_cleanup(&self, job_id: &str) -> bool {
        let updated = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(j) = st.jobs.get_mut(job_id) else {
                return false;
            };
            if j.get("pendingCleanup").and_then(Value::as_bool) != Some(true) {
                return false;
            }
            j["pendingCleanup"] = json!(false);
            j["updatedAt"] = json!(now_ms());
            Some((j.clone(), Self::list_locked(&st)))
        };
        if let Some((snap, all)) = updated {
            self.emit_job(snap, all);
            true
        } else {
            false
        }
    }

    pub fn clear_cleanup_by_endpoint(&self, endpoint: &str) {
        let updates: Vec<Value> = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut changed = Vec::new();
            for j in st.jobs.values_mut() {
                if j.get("endpoint").and_then(Value::as_str) == Some(endpoint)
                    && j.get("pendingCleanup").and_then(Value::as_bool) == Some(true)
                {
                    j["pendingCleanup"] = json!(false);
                    j["updatedAt"] = json!(now_ms());
                    changed.push(j.clone());
                }
            }
            if !changed.is_empty() {
                let all = Self::list_locked(&st);
                drop(st);
                (self.cb.persist)(all);
                for c in &changed {
                    (self.cb.on_update)(c.clone());
                }
                self.cv.notify_all();
                return;
            }
            changed
        };
        let _ = updates;
    }

    pub fn create(self: &Arc<Self>, opts: JobCreateOpts) -> Result<Value, String> {
        let abs_script = abs_expand_path(&opts.script_path);
        if !abs_script.is_file() {
            return Err(format!(
                "Script file not found (aborted before allocating VM): {}",
                abs_script.display()
            ));
        }
        for up in &opts.uploads {
            if let Some(lp) = up.get("localPath").and_then(Value::as_str) {
                let abs_up = abs_expand_path(lp);
                if !abs_up.is_file() {
                    return Err(format!(
                        "Upload file not found (aborted before allocating VM): {}",
                        abs_up.display()
                    ));
                }
            }
        }

        let jid = short_id("job", 8);
        let sname = opts
            .session_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(40).collect::<String>())
            .unwrap_or_else(|| short_id("job", 6));
        let mut cands = normalize_candidates(Some(&Value::Array(opts.candidates)));
        if cands.is_empty() {
            cands = vec![json!({ "gpu": "T4" }), json!({ "cpu": true })];
        }
        let ts = now_ms();
        let job = json!({
            "jobId": jid,
            "sessionName": sname,
            "scriptPath": abs_script.to_string_lossy(),
            "args": opts.args,
            "candidates": cands,
            "queueMode": if opts.queue_mode == "queue" { "queue" } else { "fallback" },
            "uploads": opts.uploads,
            "outputs": opts.outputs,
            "keep": opts.keep,
            "keepOnError": opts.keep_on_error,
            "status": "queued",
            "createdAt": ts,
            "updatedAt": ts,
            "downloadedFiles": [],
            "savedImages": [],
            "logTail": [],
        });

        let all = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.jobs.insert(jid.clone(), job.clone());
            Self::list_locked(&st)
        };
        self.emit_job(job.clone(), all);

        let me = Arc::clone(self);
        let poll_iv = opts.poll_interval_sec;
        let max_w = opts.max_wait_min;
        let env_vars = opts.env_vars;
        let jid_bg = jid.clone();
        if let Err(err) = thread::Builder::new()
            .name(format!("cs-job-{jid}"))
            .spawn(move || me.run_job(&jid_bg, poll_iv, max_w, env_vars))
        {
            let (snap, all) = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let now = now_ms();
                let entry = st.jobs.get_mut(&jid).unwrap();
                entry["status"] = json!("failed");
                entry["error"] = json!(format!("Failed to spawn job worker thread: {err}"));
                entry["finishedAt"] = json!(now);
                entry["updatedAt"] = json!(now);
                (entry.clone(), Self::list_locked(&st))
            };
            self.emit_job(snap, all);
            return Err(format!("Failed to spawn job worker thread: {err}"));
        }
        Ok(job)
    }

    pub fn cancel(&self, job_id: &str) -> bool {
        let (qid_opt, run_sess_opt, snap, all) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(job) = st.jobs.get_mut(job_id) else {
                return false;
            };
            let status = job.get("status").and_then(Value::as_str).unwrap_or("");
            if TERMINAL_STATES.contains(&status) {
                return false;
            }
            let was_running = job.get("runId").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
                && matches!(status, "uploading" | "executing" | "downloading" | "stopping");
            let qid_opt = job.get("queueId").and_then(Value::as_str).map(str::to_owned);
            let run_sess = if job.get("runId").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
                job.get("sessionName").and_then(Value::as_str).map(str::to_owned)
            } else {
                None
            };
            job["status"] = json!("cancelled");
            let now = now_ms();
            job["finishedAt"] = json!(now);
            job["updatedAt"] = json!(now);
            Self::push_log(
                job,
                if was_running {
                    "Job cancelled by user; interrupting and releasing VM."
                } else {
                    "Job cancelled by user."
                },
            );
            (qid_opt, run_sess, job.clone(), Self::list_locked(&st))
        };
        if let Some(qid) = qid_opt {
            self.cb.queues.cancel(&qid, Some("job_cancelled"));
        }
        self.emit_job(snap, all);
        if let Some(sess) = run_sess_opt {
            let intr = Arc::clone(&self.cb.interrupt_session);
            thread::spawn(move || {
                let _ = intr(&sess);
            });
        }
        true
    }

    pub fn wait_for_terminal(
        &self,
        job_id: &str,
        timeout: Duration,
        cancel: Option<&crate::mcp_stdio::CancelToken>,
    ) -> Result<Value, String> {
        let deadline = Instant::now() + timeout;
        let _cguard = cancel.map(|c| c.register_condvar(&self.cv));
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let Some(j) = st.jobs.get(job_id) else {
                return Err(format!("Job not found: {job_id}"));
            };
            let status = j.get("status").and_then(Value::as_str).unwrap_or("");
            if TERMINAL_STATES.contains(&status)
                || st.closing
                || cancel.is_some_and(crate::mcp_stdio::CancelToken::is_cancelled)
            {
                return Ok(j.clone());
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(j.clone());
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
        self.cv.notify_all();
    }
}
