//! Queue allocation guards, control-plane sync, low-CCU protection, probing, and keep-alive.

use super::{AssignSnapshot, RuntimeEngine};
use crate::probe::{run_probe, ProbeConfig};
use crate::schedulers::short_id;
use crate::ssh::{run_ssh_command, SshCmdOpts};
use crate::types::{
    abs_expand_path, format_candidate_label, normalize_ccu_history, normalize_env_map, now_ms,
    UsageSnapshot, MAX_CCU_SAMPLES,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

impl RuntimeEngine {
    pub(super) fn assign_once_guarded(
        self: &Arc<Self>,
        name: &str,
        candidate: &Value,
        before_endpoints: Option<&[String]>,
        nbh_key: &str,
        cancel_flag: Arc<AtomicBool>,
        timeout: Duration,
    ) -> Value {
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let pre_owners: HashMap<String, String> = st
                .sessions
                .values()
                .filter_map(|s| {
                    let ep = s.get("endpoint").and_then(Value::as_str)?;
                    let nm = s.get("name").and_then(Value::as_str)?;
                    Some((ep.to_owned(), nm.to_owned()))
                })
                .collect();
            let before_set: HashSet<String> = before_endpoints
                .map(|b| b.iter().cloned().collect())
                .unwrap_or_default();
            st.assign_snapshots.insert(
                nbh_key.to_owned(),
                AssignSnapshot {
                    before_endpoints: before_set,
                    pre_owners,
                },
            );
        }

        let slot = Arc::new((Mutex::new(None::<Value>), Condvar::new()));
        let slot_bg = Arc::clone(&slot);
        let backend = Arc::clone(&self.backend);
        let name_s = name.to_owned();
        let cand_c = candidate.clone();
        let before_vec = before_endpoints.map(|b| b.to_vec());
        let nbh_s = nbh_key.to_owned();
        let timed_out_flag = Arc::new(AtomicBool::new(false));
        let timed_out_bg = Arc::clone(&timed_out_flag);
        let me_bg = Arc::clone(self);
        // Per-attempt cancel flag handed to the backend. The queue-level `cancel_flag` (user cancel) is
        // mirrored into it while we wait, but an assign *timeout* must only cancel this one attempt:
        // setting the queue flag made the queue runner treat the timeout as a user cancel and abandon the task.
        let attempt_cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&attempt_cancel);
        let qid_bg = nbh_key.split(':').next().unwrap_or("").to_owned();

        thread::spawn(move || {
            let res = backend.assign_once(&name_s, &cand_c, before_vec.as_deref(), &nbh_s, cancel_bg);
            if timed_out_bg.load(Ordering::SeqCst) {
                if res.get("ok").and_then(Value::as_bool) == Some(true) {
                    if let Some(sess) = res.get("session").filter(|v| v.is_object()).cloned() {
                        let ep = sess.get("endpoint").and_then(Value::as_str).unwrap_or("?");
                        me_bg.store.append_log("warn", "queue", &format!("Timed-out assign {nbh_s} late-allocated {ep}; auto-stopping."));
                        me_bg.on_late_allocated(
                            &json!({ "queueId": qid_bg, "name": name_s }),
                            sess,
                            before_vec,
                            &nbh_s,
                            "assign_timeout_late_alloc",
                        );
                        return;
                    }
                }
                let kind = res.get("errorKind").and_then(Value::as_str).unwrap_or("other");
                me_bg.store.append_log("info", "queue", &format!("Timed-out assign {nbh_s} settled ({kind})."));
                return;
            }
            let (m, cv) = &*slot_bg;
            if let Ok(mut g) = m.lock() {
                *g = Some(res);
                cv.notify_all();
            }
        });

        let deadline = Instant::now() + timeout;
        let (m, cv) = &*slot;
        let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
        while g.is_none() {
            let now = Instant::now();
            if cancel_flag.load(Ordering::SeqCst) {
                attempt_cancel.store(true, Ordering::SeqCst);
            }
            if now >= deadline {
                timed_out_flag.store(true, Ordering::SeqCst);
                attempt_cancel.store(true, Ordering::SeqCst);
                let lbl = format_candidate_label(candidate);
                self.store.append_log(
                    "warn",
                    "queue",
                    &format!("Assign {nbh_key} ({lbl}) timed out after {}s; watching thread for late allocation.", timeout.as_secs()),
                );
                return json!({
                    "ok": false,
                    "errorKind": "timeout",
                    "error": format!("{lbl} allocation timed out ({}s); late completion will auto-stop.", timeout.as_secs()),
                });
            }
            let slice = (deadline - now).min(Duration::from_millis(50));
            let (next, _) = cv.wait_timeout(g, slice).unwrap_or_else(|e| e.into_inner());
            g = next;
        }
        let res = g.take().unwrap_or_else(|| json!({ "ok": false, "errorKind": "other", "error": "empty assign response" }));
        if res.get("ok").and_then(Value::as_bool) != Some(true) {
            if let Ok(mut st) = self.state.lock() {
                st.assign_snapshots.remove(nbh_key);
            }
        }
        res
    }

    pub(super) fn on_queue_allocated(self: &Arc<Self>, task: &Value, session: Value) {
        let sname = session.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let qid = task.get("queueId").and_then(Value::as_str).unwrap_or("");
            if let Some(cands) = task.get("candidates").and_then(Value::as_array) {
                for c in cands {
                    if let Some(lbl) = c.get("label").and_then(Value::as_str) {
                        st.assign_snapshots.remove(&format!("{qid}:{lbl}"));
                    }
                }
            }
            st.sync_epoch += 1;
            st.last_probe_at = now_ms();
        }
        self.upsert_session(session);

        if let Some(pmeta) = task.get("profileMeta").and_then(Value::as_object) {
            if let Some(ka) = pmeta.get("keepAlive").and_then(Value::as_object) {
                if let Some(en) = ka.get("enabled").and_then(Value::as_bool) {
                    self.keep_alive.configure(
                        &sname,
                        en,
                        ka.get("mode").and_then(Value::as_str),
                        ka.get("intervalMin").and_then(Value::as_i64),
                        ka.get("maxHours").and_then(Value::as_f64),
                        ka.get("stopOnExpire").and_then(Value::as_bool),
                    );
                }
            }
            if let Some(startup) = pmeta.get("startupScript").and_then(Value::as_str) {
                let sp = abs_expand_path(startup);
                if sp.is_file() {
                    let me = Arc::clone(self);
                    let sp_s = sp.to_string_lossy().into_owned();
                    let args: Option<Vec<String>> = pmeta.get("args").and_then(Value::as_array).map(|a| {
                        a.iter().filter_map(Value::as_str).map(str::to_owned).collect()
                    }).filter(|v: &Vec<String>| !v.is_empty());
                    let env = normalize_env_map(pmeta.get("envVars"));
                    let sn = sname.clone();
                    thread::spawn(move || {
                        let rid = short_id("init", 6);
                        let _ = me.execute_run(&sn, Some(&rid), None, Some(&sp_s), None, args, env, "job", None, true, true, None);
                    });
                }
            }
        }

        let me_cp = Arc::clone(self);
        thread::spawn(move || {
            let _ = me_cp.refresh_control_plane();
        });
        let me_pr = Arc::clone(self);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(2500));
            if !me_pr.state.lock().ok().is_some_and(|g| g.sessions.contains_key(&sname)) {
                return;
            }
            let snap = me_pr.probe_session(&sname);
            if snap.get("ok").and_then(Value::as_bool) != Some(true)
                && snap.get("skipped").and_then(Value::as_bool) != Some(true)
            {
                thread::sleep(Duration::from_millis(6000));
                if me_pr.state.lock().ok().is_some_and(|g| g.sessions.contains_key(&sname)) {
                    let _ = me_pr.probe_session(&sname);
                }
            }
        });
    }

    pub(super) fn on_late_allocated(
        &self,
        task: &Value,
        session: Value,
        before_endpoints: Option<Vec<String>>,
        nbh_key: &str,
        reason: &str,
    ) {
        let ep = session.get("endpoint").and_then(Value::as_str).unwrap_or("").to_owned();
        let sname = session.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
        let qid = task.get("queueId").and_then(Value::as_str).unwrap_or("");
        let tname = task.get("name").and_then(Value::as_str).unwrap_or(&sname);

        let skip_owner: Option<String> = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let snap = st.assign_snapshots.remove(nbh_key);
            st.sync_epoch += 1;
            let active_owner = st
                .sessions
                .values()
                .find(|s| s.get("endpoint").and_then(Value::as_str) == Some(ep.as_str()))
                .and_then(|s| s.get("name").and_then(Value::as_str))
                .map(str::to_owned);
            let existed_before = before_endpoints.as_ref().is_some_and(|b| b.iter().any(|x| x == &ep))
                || snap.as_ref().is_some_and(|sn| sn.before_endpoints.contains(&ep) || sn.pre_owners.contains_key(&ep));
            let owned_by_other = active_owner.as_deref().is_some_and(|o| o != sname);
            if let Some(owner) = active_owner {
                if existed_before || owned_by_other {
                    Some(owner)
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some(owner) = skip_owner {
            self.store.append_log(
                "warn",
                "queue",
                &format!("Skipped late-alloc stop for {qid} ({ep}): owned by '{owner}'."),
            );
            return;
        }
        self.store.append_log(
            "warn",
            "queue",
            &format!("Late allocation ({reason}) for {qid} ({ep}); auto-stopping."),
        );
        let res = self.stop_session(Some(&sname), Some(&ep), reason);
        if res.get("ok").and_then(Value::as_bool) == Some(true) {
            self.push_alert(
                "info",
                "late_alloc_stopped",
                &format!("Late allocation ({reason}) for '{tname}' ({ep}) auto-stopped."),
            );
        } else {
            self.upsert_session(session);
            let err = res.get("error").and_then(Value::as_str).unwrap_or("unknown");
            self.push_alert(
                "error",
                "late_alloc_leak",
                &format!("Late allocation ({reason}) auto-stop FAILED for '{tname}' ({ep}): {err}"),
            );
        }
    }

    pub fn refresh_control_plane(&self) -> Value {
        let epoch_start = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.control_in_flight {
                return json!({
                    "usage": st.usage.to_value(),
                    "sessions": st.sessions.values().cloned().collect::<Vec<_>>(),
                    "orphans": st.orphans,
                });
            }
            st.control_in_flight = true;
            st.sync_epoch
        };

        let b_usage = Arc::clone(&self.backend);
        let b_sync = Arc::clone(&self.backend);
        let h_usage = thread::spawn(move || b_usage.get_usage());
        let h_sync = thread::spawn(move || b_sync.sync_sessions());
        let mut usage_res = h_usage.join().unwrap_or_else(|_| json!({ "ok": false, "error": "usage thread panicked" }));
        let sync_res = h_sync.join().unwrap_or_else(|_| json!({ "ok": false, "error": "sync thread panicked", "sessions": [], "orphans": [], "pruned": [] }));

        if usage_res.get("sampledAt").is_none() {
            usage_res["sampledAt"] = json!(now_ms());
        }
        let mut latest_sample: Option<Value> = None;
        let low_ccu_info = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.usage = UsageSnapshot::from_value(&usage_res);
            if st.usage.ok {
                if let (Some(bal), Some(rate)) = (st.usage.balance, st.usage.rate_hourly) {
                    let count = st.usage.assignments_count.unwrap_or(0) as i64;
                    let ts = now_ms();
                    let sample = json!({
                        "timestamp": ts,
                        "balance": bal,
                        "rateHourly": rate,
                        "assignmentsCount": count,
                    });
                    let should_append = match st.ccu_history.last() {
                        None => true,
                        Some(last) => {
                            let lts = last.get("timestamp").and_then(Value::as_u64).unwrap_or(0);
                            last.get("balance").and_then(Value::as_f64) != Some(bal)
                                || last.get("rateHourly").and_then(Value::as_f64) != Some(rate)
                                || last.get("assignmentsCount").and_then(Value::as_i64) != Some(count)
                                || ts < lts
                                || ts.saturating_sub(lts) >= 5 * 60_000
                        }
                    };
                    if should_append {
                        st.ccu_history.push(sample.clone());
                        if st.ccu_history.len() > MAX_CCU_SAMPLES {
                            st.ccu_history = normalize_ccu_history(&st.ccu_history, Some(MAX_CCU_SAMPLES));
                        }
                        latest_sample = Some(sample.clone());
                        self.store.append_ccu_sample(&sample);
                    }
                    Some((bal, count))
                } else {
                    None
                }
            } else {
                None
            }
        };
        self.bus.emit("usage_updated", usage_res.clone());
        if let Some((bal, count)) = low_ccu_info {
            self.evaluate_low_ccu_guard(bal, count);
        }

        if sync_res.get("ok").and_then(Value::as_bool) == Some(true) {
            let (stale, removed_names, pruned_names, orphans) = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if epoch_start != st.sync_epoch {
                    st.control_in_flight = false;
                    (true, Vec::new(), Vec::new(), Vec::new())
                } else {
                    let mut seen = HashSet::new();
                    let mut upserted = Vec::new();
                    if let Some(arr) = sync_res.get("sessions").and_then(Value::as_array) {
                        for raw in arr {
                            let mut s = raw.clone();
                            let name = s.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
                            if name.is_empty() {
                                continue;
                            }
                            if let Some(prev) = st.sessions.get(&name) {
                                if prev.get("status").and_then(Value::as_str) == Some("busy") {
                                    s["status"] = json!("busy");
                                    s["running"] = prev.get("running").cloned().unwrap_or_else(|| json!("busy"));
                                    s["activeRunId"] = prev.get("activeRunId").cloned().unwrap_or(Value::Null);
                                }
                            }
                            let enriched = self.enrich_session_locked(&st, &s);
                            st.sessions.insert(name.clone(), enriched.clone());
                            seen.insert(name);
                            upserted.push(enriched);
                        }
                    }
                    st.sessions_synced = true;
                    let removed: Vec<String> = st.sessions.keys().filter(|k| !seen.contains(*k)).cloned().collect();
                    for old in &removed {
                        st.sessions.remove(old);
                        st.probes.remove(old);
                    }
                    let pruned: Vec<String> = sync_res
                        .get("pruned")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                        .unwrap_or_default();
                    st.orphans = sync_res.get("orphans").and_then(Value::as_array).cloned().unwrap_or_default();
                    let orphans_snap = st.orphans.clone();
                    st.control_in_flight = false;
                    drop(st);
                    let synced_names: Vec<String> = upserted
                        .iter()
                        .filter_map(|s| s.get("name").and_then(Value::as_str).map(str::to_owned))
                        .collect();
                    // Enable default keep-alive before emitting session_updated so listeners see final state.
                    for nm in synced_names {
                        self.keep_alive.ensure_default_enabled(&nm);
                    }
                    for s in upserted {
                        self.bus.emit("session_updated", s);
                    }
                    (false, removed, pruned, orphans_snap)
                }
            };
            if stale {
                self.store.append_log("info", "sync", "Discarded stale sync_sessions snapshot.");
            } else {
                for old in removed_names {
                    self.keep_alive.remove_session(&old);
                    self.clear_session_binding(&old);
                    self.store.append_log("info", "session", &format!("Pruned missing session '{old}'"));
                    self.bus.handle_runtime_event("session_removed", json!({ "name": old }));
                }
                for p in pruned_names {
                    self.clear_session_binding(&p);
                    self.push_alert("info", "session_pruned", &format!("Session '{p}' is no longer active on Colab backend."));
                }
                let mut delta = json!({ "orphans": orphans, "serverTime": now_ms() });
                if let Some(sample) = latest_sample {
                    delta["latestCcuSample"] = sample;
                }
                self.bus.emit("overview_updated", delta);
            }
        } else {
            if let Ok(mut st) = self.state.lock() {
                st.control_in_flight = false;
            }
            if let Some(err) = sync_res.get("error").and_then(Value::as_str) {
                self.push_alert("error", "sync_error", &format!("Failed to sync Colab sessions: {err}"));
            }
        }

        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        json!({
            "usage": st.usage.to_value(),
            "sessions": st.sessions.values().cloned().collect::<Vec<_>>(),
            "orphans": st.orphans,
        })
    }

    fn evaluate_low_ccu_guard(&self, balance: f64, assignments: i64) {
        let (warn_th, should_warn, should_stop) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let warn_th = st.settings.low_ccu_warn_threshold;
            let auto_en = st.settings.low_ccu_auto_stop_enabled;
            let auto_th = st.settings.low_ccu_auto_stop_threshold;
            let now = now_ms();
            let should_warn = balance < warn_th && now.saturating_sub(st.last_low_ccu_alert_at) > 10 * 60_000;
            if should_warn {
                st.last_low_ccu_alert_at = now;
            }
            let should_stop = if auto_en && (assignments > 0 || self.has_active_work()) && balance <= auto_th && !st.auto_stop_triggered {
                st.auto_stop_triggered = true;
                true
            } else {
                if balance > auto_th {
                    st.auto_stop_triggered = false;
                }
                false
            };
            (warn_th, should_warn, should_stop)
        };
        if should_warn {
            self.push_alert("warning", "low_ccu", &format!("Low Colab CCU balance: {balance:.2} (threshold {warn_th})."));
        }
        if should_stop {
            self.push_alert("error", "low_ccu_autostop", &format!("CCU ({balance:.2}) hit auto-stop threshold; cancelling queues and stopping all VMs."));
            self.queues.cancel_all("low_ccu_autostop");
            self.keep_alive.disable_all("low_ccu_autostop");
            let _ = self.stop_all("low_ccu_autostop");
        }
    }

    pub fn probe_session(&self, name: &str) -> Value {
        let (prefer_ssh, auth_provider, public_api) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !st.probe_in_flight.insert(name.to_owned()) {
                return st.probes.get(name).cloned().unwrap_or_else(|| json!({ "ok": false, "skipped": true, "reason": "in_flight" }));
            }
            (
                st.settings.prefer_ssh_probe,
                st.settings.auth_provider.clone(),
                st.settings.public_api,
            )
        };
        let cfg_path = self.backend.config_path();
        let colab_bin = self.backend.colab_bin();
        let started = now_ms();
        let res = run_probe(
            name,
            prefer_ssh,
            ProbeConfig {
                auth_provider: &auth_provider,
                config_path: cfg_path.as_deref(),
                public_api,
                colab_bin: colab_bin.as_deref(),
                python_bin: self.backend.python_bin(),
            },
            |code| self.backend.run_silent(name, code, "probe", 15.0),
        );
        let dur = now_ms().saturating_sub(started);
        let snap = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.probe_in_flight.remove(name);
            let prev = st.probes.get(name);
            let snap = match prev.filter(|p| {
                res.get("skipped").and_then(Value::as_bool) == Some(true)
                    && p.get("metrics").is_some_and(|m| !m.is_null())
            }) {
                Some(prev_snap) => {
                    let mut p = prev_snap.clone();
                    p["skipped"] = json!(true);
                    p["reason"] = res.get("reason").cloned().unwrap_or(Value::Null);
                    p["sshWarning"] = res.get("sshWarning").cloned().unwrap_or(Value::Null);
                    p["sshErrorKind"] = res.get("sshErrorKind").cloned().unwrap_or(Value::Null);
                    p
                }
                None => res.clone(),
            };
            st.probes.insert(name.to_owned(), snap.clone());
            if let Some(s) = st.sessions.get_mut(name) {
                s["probe"] = snap.clone();
            }
            snap
        };
        let ok = snap.get("ok").and_then(Value::as_bool) == Some(true);
        let skipped = snap.get("skipped").and_then(Value::as_bool) == Some(true);
        let src = res.get("source").and_then(Value::as_str).unwrap_or("?");
        self.store.append_log(
            if ok || skipped { "info" } else { "warn" },
            "probe",
            &format!("{name} via={src} ok={ok} {dur}ms"),
        );
        self.bus.emit("probe_updated", json!({ "sessionName": name, "probe": snap }));
        if res.get("ok").and_then(Value::as_bool) == Some(true) {
            if let Some(s) = res.get("source").and_then(Value::as_str) {
                self.keep_alive.record_activity(name, s);
            }
        }
        snap
    }

    pub fn probe_all_sessions(self: &Arc<Self>) {
        let names: Vec<String> = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.probe_loop_in_flight {
                return;
            }
            st.probe_loop_in_flight = true;
            st.last_probe_at = now_ms();
            st.sessions.keys().cloned().collect()
        };
        let handles: Vec<_> = names
            .into_iter()
            .map(|n| {
                let me = Arc::clone(self);
                thread::spawn(move || {
                    let _ = me.probe_session(&n);
                })
            })
            .collect();
        for h in handles {
            let _ = h.join();
        }
        if let Ok(mut st) = self.state.lock() {
            st.probe_loop_in_flight = false;
        }
    }

    pub fn keepalive_ping(&self, name: &str, mode: &str) -> Value {
        if mode == "ssh" {
            let (auth, pub_api) = {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                (st.settings.auth_provider.clone(), st.settings.public_api)
            };
            let cfg_path = self.backend.config_path();
            let colab_bin = self.backend.colab_bin();
            let mut res = run_ssh_command(SshCmdOpts {
                session_name: name,
                remote_cmd: "true",
                auth_provider: &auth,
                config_path: cfg_path.as_deref(),
                public_api: pub_api,
                colab_bin: colab_bin.as_deref(),
                python_bin: self.backend.python_bin(),
                timeout_ms: 15_000,
            });
            res["mode"] = json!("ssh");
            res["sessionName"] = json!(name);
            return res;
        }
        let mut res = self.backend.run_silent(name, "pass", "keepalive", 15.0);
        res["mode"] = json!("kernel");
        res["sessionName"] = json!(name);
        res
    }
}
