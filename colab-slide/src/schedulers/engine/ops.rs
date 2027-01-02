//! Session lifecycle, run execution, profile, settings, and diagnostics operations.

use super::*;

impl RuntimeEngine {
    pub(super) fn clear_session_binding(&self, name: &str) {
        let save = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.bindings.remove(name).map(|_| st.bindings.clone())
        };
        if let Some(all) = save {
            self.store.save_bindings(&all);
        }
    }

    pub fn stop_session(&self, name: Option<&str>, endpoint: Option<&str>, reason: &str) -> Value {
        let mut keys = Vec::new();
        if let Some(n) = name.filter(|s| !s.is_empty()) {
            keys.push(format!("n:{n}"));
        }
        if let Some(ep) = endpoint.filter(|s| !s.is_empty()) {
            keys.push(format!("e:{ep}"));
        }
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            // Also alias name <-> endpoint so concurrent stops by name vs endpoint collide safely.
            if let Some(n) = name.filter(|s| !s.is_empty()) {
                if let Some(ep) = st.sessions.get(n).and_then(|v| v.get("endpoint")).and_then(Value::as_str) {
                    let ek = format!("e:{ep}");
                    if !keys.contains(&ek) {
                        keys.push(ek);
                    }
                }
            }
            if let Some(ep) = endpoint.filter(|s| !s.is_empty()) {
                for (sn, sv) in &st.sessions {
                    if sv.get("endpoint").and_then(Value::as_str) == Some(ep) {
                        let nk = format!("n:{sn}");
                        if !keys.contains(&nk) {
                            keys.push(nk);
                        }
                    }
                }
            }
            if keys.iter().any(|k| st.stop_in_flight.contains(k)) {
                return json!({ "ok": false, "skipped": true, "reason": "stop_in_flight" });
            }
            for k in &keys {
                st.stop_in_flight.insert(k.clone());
            }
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
                for k in &keys {
                    st.stop_in_flight.remove(k);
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
            if !keys.is_empty() {
                if let Ok(mut st) = self.state.lock() {
                    for k in &keys {
                        st.stop_in_flight.remove(k);
                    }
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

    pub fn adopt_orphan_with_profile(
        self: &Arc<Self>,
        endpoint: &str,
        name: Option<&str>,
        profile: Option<&Value>,
    ) -> Value {
        let res = self.adopt_orphan(endpoint, name);
        if res.get("ok").and_then(Value::as_bool) == Some(true) {
            if let Some(sess) = res.get("session").filter(|v| v.is_object()) {
                let sname = sess.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
                if !sname.is_empty() {
                    if let Some(prof) = profile {
                        if let Some(ka) = prof.get("keepAlive").and_then(Value::as_object) {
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
                        if let Some(startup) = prof.get("startupScript").and_then(Value::as_str) {
                            let sp = abs_expand_path(startup);
                            if sp.is_file() {
                                let me = Arc::clone(self);
                                let sp_s = sp.to_string_lossy().into_owned();
                                let args: Option<Vec<String>> = prof
                                    .get("args")
                                    .and_then(Value::as_array)
                                    .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                                    .filter(|v: &Vec<String>| !v.is_empty());
                                let env = crate::types::normalize_env_map(prof.get("envVars"));
                                let sn = sname.clone();
                                thread::spawn(move || {
                                    let rid = short_id("init", 6);
                                    let _ = me.execute_run(&sn, Some(&rid), None, Some(&sp_s), None, args, env, "job", None, true, true, None);
                                });
                            }
                        }
                    }
                    let me_pr = Arc::clone(self);
                    thread::spawn(move || {
                        thread::sleep(std::time::Duration::from_millis(1500));
                        if me_pr.is_session_alive(&sname) {
                            let _ = me_pr.probe_session(&sname);
                        }
                    });
                }
            }
        }
        res
    }

    pub fn rename_session(&self, old_name: &str, new_name: &str) -> Value {
        let old = old_name.trim();
        let nxt = new_name.trim();
        if old.is_empty() || nxt.is_empty() {
            return json!({ "ok": false, "error": "Both old and new session names are required." });
        }
        let res = self.backend.rename_session(old, nxt);
        if res.get("ok").and_then(Value::as_bool) != Some(true) {
            return res;
        }
        let actual_new = res
            .get("session")
            .and_then(|s| s.get("name"))
            .and_then(Value::as_str)
            .unwrap_or(nxt)
            .to_owned();
        if old == actual_new {
            return res;
        }
        let (enriched, save_bindings) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.sync_epoch += 1;
            let mut sess = st
                .sessions
                .remove(old)
                .unwrap_or_else(|| res.get("session").cloned().unwrap_or_else(|| json!({})));
            if let Some(obj) = sess.as_object_mut() {
                obj.insert("name".to_owned(), json!(actual_new));
            }
            if let Some(probe) = st.probes.remove(old) {
                st.probes.insert(actual_new.clone(), probe);
            }
            let save_b = st.bindings.remove(old).map(|b| {
                st.bindings.insert(actual_new.clone(), b);
                st.bindings.clone()
            });
            let enriched = self.enrich_session_locked(&st, &sess);
            st.sessions.insert(actual_new.clone(), enriched.clone());
            (enriched, save_b)
        };
        if let Some(all_b) = save_bindings {
            self.store.save_bindings(&all_b);
        }
        self.keep_alive.rename_session(old, &actual_new);
        self.bus.rename_session(old, &actual_new);
        let final_sess = self
            .state
            .lock()
            .ok()
            .map(|st| self.enrich_session_locked(&st, &enriched))
            .unwrap_or(enriched);
        self.bus.emit(
            "session_renamed",
            json!({ "oldName": old, "newName": actual_new, "session": final_sess }),
        );
        self.store.append_log("info", "session", &format!("Renamed '{old}' -> '{actual_new}'"));
        json!({ "ok": true, "oldName": old, "newName": actual_new, "session": final_sess })
    }

    pub fn start_web_watch(
        self: &Arc<Self>,
        name: Option<&str>,
        profile_ref: Option<&str>,
        timeout_sec: Option<u64>,
    ) -> Value {
        let cancel_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let prof = self.resolve_profile(profile_ref);
        let dur_sec = timeout_sec.unwrap_or(180).clamp(15, 900);
        let now = now_ms();
        let expires_at = now.saturating_add(dur_sec.saturating_mul(1000));
        let pref_name = name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let watch_id = short_id("watch", 6);

        let (known_eps, web_url) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prev_flag) = st.watch_cancel.take() {
                prev_flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            let mut known: HashSet<String> = HashSet::new();
            for s in st.sessions.values() {
                if let Some(ep) = s.get("endpoint").and_then(Value::as_str) {
                    known.insert(ep.to_owned());
                }
            }
            for o in &st.orphans {
                if let Some(ep) = o.get("endpoint").and_then(Value::as_str) {
                    known.insert(ep.to_owned());
                }
            }
            let prof_url = prof
                .as_ref()
                .and_then(|p| p.get("webUrl"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned);
            let default_url = {
                let s = st.settings.default_web_url.trim();
                if s.is_empty() { None } else { Some(s.to_owned()) }
            };
            let url = prof_url
                .or(default_url)
                .unwrap_or_else(|| "https://colab.research.google.com/".to_owned());
            let watch_state = WebWatchState {
                id: watch_id.clone(),
                status: "watching".to_owned(),
                active: true,
                started_at: now,
                expires_at,
                timeout_sec: dur_sec,
                preferred_name: pref_name.clone(),
                profile_id: prof.as_ref().and_then(|p| p.get("id")).and_then(Value::as_str).map(str::to_owned),
                profile_name: prof.as_ref().and_then(|p| p.get("name")).and_then(Value::as_str).map(str::to_owned),
                web_url: url,
                adopted_session: None,
                error: None,
                updated_at: now,
            };
            let watch_val = watch_state.to_value();
            st.watch_cancel = Some(Arc::clone(&cancel_flag));
            st.web_watch = Some(watch_state);
            (known, watch_val)
        };

        let mut known_endpoints = known_eps;
        let ep_res = self.backend.list_endpoints();
        if ep_res.get("ok").and_then(Value::as_bool) == Some(true) {
            if let Some(arr) = ep_res.get("endpoints").and_then(Value::as_array) {
                for ep in arr.iter().filter_map(Value::as_str) {
                    known_endpoints.insert(ep.to_owned());
                }
            }
        }

        self.bus.emit("web_watch_updated", web_url.clone());
        self.notify_watch();

        let me = Arc::clone(self);
        let wid = watch_id.clone();
        let _ = thread::Builder::new()
            .name(format!("cs-watch-{wid}"))
            .spawn(move || {
                loop {
                    let wait_ms = 4_500u64;
                    let (lock, cv) = &me.watch_cv;
                    let gen_before = *lock.lock().unwrap_or_else(|e| e.into_inner());
                    let g = lock.lock().unwrap_or_else(|e| e.into_inner());
                    if *g == gen_before {
                        let _ = cv.wait_timeout(g, std::time::Duration::from_millis(wait_ms));
                    }
                    if cancel_flag.load(std::sync::atomic::Ordering::SeqCst) {
                        return;
                    }
                    if now_ms() >= expires_at {
                        let snap = {
                            let mut st = me.state.lock().unwrap_or_else(|e| e.into_inner());
                            let is_same = st.web_watch.as_ref().map(|w| w.id.as_str()) == Some(wid.as_str());
                            if !is_same {
                                return;
                            }
                            if let Some(w) = st.web_watch.as_mut() {
                                w.status = "expired".to_owned();
                                w.active = false;
                                w.updated_at = now_ms();
                            }
                            st.watch_cancel = None;
                            st.web_watch.as_ref().map(WebWatchState::to_value)
                        };
                        if let Some(w) = snap {
                            me.bus.emit("web_watch_updated", w);
                        }
                        me.notify_watch();
                        return;
                    }

                    let _ = me.refresh_control_plane();
                    if cancel_flag.load(std::sync::atomic::Ordering::SeqCst) {
                        return;
                    }
                    let new_ep = {
                        let st = me.state.lock().unwrap_or_else(|e| e.into_inner());
                        let active_eps: HashSet<&str> = st
                            .sessions
                            .values()
                            .filter_map(|s| s.get("endpoint").and_then(Value::as_str))
                            .collect();
                        st.orphans
                            .iter()
                            .filter_map(|o| o.get("endpoint").and_then(Value::as_str))
                            .find(|ep| !known_endpoints.contains(*ep) && !active_eps.contains(*ep))
                            .map(str::to_owned)
                    };
                    if let Some(ep) = new_ep {
                        let adopt_res =
                            me.adopt_orphan_with_profile(&ep, pref_name.as_deref(), prof.as_ref());
                        if adopt_res.get("ok").and_then(Value::as_bool) == Some(true) {
                            let sess = adopt_res.get("session").cloned().unwrap_or(Value::Null);
                            let hw = sess.get("hardwareLabel").and_then(Value::as_str).unwrap_or("VM");
                            let sname = sess.get("name").and_then(Value::as_str).unwrap_or("session");
                            let snap = {
                                let mut st = me.state.lock().unwrap_or_else(|e| e.into_inner());
                                if let Some(w) = st.web_watch.as_mut() {
                                    w.status = "adopted".to_owned();
                                    w.active = false;
                                    w.adopted_session = Some(sess.clone());
                                    w.updated_at = now_ms();
                                }
                                st.watch_cancel = None;
                                st.web_watch.as_ref().map(WebWatchState::to_value)
                            };
                            if let Some(w) = snap {
                                me.bus.emit("web_watch_updated", w);
                            }
                            me.push_alert(
                                "info",
                                "web_adopted",
                                &format!("Auto-adopted {hw} as '{sname}' from Colab Web."),
                            );
                            me.notify_watch();
                            return;
                        }
                    }
                }
            });

        web_url
    }

    pub fn stop_web_watch(&self) -> Value {
        let snap = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(flag) = st.watch_cancel.take() {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            if let Some(w) = st.web_watch.as_mut() {
                if w.active {
                    w.status = "cancelled".to_owned();
                    w.active = false;
                    w.updated_at = now_ms();
                }
            }
            st.web_watch.as_ref().map(WebWatchState::to_value)
        };
        if let Some(ref w) = snap {
            self.bus.emit("web_watch_updated", w.clone());
        }
        self.notify_watch();
        snap.unwrap_or_else(|| json!({ "status": "idle", "active": false }))
    }

    pub fn wait_web_watch(
        &self,
        timeout: std::time::Duration,
        cancel: Option<&CancelToken>,
    ) -> Result<Value, String> {
        let _guard = cancel.map(|c| c.register_condvar(&self.watch_cv.1));
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(c) = cancel {
                if c.is_cancelled() {
                    return Err("Web watch wait cancelled.".to_owned());
                }
            }
            let (cur, is_active) = {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let act = st.web_watch.as_ref().is_some_and(|w| w.active);
                let w = st
                    .web_watch
                    .as_ref()
                    .map(WebWatchState::to_value)
                    .unwrap_or_else(|| json!({ "status": "idle", "active": false }));
                (w, act)
            };
            if !is_active {
                return Ok(cur);
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return Err("Timed out waiting for Web runtime.".to_owned());
            }
            let (lock, cv) = &self.watch_cv;
            let g = lock.lock().unwrap_or_else(|e| e.into_inner());
            let _ = cv.wait_timeout(g, (deadline - now).min(std::time::Duration::from_millis(500)));
        }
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
        // Normally the `finished|error` runtime event already returned the session to idle. If the shim died or the
        // RPC timed out without sending one, don't leave the session busy forever (kernel keep-alive skips busy).
        let stuck = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.sessions.get_mut(session_name).and_then(|s| {
                let busy = s.get("status").and_then(Value::as_str) == Some("busy");
                if busy && s.get("activeRunId").and_then(Value::as_str) == Some(rid.as_str()) {
                    s["status"] = json!("idle");
                    s["running"] = Value::Null;
                    s["activeRunId"] = Value::Null;
                    Some(s.clone())
                } else {
                    None
                }
            })
        };
        if let Some(s) = stuck {
            self.bus.emit("session_updated", s);
        }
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
        let (nxt_val, auth, pub_api, backend_changed) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let prev_auth = st.settings.auth_provider.clone();
            let prev_pub = st.settings.public_api;
            let nxt = st.settings.apply_patch(patch);
            let next_auth = nxt.auth_provider.clone();
            let next_pub = nxt.public_api;
            let val = nxt.to_value();
            st.settings = nxt;
            (val, next_auth.clone(), next_pub, next_auth != prev_auth || next_pub != prev_pub)
        };
        self.store.save_settings(&nxt_val);
        // Avoid eagerly spawning the Python shim on unrelated UI edits (e.g. queueBuilder chips).
        if backend_changed {
            let _ = self.backend.configure(&auth, pub_api);
        }
        self.bus.emit("settings_updated", nxt_val.clone());
        nxt_val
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
