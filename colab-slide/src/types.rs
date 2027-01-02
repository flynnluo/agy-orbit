//! Shared constants, redaction, normalization, and stream text helpers for Colab Slide.

pub use crate::util::{redact_secrets, safe_slug};
pub use crate::util::now_ms_u64 as now_ms;
use crate::util::cap_head_tail;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub const APP_NAME: &str = "colab-slide";
pub const APP_DISPLAY_NAME: &str = "Colab Slide";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_URI: &str = "ui://colab-slide/app.html";

pub const GPU_OPTIONS: &[&str] = &["A100", "H100", "L4", "G4", "T4"];
pub const TPU_OPTIONS: &[&str] = &["v6e1", "v5e1"];
pub const HIGH_MEM_ONLY: &[&str] = &["L4", "V5E1", "V6E1"];
pub const VALID_PROBE_INTERVALS: &[i64] = &[0, 10, 30, 60, 180, 300];
pub const SEVEN_DAYS_MS: u64 = 7 * 24 * 60 * 60 * 1000;
pub const MAX_CCU_SAMPLES: usize = 2000;

pub const MAX_STREAM_TEXT_CHARS: usize = 256 * 1024;
const STREAM_HEAD_CHARS: usize = 64 * 1024;
const STREAM_TAIL_CHARS: usize = 192 * 1024;

/// Strongly-typed control-plane settings with lossless JSON round-trip for forward compatibility.
#[derive(Debug, Clone)]
pub struct SlideSettings {
    pub auth_provider: String,
    pub public_api: Option<bool>,
    pub probe_interval_sec: u64,
    pub prefer_ssh_probe: bool,
    pub default_keep_alive_mode: String,
    pub default_keep_alive_interval_min: i64,
    pub default_keep_alive_max_hours: f64,
    pub low_ccu_warn_threshold: f64,
    pub low_ccu_auto_stop_enabled: bool,
    pub low_ccu_auto_stop_threshold: f64,
    pub default_web_url: String,
    pub download_dir: String,
    pub queue_builder: Value,
    pub extra: Map<String, Value>,
}

