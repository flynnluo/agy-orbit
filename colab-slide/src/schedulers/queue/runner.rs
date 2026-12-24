//! Candidate allocation execution loop and late-allocation cleanup for `QueueScheduler`.

use super::QueueScheduler;
use crate::schedulers::jitter_factor;
use crate::types::{now_ms, redact_secrets, slug_alnum};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

impl QueueScheduler {
    pub(super) fn run_task(self: &Arc<Self>, queue_id: &str) {
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (created_at, max_wait_min, poll_interval_sec, mode, task_name) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.closing || !st.tasks.contains_key(queue_id) {
                return;
            }
            st.cancel_flags.insert(queue_id.to_owned(), Arc::clone(&cancel_flag));
            let Some(t) = st.tasks.get_mut(queue_id) else {
                return;
            };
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
