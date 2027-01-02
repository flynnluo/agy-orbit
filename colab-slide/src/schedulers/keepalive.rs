//! Per-session Kernel/SSH keep-alive scheduler (default ON for newly created/adopted sessions).

use crate::types::now_ms;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};
use std::thread;

const MAX_KA_FAILURES: u64 = 3;

pub struct KeepAliveCallbacks {
    pub get_session_status: Arc<dyn Fn(&str) -> String + Send + Sync>,
    pub ping: Arc<dyn Fn(&str, &str) -> Value + Send + Sync>,
    pub stop_session: Arc<dyn Fn(&str, &str) -> Value + Send + Sync>,
    pub get_defaults: Arc<dyn Fn() -> (String, i64, f64) + Send + Sync>,
    pub on_update: Arc<dyn Fn(&str, Value) + Send + Sync>,
    pub on_alert: Arc<dyn Fn(&str, &str, &str) + Send + Sync>,
    pub persist: Arc<dyn Fn(BTreeMap<String, Value>) + Send + Sync>,
}

struct KaState {
    states: BTreeMap<String, Value>,
    in_flight: HashSet<String>,
}

pub struct KeepAliveScheduler {
    cb: Arc<KeepAliveCallbacks>,
    state: Arc<Mutex<KaState>>,
}

impl KeepAliveScheduler {
    pub fn new(cb: KeepAliveCallbacks) -> Arc<Self> {
        Arc::new(Self {
            cb: Arc::new(cb),
            state: Arc::new(Mutex::new(KaState {
                states: BTreeMap::new(),
                in_flight: HashSet::new(),
            })),
        })
    }

    /// Restore persisted state verbatim (no `configure`, no persistence/emit): `expiresAt`, `enabledAt`,
    /// `nextPingAt` and `stopOnExpire` must survive a restart. Missing timestamps are back-filled.
    pub fn hydrate(&self, saved: &BTreeMap<String, Value>) {
        let now = now_ms();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.states.clear();
        for (name, val) in saved {
            if !val.is_object() {
                continue;
            }
            let mut v = val.clone();
            if v.get("enabled").and_then(Value::as_bool) == Some(true) {
                let iv = v.get("intervalMin").and_then(Value::as_u64).unwrap_or(10);
                let mh = v.get("maxHours").and_then(Value::as_f64).unwrap_or(4.0);
                if v.get("enabledAt").and_then(Value::as_u64).is_none() {
                    v["enabledAt"] = json!(now);
                }
                if v.get("expiresAt").and_then(Value::as_u64).is_none() {
                    v["expiresAt"] = json!(now + (mh * 3_600_000.0) as u64);
                }
                if v.get("nextPingAt").and_then(Value::as_u64).is_none() {
                    v["nextPingAt"] = json!(now + iv * 60_000);
                }
            }
            st.states.insert(name.clone(), v);
        }
    }

    /// Enable keep-alive once for newly created/adopted sessions without overriding explicit OFF.
    pub fn ensure_default_enabled(&self, name: &str) {
        if self.get(name).is_some() {
            return;
        }
        self.configure(name, true, None, None, None, None);
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.states.get(name).cloned()
    }