impl SlideSettings {
    pub fn from_value(v: &Value) -> Self {
        let defaults = default_settings_from_env();
        let merged = match v.as_object() {
            Some(map) => normalize_settings_patch(&defaults, map),
            None => defaults,
        };
        let obj = merged.as_object();
        let known = [
            "authProvider",
            "publicApi",
            "probeIntervalSec",
            "preferSshProbe",
            "defaultKeepAliveMode",
            "defaultKeepAliveIntervalMin",
            "defaultKeepAliveMaxHours",
            "lowCcuWarnThreshold",
            "lowCcuAutoStopEnabled",
            "lowCcuAutoStopThreshold",
            "defaultWebUrl",
            "downloadDir",
            "queueBuilder",
        ];
        let mut extra = Map::new();
        if let Some(m) = v.as_object() {
            for (k, val) in m {
                if !known.contains(&k.as_str()) {
                    extra.insert(k.clone(), val.clone());
                }
            }
        }
        Self {
            auth_provider: obj
                .and_then(|m| m.get("authProvider"))
                .and_then(Value::as_str)
                .unwrap_or("oauth2")
                .to_owned(),
            public_api: obj.and_then(|m| m.get("publicApi")).and_then(Value::as_bool),
            probe_interval_sec: obj
                .and_then(|m| m.get("probeIntervalSec"))
                .and_then(Value::as_u64)
                .unwrap_or(60),
            prefer_ssh_probe: obj
                .and_then(|m| m.get("preferSshProbe"))
                .and_then(Value::as_bool)
                .unwrap_or(true),
            default_keep_alive_mode: obj
                .and_then(|m| m.get("defaultKeepAliveMode"))
                .and_then(Value::as_str)
                .unwrap_or("kernel")
                .to_owned(),
            default_keep_alive_interval_min: obj
                .and_then(|m| m.get("defaultKeepAliveIntervalMin"))
                .and_then(Value::as_i64)
                .unwrap_or(10),
            default_keep_alive_max_hours: obj
                .and_then(|m| m.get("defaultKeepAliveMaxHours"))
                .and_then(Value::as_f64)
                .unwrap_or(4.0),
            low_ccu_warn_threshold: obj
                .and_then(|m| m.get("lowCcuWarnThreshold"))
                .and_then(Value::as_f64)
                .unwrap_or(10.0),
            low_ccu_auto_stop_enabled: obj
                .and_then(|m| m.get("lowCcuAutoStopEnabled"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            low_ccu_auto_stop_threshold: obj
                .and_then(|m| m.get("lowCcuAutoStopThreshold"))
                .and_then(Value::as_f64)
                .unwrap_or(2.0),
            default_web_url: obj
                .and_then(|m| m.get("defaultWebUrl"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            download_dir: obj
                .and_then(|m| m.get("downloadDir"))
                .and_then(Value::as_str)
                .unwrap_or("~/Downloads")
                .to_owned(),
            queue_builder: obj
                .and_then(|m| m.get("queueBuilder"))
                .cloned()
                .unwrap_or_else(|| json!({})),
            extra,
        }
    }

    pub fn to_value(&self) -> Value {
        let mut m = self.extra.clone();
        m.insert("authProvider".to_owned(), json!(self.auth_provider));
        m.insert("publicApi".to_owned(), match self.public_api {
            Some(b) => Value::Bool(b),
            None => Value::Null,
        });
        m.insert("probeIntervalSec".to_owned(), json!(self.probe_interval_sec));
        m.insert("preferSshProbe".to_owned(), json!(self.prefer_ssh_probe));
        m.insert("defaultKeepAliveMode".to_owned(), json!(self.default_keep_alive_mode));
        m.insert("defaultKeepAliveIntervalMin".to_owned(), json!(self.default_keep_alive_interval_min));
        m.insert("defaultKeepAliveMaxHours".to_owned(), json!(self.default_keep_alive_max_hours));
        m.insert("lowCcuWarnThreshold".to_owned(), json!(self.low_ccu_warn_threshold));
        m.insert("lowCcuAutoStopEnabled".to_owned(), json!(self.low_ccu_auto_stop_enabled));
        m.insert("lowCcuAutoStopThreshold".to_owned(), json!(self.low_ccu_auto_stop_threshold));
        m.insert("defaultWebUrl".to_owned(), json!(self.default_web_url));
        m.insert("downloadDir".to_owned(), json!(self.download_dir));
        m.insert("queueBuilder".to_owned(), self.queue_builder.clone());
        Value::Object(m)
    }

    pub fn apply_patch(&self, patch: &Map<String, Value>) -> Self {
        let merged = normalize_settings_patch(&self.to_value(), patch);
        let mut next = Self::from_value(&merged);
        next.extra = self.extra.clone();
        next
    }
}

/// Strongly-typed CCU usage snapshot with lossless extra field preservation.
#[derive(Debug, Clone)]
pub struct UsageSnapshot {
    pub ok: bool,
    pub balance: Option<f64>,
    pub rate_hourly: Option<f64>,
    pub assignments_count: Option<u64>,
    pub estimated_hours: Option<f64>,
    pub eligible_gpus: Vec<String>,
    pub eligible_tpus: Vec<String>,
    pub sampled_at: Option<u64>,
    pub error: Option<String>,
    pub extra: Map<String, Value>,
}

impl UsageSnapshot {
    pub fn empty() -> Self {
        Self {
            ok: false,
            balance: None,
            rate_hourly: None,
            assignments_count: None,
            estimated_hours: None,
            eligible_gpus: Vec::new(),
            eligible_tpus: Vec::new(),
            sampled_at: None,
            error: None,
            extra: Map::new(),
        }
    }

    pub fn from_value(v: &Value) -> Self {
        let known = [
            "ok",
            "balance",
            "rateHourly",
            "assignmentsCount",
            "estimatedHours",
            "eligibleGpus",
            "eligibleTpus",
            "sampledAt",
            "error",
        ];
        let obj = v.as_object();
        let mut extra = Map::new();
        if let Some(m) = obj {
            for (k, val) in m {
                if !known.contains(&k.as_str()) {
                    extra.insert(k.clone(), val.clone());
                }
            }
        }
        Self {
            ok: obj.and_then(|m| m.get("ok")).and_then(Value::as_bool).unwrap_or(false),
            balance: obj.and_then(|m| m.get("balance")).and_then(Value::as_f64).filter(|n| n.is_finite()),
            rate_hourly: obj.and_then(|m| m.get("rateHourly")).and_then(Value::as_f64).filter(|n| n.is_finite()),
            assignments_count: obj.and_then(|m| m.get("assignmentsCount")).and_then(Value::as_u64),
            estimated_hours: obj.and_then(|m| m.get("estimatedHours")).and_then(Value::as_f64).filter(|n| n.is_finite()),
            eligible_gpus: obj
                .and_then(|m| m.get("eligibleGpus"))
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default(),
            eligible_tpus: obj
                .and_then(|m| m.get("eligibleTpus"))
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default(),
            sampled_at: obj.and_then(|m| m.get("sampledAt")).and_then(Value::as_u64),
            error: obj.and_then(|m| m.get("error")).and_then(Value::as_str).map(str::to_owned),
            extra,
        }
    }

    pub fn to_value(&self) -> Value {
        let mut m = self.extra.clone();
        m.insert("ok".to_owned(), Value::Bool(self.ok));
        if let Some(b) = self.balance {
            m.insert("balance".to_owned(), json!(b));
        }
        if let Some(r) = self.rate_hourly {
            m.insert("rateHourly".to_owned(), json!(r));
        }
        if let Some(c) = self.assignments_count {
            m.insert("assignmentsCount".to_owned(), json!(c));
        }
        if let Some(h) = self.estimated_hours {
            m.insert("estimatedHours".to_owned(), json!(h));
        } else if self.ok {
            m.insert("estimatedHours".to_owned(), Value::Null);
        }
        if !self.eligible_gpus.is_empty() || self.ok {
            m.insert("eligibleGpus".to_owned(), json!(self.eligible_gpus));
        }
        if !self.eligible_tpus.is_empty() || self.ok {
            m.insert("eligibleTpus".to_owned(), json!(self.eligible_tpus));
        }
        if let Some(ts) = self.sampled_at {
            m.insert("sampledAt".to_owned(), json!(ts));
        }
        if let Some(ref e) = self.error {
            m.insert("error".to_owned(), json!(e));
        }
        Value::Object(m)
    }
}

/// Strongly-typed Colab Web auto-adopt watch state.
#[derive(Debug, Clone)]
pub struct WebWatchState {
    pub id: String,
    pub status: String,
    pub active: bool,
    pub started_at: u64,
    pub expires_at: u64,
    pub timeout_sec: u64,
    pub preferred_name: Option<String>,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub web_url: String,
    pub adopted_session: Option<Value>,
    pub error: Option<String>,
    pub updated_at: u64,
}

impl WebWatchState {
    pub fn to_value(&self) -> Value {
        json!({
            "id": self.id,
            "status": self.status,
            "active": self.active,
            "startedAt": self.started_at,
            "expiresAt": self.expires_at,
            "timeoutSec": self.timeout_sec,
            "preferredName": self.preferred_name,
            "profileId": self.profile_id,
            "profileName": self.profile_name,
            "webUrl": self.web_url,
            "adoptedSession": self.adopted_session,
            "error": self.error,
            "updatedAt": self.updated_at,
        })
    }
}

pub fn slug_alnum(text: &str) -> String {
    let s: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if s.is_empty() {
        "vm".to_owned()
    } else {
        s
    }
}

pub fn format_candidate_label(c: &Value) -> String {
    let obj = c.as_object();
    let cpu = obj.and_then(|o| o.get("cpu")).and_then(Value::as_bool) == Some(true);
    let gpu = obj.and_then(|o| o.get("gpu")).and_then(Value::as_str).filter(|s| !s.is_empty());
    let tpu = obj.and_then(|o| o.get("tpu")).and_then(Value::as_str).filter(|s| !s.is_empty());
    let high_mem = obj.and_then(|o| o.get("highMem")).and_then(Value::as_bool) == Some(true);
    if cpu || (gpu.is_none() && tpu.is_none()) {
        return if high_mem { "CPU-HM" } else { "CPU" }.to_owned();
    }
    let base = tpu.or(gpu).unwrap_or("CPU").to_ascii_uppercase();
    if high_mem && !HIGH_MEM_ONLY.contains(&base.as_str()) {
        format!("{base}-HM")
    } else {
        base
    }
}

#[cfg(test)]
fn percent_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 3 / 2);
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0xf) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
pub fn build_web_url(endpoint: &str, host: &str) -> String {
    let host_clean = host.trim_end_matches('/');
    let backend_path = format!("/tun/m/{endpoint}");
    let dbu = percent_encode_component(&backend_path);
    format!("{host_clean}/notebooks/empty.ipynb?dbu={dbu}#datalabBackendUrl={host_clean}{backend_path}")
}

pub fn normalize_ccu_history(samples: &[Value], limit: Option<usize>) -> Vec<Value> {
    let mut by_ts: BTreeMap<i64, Value> = BTreeMap::new();
    for s in samples {
        let Some(obj) = s.as_object() else {
            continue;
        };
        let (Some(ts), Some(bal), Some(rate)) = (
            obj.get("timestamp").and_then(Value::as_f64).filter(|v| v.is_finite()),
            obj.get("balance").and_then(Value::as_f64).filter(|v| v.is_finite()),
            obj.get("rateHourly").and_then(Value::as_f64).filter(|v| v.is_finite()),
        ) else {
            continue;
        };
        let ts_i = ts as i64;
        let count = obj
            .get("assignmentsCount")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        by_ts.insert(
            ts_i,
            json!({
                "timestamp": ts_i,
                "balance": bal,
                "rateHourly": rate,
                "assignmentsCount": count,
            }),
        );
    }
    let mut ordered: Vec<Value> = by_ts.into_values().collect();
    if let Some(lim) = limit.filter(|&l| l > 0 && ordered.len() > l) {
        let drop_n = ordered.len() - lim;
        ordered.drain(0..drop_n);
    }
    ordered
}

pub fn clamp_num(val: Option<&Value>, lo: f64, hi: f64, fallback: f64) -> f64 {
    match val.and_then(Value::as_f64).filter(|v| v.is_finite()) {
        Some(n) => n.clamp(lo, hi),
        None => fallback,
    }
}

pub fn is_valid_env_key(k: &str) -> bool {
    let mut chars = k.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn normalize_env_map(raw: Option<&Value>) -> Option<Map<String, Value>> {
    let obj = raw?.as_object()?;
    let mut out = Map::new();
    for (k, v) in obj {
        if is_valid_env_key(k) {
            if let Some(s) = v.as_str() {
                out.insert(k.clone(), Value::String(s.to_owned()));
            }
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

pub fn default_settings_from_env() -> Value {
    let auth_env = std::env::var("COLAB_AUTH").unwrap_or_default();
    let auth = if auth_env.trim().eq_ignore_ascii_case("adc") {
        "adc"
    } else {
        "oauth2"
    };
    let public_api = match std::env::var("COLAB_PUBLIC_API") {
        Ok(raw) if !raw.trim().is_empty() => {
            let low = raw.trim().to_ascii_lowercase();
            json!(matches!(low.as_str(), "1" | "true" | "yes" | "on"))
        }
        _ => Value::Null,
    };
    json!({
        "authProvider": auth,
        "publicApi": public_api,
        "probeIntervalSec": 60,
        "preferSshProbe": true,
        "defaultKeepAliveMode": "kernel",
        "defaultKeepAliveIntervalMin": 10,
        "defaultKeepAliveMaxHours": 4.0,
        "lowCcuWarnThreshold": 10.0,
        "lowCcuAutoStopEnabled": false,
        "lowCcuAutoStopThreshold": 2.0,
        "defaultWebUrl": "",
        "downloadDir": "~/Downloads",
        "queueBuilder": {
            "mode": "fallback",
            "pollIntervalSec": 45,
            "maxWaitMin": 60,
            "candidates": [
                { "gpu": "A100", "highMem": true },
                { "gpu": "L4" },
                { "gpu": "T4" }
            ]
        }
    })
}

pub fn normalize_settings_patch(current: &Value, patch: &Map<String, Value>) -> Value {
    let mut nxt = current.as_object().cloned().unwrap_or_default();
    if let Some(ap) = patch.get("authProvider").and_then(Value::as_str) {
        if matches!(ap, "oauth2" | "adc") {
            nxt.insert("authProvider".to_owned(), json!(ap));
        }
    }
    if let Some(pa) = patch.get("publicApi") {
        if pa.is_null() || pa.is_boolean() {
            nxt.insert("publicApi".to_owned(), pa.clone());
        }
    }
    if let Some(iv) = patch.get("probeIntervalSec").and_then(Value::as_f64).filter(|v| v.is_finite()) {
        let iv_i = iv as i64;
        if VALID_PROBE_INTERVALS.contains(&iv_i) {
            nxt.insert("probeIntervalSec".to_owned(), json!(iv_i));
        }
    }
    if let Some(b) = patch.get("preferSshProbe").and_then(Value::as_bool) {
        nxt.insert("preferSshProbe".to_owned(), json!(b));
    }
    if let Some(m) = patch.get("defaultKeepAliveMode").and_then(Value::as_str) {
        if matches!(m, "kernel" | "ssh") {
            nxt.insert("defaultKeepAliveMode".to_owned(), json!(m));
        }
    }
    if patch.contains_key("defaultKeepAliveIntervalMin") {
        let fb = current.get("defaultKeepAliveIntervalMin").and_then(Value::as_f64).unwrap_or(10.0);
        let v = clamp_num(patch.get("defaultKeepAliveIntervalMin"), 2.0, 30.0, fb).round() as i64;
        nxt.insert("defaultKeepAliveIntervalMin".to_owned(), json!(v));
    }
    if patch.contains_key("defaultKeepAliveMaxHours") {
        let fb = current.get("defaultKeepAliveMaxHours").and_then(Value::as_f64).unwrap_or(4.0);
        let v = clamp_num(patch.get("defaultKeepAliveMaxHours"), 0.5, 24.0, fb);
        nxt.insert("defaultKeepAliveMaxHours".to_owned(), json!(v));
    }
    if patch.contains_key("lowCcuWarnThreshold") {
        let fb = current.get("lowCcuWarnThreshold").and_then(Value::as_f64).unwrap_or(10.0);
        let v = clamp_num(patch.get("lowCcuWarnThreshold"), 0.0, 10_000.0, fb);
        nxt.insert("lowCcuWarnThreshold".to_owned(), json!(v));
    }
    if let Some(b) = patch.get("lowCcuAutoStopEnabled").and_then(Value::as_bool) {
        nxt.insert("lowCcuAutoStopEnabled".to_owned(), json!(b));
    }
    if patch.contains_key("lowCcuAutoStopThreshold") {
        let fb = current.get("lowCcuAutoStopThreshold").and_then(Value::as_f64).unwrap_or(2.0);
        let v = clamp_num(patch.get("lowCcuAutoStopThreshold"), 0.0, 10_000.0, fb);
        nxt.insert("lowCcuAutoStopThreshold".to_owned(), json!(v));
    }
    if let Some(raw_url) = patch.get("defaultWebUrl").and_then(Value::as_str) {
        let trimmed: String = raw_url.trim().chars().take(512).collect();
        if trimmed.is_empty() || trimmed.starts_with("https://") || trimmed.starts_with("http://") {
            nxt.insert("defaultWebUrl".to_owned(), json!(trimmed));
        }
    }
    if let Some(raw_dl) = patch.get("downloadDir").and_then(Value::as_str) {
        let trimmed: String = raw_dl.trim().chars().take(256).collect();
        nxt.insert(
            "downloadDir".to_owned(),
            json!(if trimmed.is_empty() { "~/Downloads" } else { &trimmed }),
        );
    }
    if let Some(qb) = patch.get("queueBuilder").and_then(Value::as_object) {
        let mode = if qb.get("mode").and_then(Value::as_str) == Some("queue") {
            "queue"
        } else {
            "fallback"
        };
        let mut cands = normalize_candidates(qb.get("candidates"));
        if cands.is_empty() {
            cands = vec![
                json!({ "gpu": "A100", "highMem": true }),
                json!({ "gpu": "L4" }),
                json!({ "gpu": "T4" }),
            ];
        }
        let prev_qb = current.get("queueBuilder").and_then(Value::as_object);
        let fb_poll = prev_qb.and_then(|o| o.get("pollIntervalSec")).and_then(Value::as_f64).unwrap_or(45.0);
        let fb_wait = prev_qb.and_then(|o| o.get("maxWaitMin")).and_then(Value::as_f64).unwrap_or(60.0);
        let poll_s = clamp_num(qb.get("pollIntervalSec"), 10.0, 300.0, fb_poll).round() as i64;
        let max_w = clamp_num(qb.get("maxWaitMin"), 1.0, 360.0, fb_wait).round() as i64;
        nxt.insert(
            "queueBuilder".to_owned(),
            json!({ "mode": mode, "pollIntervalSec": poll_s, "maxWaitMin": max_w, "candidates": cands }),
        );
    }
    Value::Object(nxt)
}

pub fn normalize_profile(raw: &Map<String, Value>) -> Result<Value, String> {
    let name: String = raw
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(48)
        .collect();
    if name.is_empty() {
        return Err("Profile name is required.".to_owned());
    }
    let id_src = raw
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| name.to_ascii_lowercase());
    let pid = safe_slug(&id_src, "profile", 48);
    let mut candidates = normalize_candidates(raw.get("candidates"));
    if candidates.is_empty() {
        candidates = vec![json!({"gpu": "T4"}), json!({"cpu": true})];
    }
    let mode = if raw.get("mode").and_then(Value::as_str) == Some("queue") {
        "queue"
    } else {
        "fallback"
    };
    let ka_raw = raw.get("keepAlive").and_then(Value::as_object);
    let keep_alive = json!({
        "enabled": ka_raw.and_then(|o| o.get("enabled")).and_then(Value::as_bool).unwrap_or(false),
        "mode": if ka_raw.and_then(|o| o.get("mode")).and_then(Value::as_str) == Some("ssh") { "ssh" } else { "kernel" },
        "intervalMin": clamp_num(ka_raw.and_then(|o| o.get("intervalMin")), 2.0, 30.0, 10.0).round() as i64,
        "maxHours": clamp_num(ka_raw.and_then(|o| o.get("maxHours")), 0.5, 24.0, 4.0),
        "stopOnExpire": ka_raw.and_then(|o| o.get("stopOnExpire")).and_then(Value::as_bool).unwrap_or(false),
    });
    let uploads: Vec<Value> = raw
        .get("uploads")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_object)
                .filter_map(|o| {
                    let lp = o.get("localPath").and_then(Value::as_str)?.trim();
                    let rp = o.get("remotePath").and_then(Value::as_str)?.trim();
                    if lp.is_empty() || rp.is_empty() {
                        None
                    } else {
                        Some(json!({ "localPath": lp, "remotePath": rp }))
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let outputs: Vec<Value> = raw
        .get("outputs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_object)
                .filter_map(|o| {
                    let rp = o.get("remotePath").and_then(Value::as_str)?.trim();
                    let lp = o.get("localPath").and_then(Value::as_str)?.trim();
                    if lp.is_empty() || rp.is_empty() {
                        None
                    } else {
                        Some(json!({
                            "remotePath": rp,
                            "localPath": lp,
                            "tarGz": o.get("tarGz").and_then(Value::as_bool).unwrap_or(false),
                        }))
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let args: Vec<Value> = raw
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|a| {
                    if let Some(s) = a.as_str() {
                        json!(s)
                    } else {
                        json!(a.to_string())
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let startup_script = raw
        .get("startupScript")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let web_url = raw
        .get("webUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
        .map(|s| s.chars().take(512).collect::<String>());
    let env_vars = normalize_env_map(raw.get("envVars")).unwrap_or_default();
    let desc: String = raw
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(160)
        .collect();
    let updated_at = raw
        .get("updatedAt")
        .and_then(Value::as_u64)
        .filter(|&v| v > 0)
        .unwrap_or_else(now_ms);
    Ok(json!({
        "id": pid,
        "name": name,
        "description": desc,
        "candidates": candidates,
        "mode": mode,
        "pollIntervalSec": clamp_num(raw.get("pollIntervalSec"), 10.0, 300.0, 45.0).round() as i64,
        "maxWaitMin": clamp_num(raw.get("maxWaitMin"), 1.0, 360.0, 60.0).round() as i64,
        "keepAlive": keep_alive,
        "startupScript": startup_script,
        "webUrl": web_url,
        "args": args,
        "envVars": env_vars,
        "uploads": uploads,
        "outputs": outputs,
        "updatedAt": updated_at,
    }))
}

pub fn normalize_candidates(raw: Option<&Value>) -> Vec<Value> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let high_mem = obj.get("highMem").and_then(Value::as_bool) == Some(true);
        if let Some(gpu) = obj
            .get("gpu")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let mut m = Map::new();
            m.insert("gpu".to_owned(), json!(gpu.to_uppercase()));
            if high_mem {
                m.insert("highMem".to_owned(), json!(true));
            }
            out.push(Value::Object(m));
        } else if let Some(tpu) = obj
            .get("tpu")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let mut m = Map::new();
            m.insert("tpu".to_owned(), json!(tpu.to_lowercase()));
            if high_mem {
                m.insert("highMem".to_owned(), json!(true));
            }
            out.push(Value::Object(m));
        } else if obj.get("cpu").and_then(Value::as_bool) == Some(true) {
            let mut m = Map::new();
            m.insert("cpu".to_owned(), json!(true));
            if high_mem {
                m.insert("highMem".to_owned(), json!(true));
            }
            out.push(Value::Object(m));
        }
    }
    out
}

pub fn expand_home(p: &str) -> std::path::PathBuf {
    let trimmed = p.trim();
    if trimmed == "~" || trimmed.starts_with("~/") {
        if let Some(home) = crate::util::home_dir() {
            if trimmed == "~" {
                return home;
            }
            return home.join(&trimmed[2..]);
        }
    }
    std::path::PathBuf::from(trimmed)
}

pub fn abs_expand_path(p: &str) -> std::path::PathBuf {
    let expanded = expand_home(p);
    if expanded.is_absolute() {
        expanded
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| std::path::PathBuf::from("."))
            .join(expanded)
    }
}

pub fn collapse_carriage_returns(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    let normalized = text.replace("\r\n", "\n");
    if !normalized.contains('\r') {
        return normalized;
    }
    let mut lines: Vec<String> = Vec::new();
    for line in normalized.split('\n') {
        if !line.contains('\r') {
            lines.push(line.to_owned());
            continue;
        }
        let ends_with_cr = line.ends_with('\r');
        let core = if ends_with_cr {
            &line[..line.len() - 1]
        } else {
            line
        };
        let collapsed = match core.rfind('\r') {
            Some(idx) => &core[idx + 1..],
            None => core,
        };
        if ends_with_cr {
            lines.push(format!("{collapsed}\r"));
        } else {
            lines.push(collapsed.to_owned());
        }
    }
    lines.join("\n")
}

pub fn cap_stream_text(text: &str) -> String {
    cap_head_tail(
        text,
        MAX_STREAM_TEXT_CHARS,
        STREAM_HEAD_CHARS,
        STREAM_TAIL_CHARS,
        |dropped| format!("\n... [truncated {dropped} chars] ...\n"),
    )
}

pub fn append_exec_output(outputs: &mut Vec<Value>, mut entry: Value) {
    let is_stream = entry.get("type").and_then(Value::as_str) == Some("stream");
    if is_stream {
        let stream_name = entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("stdout")
            .to_owned();
        let raw_next = entry
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();

        if let Some(prev) = outputs.last_mut().and_then(Value::as_object_mut) {
            let prev_is_same = prev.get("type").and_then(Value::as_str) == Some("stream")
                && prev.get("name").and_then(Value::as_str).unwrap_or("stdout") == stream_name;
            if prev_is_same {
                let prev_text = prev.get("text").and_then(Value::as_str).unwrap_or("");
                let merged = collapse_carriage_returns(&format!("{prev_text}{raw_next}"));
                let capped = cap_stream_text(&merged);
                prev.insert("text".to_owned(), Value::String(capped));
                return;
            }
        }

        let collapsed = collapse_carriage_returns(&raw_next);
        if let Some(obj) = entry.as_object_mut() {
            obj.insert("text".to_owned(), Value::String(cap_stream_text(&collapsed)));
        }
        outputs.push(entry);
        return;
    }

    outputs.push(entry);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_candidates_and_labels() {
        let raw = json!([
            { "gpu": "a100", "highMem": true },
            { "gpu": "L4", "highMem": true },
            { "tpu": "V6E1" },
            { "cpu": true },
            { "invalid": 1 }
        ]);
        let norm = normalize_candidates(Some(&raw));
        assert_eq!(
            norm,
            vec![
                json!({ "gpu": "A100", "highMem": true }),
                json!({ "gpu": "L4", "highMem": true }),
                json!({ "tpu": "v6e1" }),
                json!({ "cpu": true }),
            ]
        );
        assert_eq!(format_candidate_label(&norm[0]), "A100-HM");
        assert_eq!(format_candidate_label(&norm[1]), "L4");
        assert_eq!(format_candidate_label(&norm[2]), "V6E1");
        assert_eq!(format_candidate_label(&norm[3]), "CPU");
    }

    #[test]
    fn builds_web_url_and_normalizes_ccu_and_settings() {
        let url = build_web_url("ep-123", "https://colab.research.google.com/");
        assert!(url.contains("dbu=%2Ftun%2Fm%2Fep-123"));
        assert!(url.ends_with("#datalabBackendUrl=https://colab.research.google.com/tun/m/ep-123"));

        let hist = normalize_ccu_history(
            &[
                json!({ "timestamp": 200, "balance": 10.0, "rateHourly": 1.0, "assignmentsCount": 1 }),
                json!({ "timestamp": 100, "balance": 11.0, "rateHourly": 1.0 }),
                json!({ "timestamp": 200, "balance": 9.5, "rateHourly": 1.5, "assignmentsCount": 2 }),
                json!({ "timestamp": "bad" }),
            ],
            Some(2),
        );
        assert_eq!(hist.len(), 2);
        assert_eq!(hist[0]["timestamp"], 100);
        assert_eq!(hist[1]["balance"], 9.5);

        let cur = default_settings_from_env();
        let patch: Map<String, Value> = serde_json::from_value(json!({
            "probeIntervalSec": 180,
            "defaultKeepAliveIntervalMin": 999,
            "defaultKeepAliveMaxHours": 0.1,
            "lowCcuAutoStopEnabled": true,
        }))
        .unwrap();
        let nxt = normalize_settings_patch(&cur, &patch);
        assert_eq!(nxt["probeIntervalSec"], 180);
        assert_eq!(nxt["defaultKeepAliveIntervalMin"], 30);
        assert_eq!(nxt["defaultKeepAliveMaxHours"], 0.5);
        assert_eq!(nxt["lowCcuAutoStopEnabled"], true);
    }

    #[test]
    fn merges_stream_outputs_and_collapses_tqdm_cr() {
        let mut outs = Vec::new();
        append_exec_output(&mut outs, json!({ "type": "stream", "name": "stdout", "text": "10%\r50%" }));
        append_exec_output(&mut outs, json!({ "type": "stream", "name": "stdout", "text": "\r100%\n" }));
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0]["text"], "100%\n");

        append_exec_output(&mut outs, json!({ "type": "stream", "name": "stderr", "text": "warn\n" }));
        assert_eq!(outs.len(), 2);
    }

    #[test]
    fn settings_patch_normalizes_queue_builder() {
        let base = default_settings_from_env();
        assert_eq!(base["queueBuilder"]["mode"], "fallback");
        let patch = json!({
            "queueBuilder": {
                "mode": "queue",
                "candidates": [{ "gpu": "H100" }]
            }
        });
        let updated = normalize_settings_patch(&base, patch.as_object().unwrap());
        assert_eq!(updated["queueBuilder"]["mode"], "queue");
        assert_eq!(updated["queueBuilder"]["candidates"][0]["gpu"], "H100");
        let empty_patch = json!({ "queueBuilder": { "mode": "bogus", "candidates": [] } });
        let fallback = normalize_settings_patch(&updated, empty_patch.as_object().unwrap());
        assert_eq!(fallback["queueBuilder"]["mode"], "fallback");
        assert!(!fallback["queueBuilder"]["candidates"].as_array().unwrap().is_empty());
    }

    #[test]
    fn typed_settings_usage_and_watch_roundtrip_preserves_extra_fields() {
        let raw = json!({
            "authProvider": "adc",
            "probeIntervalSec": 30,
            "lowCcuAutoStopEnabled": true,
            "lowCcuAutoStopThreshold": 4.5,
            "futureCustomFlag": "kept"
        });
        let s = SlideSettings::from_value(&raw);
        assert_eq!(s.auth_provider, "adc");
        assert_eq!(s.probe_interval_sec, 30);
        assert!(s.low_ccu_auto_stop_enabled);
        let patched = s.apply_patch(json!({ "downloadDir": "/tmp/dl" }).as_object().unwrap());
        assert_eq!(patched.download_dir, "/tmp/dl");
        let back = patched.to_value();
        assert_eq!(back["futureCustomFlag"], "kept");
        assert_eq!(back["authProvider"], "adc");

        let u = UsageSnapshot::from_value(&json!({
            "ok": true,
            "balance": 99.5,
            "rateHourly": 1.25,
            "eligibleGpus": ["A100", "T4"],
            "sampledAt": 123456,
            "extraVendorField": 7
        }));
        assert!(u.ok);
        assert_eq!(u.eligible_gpus, vec!["A100", "T4"]);
        assert_eq!(u.sampled_at, Some(123456));
        assert_eq!(u.to_value()["extraVendorField"], 7);

        let w = WebWatchState {
            id: "w-1".to_owned(),
            status: "watching".to_owned(),
            active: true,
            started_at: 100,
            expires_at: 200,
            timeout_sec: 100,
            preferred_name: Some("gpu-1".to_owned()),
            profile_id: None,
            profile_name: None,
            web_url: "https://colab.research.google.com/".to_owned(),
            adopted_session: None,
            error: None,
            updated_at: 100,
        };
        let wv = w.to_value();
        assert_eq!(wv["id"], "w-1");
        assert_eq!(wv["active"], true);
        assert_eq!(wv["preferredName"], "gpu-1");
    }
}
