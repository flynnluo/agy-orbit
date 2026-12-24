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
        let (nxt, auth, pub_api, backend_changed) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let prev_auth = st.settings.get("authProvider").and_then(Value::as_str).unwrap_or("oauth2").to_owned();
            let prev_pub = st.settings.get("publicApi").and_then(Value::as_bool);
            let nxt = normalize_settings_patch(&st.settings, patch);
            let next_auth = nxt.get("authProvider").and_then(Value::as_str).unwrap_or("oauth2").to_owned();
            let next_pub = nxt.get("publicApi").and_then(Value::as_bool);
            st.settings = nxt.clone();
            (nxt.clone(), next_auth.clone(), next_pub, next_auth != prev_auth || next_pub != prev_pub)
        };
        self.store.save_settings(&nxt);
        // Avoid eagerly spawning the Python shim on unrelated UI edits (e.g. queueBuilder chips).
        if backend_changed {
            let _ = self.backend.configure(&auth, pub_api);
        }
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