    pub fn remove_session(&self, name: &str) {
        let snap = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.states.remove(name).map(|_| st.states.clone())
        };
        if let Some(all) = snap {
            (self.cb.persist)(all);
        }
    }

    pub fn rename_session(&self, old_name: &str, new_name: &str) {
        if old_name == new_name {
            return;
        }
        let updated = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.in_flight.remove(old_name) {
                st.in_flight.insert(new_name.to_owned());
            }
            let Some(val) = st.states.remove(old_name) else {
                return;
            };
            st.states.insert(new_name.to_owned(), val.clone());
            (val, st.states.clone())
        };
        (self.cb.on_update)(new_name, updated.0);
        (self.cb.persist)(updated.1);
    }

    pub fn disable_all(&self, reason: &str) {
        let (changed, all) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut changed = Vec::new();
            for (name, val) in &mut st.states {
                if val.get("enabled").and_then(Value::as_bool) == Some(true) {
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("enabled".to_owned(), json!(false));
                        obj.remove("nextPingAt");
                        obj.insert("lastResult".to_owned(), json!(reason));
                    }
                    changed.push((name.clone(), val.clone()));
                }
            }
            (changed, st.states.clone())
        };
        if !changed.is_empty() {
            for (name, val) in changed {
                (self.cb.on_update)(&name, val);
            }
            (self.cb.persist)(all);
        }
    }

    pub fn record_activity(&self, name: &str, source: &str) {
        let updated = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(val) = st.states.get_mut(name) else {
                return;
            };
            if val.get("enabled").and_then(Value::as_bool) != Some(true) {
                return;
            }
            if val.get("mode").and_then(Value::as_str) == Some("kernel") && source == "ssh" {
                return;
            }
            let now = now_ms();
            let iv = val.get("intervalMin").and_then(Value::as_u64).unwrap_or(10);
            val["lastPingAt"] = json!(now);
            val["nextPingAt"] = json!(now + iv * 60_000);
            val["lastResult"] = json!(format!("active_via_{source}"));
            val.clone()
        };
        (self.cb.on_update)(name, updated);
    }

    pub fn configure(
        &self,
        name: &str,
        enabled: bool,
        mode: Option<&str>,
        interval_min: Option<i64>,
        max_hours: Option<f64>,
        stop_on_expire: Option<bool>,
    ) -> Value {
        let (def_mode, def_iv, def_mh) = (self.cb.get_defaults)();
        let now = now_ms();
        let (nxt, all) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let prev = st.states.get(name).cloned().unwrap_or_else(|| json!({}));
            let chosen_mode = match mode {
                Some("kernel") => "kernel",
                Some("ssh") => "ssh",
                _ => match prev.get("mode").and_then(Value::as_str) {
                    Some("ssh") => "ssh",
                    Some("kernel") => "kernel",
                    _ => if def_mode == "ssh" { "ssh" } else { "kernel" },
                },
            };
            let iv = interval_min
                .or_else(|| prev.get("intervalMin").and_then(Value::as_i64))
                .unwrap_or(def_iv)
                .clamp(2, 30);
            let mh = max_hours
                .or_else(|| prev.get("maxHours").and_then(Value::as_f64))
                .unwrap_or(def_mh)
                .clamp(0.5, 24.0);
            let soe = stop_on_expire
                .or_else(|| prev.get("stopOnExpire").and_then(Value::as_bool))
                .unwrap_or(false);

            let mut nxt = json!({
                "enabled": enabled,
                "mode": chosen_mode,
                "intervalMin": iv,
                "maxHours": mh,
                "stopOnExpire": soe,
                "consecutiveFailures": 0,
                "lastResult": if enabled { "enabled" } else { "disabled" },
            });
            if let Some(lp) = prev.get("lastPingAt") {
                nxt["lastPingAt"] = lp.clone();
            }
            if enabled {
                nxt["enabledAt"] = json!(now);
                nxt["expiresAt"] = json!(now + (mh * 3_600_000.0) as u64);
                nxt["nextPingAt"] = json!(now + (iv as u64) * 60_000);
            }
            st.states.insert(name.to_owned(), nxt.clone());
            (nxt, st.states.clone())
        };
        (self.cb.on_update)(name, nxt.clone());
        (self.cb.persist)(all);
        nxt
    }

    #[cfg(test)]
    pub fn force_due(&self, name: &str) {
        if let Ok(mut st) = self.state.lock() {
            if let Some(val) = st.states.get_mut(name) {
                val["nextPingAt"] = json!(0);
            }
        }
    }

    pub fn tick(self: &Arc<Self>) {
        let now = now_ms();
        let names: Vec<String> = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.states.keys().cloned().collect()
        };

        for name in names {
            let (mode, iv, max_hours, stop_on_expire, expires_at, next_ping_at) = {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if st.in_flight.contains(&name) {
                    continue;
                }
                let Some(val) = st.states.get(&name) else {
                    continue;
                };
                if val.get("enabled").and_then(Value::as_bool) != Some(true) {
                    continue;
                }
                (
                    val.get("mode").and_then(Value::as_str).unwrap_or("kernel").to_owned(),
                    val.get("intervalMin").and_then(Value::as_u64).unwrap_or(10),
                    val.get("maxHours").and_then(Value::as_f64).unwrap_or(4.0),
                    val.get("stopOnExpire").and_then(Value::as_bool) == Some(true),
                    val.get("expiresAt").and_then(Value::as_u64),
                    val.get("nextPingAt").and_then(Value::as_u64),
                )
            };

            let status = (self.cb.get_session_status)(&name);
            // "unknown" = no successful session sync yet after startup: never delete or expire on that basis.
            if status == "unknown" {
                continue;
            }
            if status == "missing" {
                self.remove_session(&name);
                continue;
            }

            if let Some(exp) = expires_at {
                if now >= exp {
                    let (snap, all) = {
                        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                        let Some(val) = st.states.get_mut(&name) else {
                            continue;
                        };
                        if let Some(obj) = val.as_object_mut() {
                            obj.insert("enabled".to_owned(), json!(false));
                            obj.remove("nextPingAt");
                            obj.insert("lastResult".to_owned(), json!("expired"));
                        }
                        (val.clone(), st.states.clone())
                    };
                    (self.cb.on_update)(&name, snap);
                    (self.cb.persist)(all);
                    if stop_on_expire {
                        (self.cb.on_alert)(
                            "warning",
                            "keepalive_expired_stop",
                            &format!("Keep-alive max duration ({max_hours}h) reached for '{name}'; stopping VM."),
                        );
                        let stop_fn = Arc::clone(&self.cb.stop_session);
                        let n = name.clone();
                        thread::spawn(move || {
                            let _ = stop_fn(&n, "keepalive_expired");
                        });
                    } else {
                        (self.cb.on_alert)(
                            "warning",
                            "keepalive_expired",
                            &format!("Keep-alive max duration ({max_hours}h) reached for '{name}'; disabled (VM kept running)."),
                        );
                    }
                    continue;
                }
            }

            if let Some(np) = next_ping_at {
                if now < np {
                    continue;
                }
            }

            if mode == "kernel" && status == "busy" {
                let snap = {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(val) = st.states.get_mut(&name) else {
                        continue;
                    };
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("lastPingAt".to_owned(), json!(now));
                        obj.insert("nextPingAt".to_owned(), json!(now + iv * 60_000));
                        obj.insert("consecutiveFailures".to_owned(), json!(0));
                        obj.insert("lastResult".to_owned(), json!("skipped_busy"));
                        obj.remove("lastError");
                        obj.remove("lastErrorKind");
                    }
                    val.clone()
                };
                (self.cb.on_update)(&name, snap);
                continue;
            }

            let prev_enabled_at = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if !st.in_flight.insert(name.clone()) {
                    continue;
                }
                st.states.get(&name).and_then(|v| v.get("enabledAt").cloned())
            };

            let mut res = (self.cb.ping)(&name, &mode);
            let mut used_kernel_fallback: Option<String> = None;
            if mode == "ssh" {
                let first_ok = res.get("ok").and_then(Value::as_bool) == Some(true);
                let first_busy = res.get("skipped").and_then(Value::as_bool) == Some(true)
                    && res.get("reason").and_then(Value::as_str) == Some("busy");
                let first_kind = res.get("errorKind").and_then(Value::as_str).unwrap_or("");
                if !first_ok
                    && !first_busy
                    && matches!(first_kind, "ssh_limit_429" | "missing_key" | "rsa_unsupported")
                    && (self.cb.get_session_status)(&name) == "idle"
                {
                    let fb = (self.cb.ping)(&name, "kernel");
                    let fb_ok = fb.get("ok").and_then(Value::as_bool) == Some(true);
                    let fb_busy = fb.get("skipped").and_then(Value::as_bool) == Some(true)
                        && fb.get("reason").and_then(Value::as_str) == Some("busy");
                    if fb_ok || fb_busy {
                        used_kernel_fallback = Some(first_kind.to_owned());
                        res = fb;
                    }
                }
            }
            let done_at = now_ms();
            let mut alerts: Vec<(&'static str, String, String)> = Vec::new();
            let (snap, all) = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.in_flight.remove(&name);
                let Some(val) = st.states.get_mut(&name) else {
                    continue;
                };
                // Skip writing stale ping results if the user toggled or reconfigured keep-alive mid-flight.
                if val.get("enabled").and_then(Value::as_bool) != Some(true)
                    || val.get("enabledAt") != prev_enabled_at.as_ref()
                {
                    continue;
                }
                let prev_result = val.get("lastResult").and_then(Value::as_str).unwrap_or("").to_owned();
                let skipped_busy = res.get("skipped").and_then(Value::as_bool) == Some(true)
                    && res.get("reason").and_then(Value::as_str) == Some("busy");
                let ok = res.get("ok").and_then(Value::as_bool) == Some(true);
                if let Some(obj) = val.as_object_mut() {
                    if let Some(ssh_kind) = used_kernel_fallback {
                        obj.insert("lastPingAt".to_owned(), json!(done_at));
                        obj.insert("nextPingAt".to_owned(), json!(done_at + iv * 60_000));
                        obj.insert("consecutiveFailures".to_owned(), json!(0));
                        obj.insert("lastResult".to_owned(), json!("ok_kernel_fallback"));
                        obj.insert("lastErrorKind".to_owned(), json!(ssh_kind));
                        obj.insert(
                            "lastError".to_owned(),
                            json!(format!("SSH {ssh_kind}; kept awake via Kernel fallback.")),
                        );
                        if prev_result != "ok_kernel_fallback" {
                            alerts.push((
                                "warning",
                                "keepalive_ssh_fallback".to_owned(),
                                format!("SSH keep-alive ({ssh_kind}) fell back to Kernel ping for '{name}'."),
                            ));
                        }
                    } else if skipped_busy || ok {
                        obj.insert("lastPingAt".to_owned(), json!(done_at));
                        obj.insert("nextPingAt".to_owned(), json!(done_at + iv * 60_000));
                        obj.insert("consecutiveFailures".to_owned(), json!(0));
                        obj.insert(
                            "lastResult".to_owned(),
                            json!(if skipped_busy { "skipped_busy".to_owned() } else { format!("ok_{mode}") }),
                        );
                        obj.remove("lastError");
                        obj.remove("lastErrorKind");
                    } else {
                        let fails = obj.get("consecutiveFailures").and_then(Value::as_u64).unwrap_or(0) + 1;
                        let kind = res.get("errorKind").and_then(Value::as_str).unwrap_or("error").to_owned();
                        let err = res.get("error").and_then(Value::as_str).unwrap_or("Keep-alive ping failed.").to_owned();
                        obj.insert("consecutiveFailures".to_owned(), json!(fails));
                        obj.insert("lastErrorKind".to_owned(), json!(kind));
                        obj.insert("lastError".to_owned(), json!(err));
                        obj.insert("lastResult".to_owned(), json!("error"));
                        if matches!(kind.as_str(), "ssh_limit_429" | "missing_key" | "rsa_unsupported") {
                            alerts.push((
                                "warning",
                                format!("keepalive_{kind}"),
                                format!("SSH keep-alive failed for '{name}' ({kind})."),
                            ));
                        }
                        if matches!(kind.as_str(), "not_found" | "auth") || fails >= MAX_KA_FAILURES {
                            obj.insert("enabled".to_owned(), json!(false));
                            obj.remove("nextPingAt");
                            alerts.push((
                                "error",
                                "keepalive_disabled".to_owned(),
                                format!("Keep-alive disabled for '{name}': {err}"),
                            ));
                        } else {
                            let backoff_ms = (30_000u64 * 2u64.pow((fails - 1) as u32)).min(iv * 60_000);
                            obj.insert("nextPingAt".to_owned(), json!(done_at + backoff_ms));
                        }
                    }
                }
                (val.clone(), st.states.clone())
            };
            for (lvl, code, msg) in alerts {
                (self.cb.on_alert)(lvl, &code, &msg);
            }
            (self.cb.on_update)(&name, snap);
            (self.cb.persist)(all);
        }
    }
}
