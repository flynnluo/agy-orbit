//! Headless batch job execution pipeline for `JobRunner`.

use super::JobRunner;
use crate::schedulers::short_id;
use crate::types::{now_ms, redact_secrets};
use serde_json::{json, Map, Value};
use std::time::Duration;

impl JobRunner {
    fn is_cancelled(&self, job_id: &str) -> bool {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.jobs
            .get(job_id)
            .and_then(|j| j.get("status"))
            .and_then(Value::as_str)
            == Some("cancelled")
    }

    pub(super) fn run_job(&self, job_id: &str, poll_interval_sec: i64, max_wait_min: i64, env_vars: Option<Map<String, Value>>) {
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
                .wait_for_terminal(&qid, Duration::from_secs(6 * 3600), None)?;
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
