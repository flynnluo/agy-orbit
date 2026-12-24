//! Headless batch job pipeline with pre-allocation validation and force-stop cancellation safety.

use crate::schedulers::queue::QueueScheduler;
use crate::schedulers::short_id;
use crate::types::{abs_expand_path, normalize_candidates, now_ms, redact_secrets};
use orbit_agy::time::format_iso_utc;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const ACTIVE_STATES: &[&str] = &["queued", "provisioning", "uploading", "executing", "downloading", "stopping"];
const TERMINAL_STATES: &[&str] = &["completed", "failed", "cancelled"];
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

struct JobState {
    jobs: HashMap<String, Value>,
    closing: bool,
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
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.jobs.clear();
        for raw in initial {
            if let Some(jid) = raw.get("jobId").and_then(Value::as_str).map(str::to_owned) {
                st.jobs.insert(jid, raw.clone());
            }
        }
    }

    fn list_locked(st: &JobState) -> Vec<Value> {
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

    fn push_log(job: &mut Value, line: &str) {
        let iso = format_iso_utc(orbit_agy::time::now_epoch());
        let hhmmss = iso.get(11..19).unwrap_or("00:00:00");
        if let Some(arr) = job.get_mut("logTail").and_then(Value::as_array_mut) {
            arr.push(json!(format!("[{hhmmss}] {line}")));
            if arr.len() > MAX_JOB_LOGS {
                let excess = arr.len() - MAX_JOB_LOGS;
                arr.drain(0..excess);
            }
        }
    }

    fn emit_job(&self, job: Value, all: Vec<Value>) {
        (self.cb.persist)(all);
        (self.cb.on_update)(job);
        self.cv.notify_all();
    }

    fn mutate_and_emit<F: FnOnce(&mut Value)>(&self, job_id: &str, f: F) -> Option<Value> {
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
        thread::Builder::new()
            .name(format!("cs-job-{jid}"))
            .spawn(move || me.run_job(&jid, poll_iv, max_w, env_vars))
            .ok();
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

    pub fn wait_for_terminal(&self, job_id: &str, timeout: Duration) -> Result<Value, String> {
        let deadline = Instant::now() + timeout;
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let Some(j) = st.jobs.get(job_id) else {
                return Err(format!("Job not found: {job_id}"));
            };
            let status = j.get("status").and_then(Value::as_str).unwrap_or("");
            if TERMINAL_STATES.contains(&status) || st.closing {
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

    fn is_cancelled(&self, job_id: &str) -> bool {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.jobs
            .get(job_id)
            .and_then(|j| j.get("status"))
            .and_then(Value::as_str)
            == Some("cancelled")
    }

    fn run_job(&self, job_id: &str, poll_interval_sec: i64, max_wait_min: i64, env_vars: Option<Map<String, Value>>) {
        let Some(initial) = self.get(job_id) else {
            return;
        };
        let sname = initial.get("sessionName").and_then(Value::as_str).unwrap_or("").to_owned();
        let script_path = initial.get("scriptPath").and_then(Value::as_str).unwrap_or("").to_owned();
        let qmode = initial.get("queueMode").and_then(Value::as_str).unwrap_or("fallback").to_owned();
        let cands = initial.get("candidates").and_then(Value::as_array).cloned().unwrap_or_default();
        let uploads = initial.get("uploads").and_then(Value::as_array).cloned().unwrap_or_default();
        let outputs = initial.get("outputs").and_then(Value::as_array).cloned().unwrap_or_default();
        let args: Vec<String> = initial
            .get("args")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default();
        let keep = initial.get("keep").and_then(Value::as_bool) == Some(true);
        let keep_on_error = initial.get("keepOnError").and_then(Value::as_bool) == Some(true);

        let mut allocated: Option<Value> = None;
        let mut failed = false;
        let mut error_msg: Option<String> = None;

        let step_res: Result<(), String> = (|| {
            self.mutate_and_emit(job_id, |j| {
                j["status"] = json!("provisioning");
                Self::push_log(j, &format!("Queueing runtime ({qmode}) for {script_path}..."));
            });
            let q = self.cb.queues.enqueue(
                Some(&sname),
                &cands,
                &qmode,
                poll_interval_sec,
                max_wait_min,
                Some(job_id),
                None,
            );
            let qid = q.get("queueId").and_then(Value::as_str).unwrap_or("").to_owned();
            self.mutate_and_emit(job_id, |j| {
                j["queueId"] = json!(qid);
            });

            let final_q = self
                .cb
                .queues
                .wait_for_terminal(&qid, Duration::from_secs(6 * 3600))?;
            let q_status = final_q.get("status").and_then(Value::as_str).unwrap_or("");
            if matches!(q_status, "running" | "queued") {
                self.cb.queues.cancel(&qid, Some("job_wait_timeout"));
            }
            // Capture allocated BEFORE checking cancellation so cleanup ALWAYS stops a billed VM.
            if q_status == "succeeded" {
                if let Some(sess) = final_q.get("allocatedSession").filter(|v| v.is_object()).cloned() {
                    let ep = sess.get("endpoint").and_then(Value::as_str).unwrap_or("").to_owned();
                    allocated = Some(sess);
                    self.mutate_and_emit(job_id, |j| {
                        j["endpoint"] = json!(ep);
                        j["pendingCleanup"] = json!(true);
                    });
                }
            }
            if self.is_cancelled(job_id) {
                return Ok(());
            }
            let Some(ref alloc) = allocated else {
                let err = final_q
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Provisioning did not succeed ({q_status})."));
                return Err(err);
            };
            let alloc_name = alloc.get("name").and_then(Value::as_str).unwrap_or(&sname).to_owned();
            let hw = alloc.get("hardwareLabel").and_then(Value::as_str).unwrap_or("?").to_owned();
            let sh = alloc.get("shapeLabel").and_then(Value::as_str).unwrap_or("?").to_owned();
            self.mutate_and_emit(job_id, |j| {
                j["pendingCleanup"] = json!(!keep);
                Self::push_log(j, &format!("Allocated {hw} ({sh}) [{alloc_name}]."));
            });

            if !uploads.is_empty() {
                if self.is_cancelled(job_id) {
                    return Ok(());
                }
                self.mutate_and_emit(job_id, |j| {
                    j["status"] = json!("uploading");
                });
                for up in &uploads {
                    if self.is_cancelled(job_id) {
                        return Ok(());
                    }
                    let lp = up.get("localPath").and_then(Value::as_str).unwrap_or("");
                    let rp = up.get("remotePath").and_then(Value::as_str).unwrap_or("");
                    self.mutate_and_emit(job_id, |j| {
                        Self::push_log(j, &format!("Uploading {lp} -> {rp}"));
                    });
                    let ur = (self.cb.upload)(&alloc_name, lp, rp);
                    if ur.get("ok").and_then(Value::as_bool) != Some(true) {
                        return Err(format!(
                            "Upload failed ({rp}): {}",
                            ur.get("error").and_then(Value::as_str).unwrap_or("unknown")
                        ));
                    }
                }
            }

            if self.is_cancelled(job_id) {
                return Ok(());
            }
            let run_id = short_id("run", 8);
            self.mutate_and_emit(job_id, |j| {
                j["status"] = json!("executing");
                j["runId"] = json!(run_id);
                Self::push_log(j, &format!("Executing {script_path} (runId={run_id})..."));
            });
            let exec_res = (self.cb.execute_file)(
                &alloc_name,
                &run_id,
                &script_path,
                (!args.is_empty()).then_some(args),
                env_vars,
                "job",
            );
            if self.is_cancelled(job_id) {
                return Ok(());
            }
            let ok = exec_res.get("ok").and_then(Value::as_bool) == Some(true);
            let exit_code = exec_res.get("exitCode").cloned().unwrap_or(Value::Null);
            let saved_imgs = exec_res.get("savedImages").cloned().unwrap_or_else(|| json!([]));
            let out_nb = exec_res.get("outputNotebook").cloned().unwrap_or(Value::Null);
            if !ok {
                failed = true;
                let msg = exec_res
                    .get("error")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Script exited with code {exit_code}."));
                error_msg = Some(msg.clone());
                self.mutate_and_emit(job_id, |j| {
                    j["exitCode"] = exit_code;
                    j["savedImages"] = saved_imgs;
                    j["outputNotebook"] = out_nb;
                    j["error"] = json!(msg);
                    Self::push_log(j, &format!("Execution failed: {msg}"));
                });
            } else {
                self.mutate_and_emit(job_id, |j| {
                    j["exitCode"] = exit_code;
                    j["savedImages"] = saved_imgs;
                    j["outputNotebook"] = out_nb;
                    Self::push_log(j, "Execution finished (exitCode=0).");
                });
            }

            if !outputs.is_empty() {
                if self.is_cancelled(job_id) {
                    return Ok(());
                }
                self.mutate_and_emit(job_id, |j| {
                    j["status"] = json!("downloading");
                });
                for out in &outputs {
                    if self.is_cancelled(job_id) {
                        return Ok(());
                    }
                    let rp = out.get("remotePath").and_then(Value::as_str).unwrap_or("");
                    let lp = out.get("localPath").and_then(Value::as_str).unwrap_or("");
                    let tar_gz = out.get("tarGz").and_then(Value::as_bool) == Some(true);
                    let tag = if tar_gz { " (tar.gz)" } else { "" };
                    self.mutate_and_emit(job_id, |j| {
                        Self::push_log(j, &format!("Downloading {rp}{tag} -> {lp}"));
                    });
                    let dr = (self.cb.download)(&alloc_name, rp, lp, tar_gz);
                    if dr.get("ok").and_then(Value::as_bool) == Some(true) {
                        if let Some(local_saved) = dr.get("localPath").and_then(Value::as_str) {
                            self.mutate_and_emit(job_id, |j| {
                                if let Some(arr) = j.get_mut("downloadedFiles").and_then(Value::as_array_mut) {
                                    arr.push(json!(local_saved));
                                }
                            });
                        }
                    } else {
                        let derr = dr.get("error").and_then(Value::as_str).unwrap_or("unknown");
                        self.mutate_and_emit(job_id, |j| {
                            Self::push_log(j, &format!("Download warning ({rp}): {derr}"));
                        });
                        if !failed {
                            failed = true;
                            error_msg = Some(format!("Artifact download failed for {rp}: {derr}"));
                        }
                    }
                }
            }
            Ok(())
        })();

        if let Err(err) = step_res {
            if !self.is_cancelled(job_id) {
                failed = true;
                let redacted = redact_secrets(&err);
                error_msg = Some(redacted.clone());
                self.mutate_and_emit(job_id, |j| {
                    j["error"] = json!(redacted);
                    Self::push_log(j, &format!("Error: {redacted}"));
                });
            }
        }

        let was_cancelled = self.is_cancelled(job_id);
        // User cancellation ALWAYS force-stops billed VMs (ignoring keep / keepOnError).
        let should_keep = allocated.is_some() && !was_cancelled && (keep || (keep_on_error && failed));
        if let Some(ref alloc) = allocated {
            let alloc_name = alloc.get("name").and_then(Value::as_str).unwrap_or(&sname);
            if !should_keep {
                self.mutate_and_emit(job_id, |j| {
                    if !was_cancelled {
                        j["status"] = json!("stopping");
                    }
                    Self::push_log(j, &format!("Stopping VM '{alloc_name}'..."));
                });
                let reason = if was_cancelled {
                    format!("job_{job_id}_cancelled")
                } else {
                    format!("job_{job_id}_done")
                };
                let sr = (self.cb.stop_session)(alloc_name, &reason);
                if sr.get("ok").and_then(Value::as_bool) == Some(true) {
                    self.mutate_and_emit(job_id, |j| {
                        j["pendingCleanup"] = json!(false);
                        Self::push_log(j, &format!("VM '{alloc_name}' released."));
                    });
                } else {
                    let serr = redact_secrets(sr.get("error").and_then(Value::as_str).unwrap_or("unknown"));
                    self.mutate_and_emit(job_id, |j| {
                        Self::push_log(j, &format!("Failed to stop VM '{alloc_name}': {serr}"));
                    });
                    (self.cb.on_alert)(
                        "error",
                        "job_stop_failed",
                        &format!("Job '{job_id}' failed to stop VM '{alloc_name}': {serr}"),
                    );
                }
            } else {
                self.mutate_and_emit(job_id, |j| {
                    j["pendingCleanup"] = json!(false);
                    Self::push_log(j, &format!("Keeping VM '{alloc_name}' alive per job settings."));
                });
            }
        }

        let final_status = if was_cancelled {
            "cancelled"
        } else if failed {
            "failed"
        } else {
            "completed"
        };
        let now = now_ms();
        self.mutate_and_emit(job_id, |j| {
            j["status"] = json!(final_status);
            if let Some(ref em) = error_msg {
                if !was_cancelled {
                    j["error"] = json!(em);
                }
            }
            j["finishedAt"] = json!(now);
            j["updatedAt"] = json!(now);
        });
    }
}
