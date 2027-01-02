//! Single-writer atomic persistence under `~/.config/colab-slide/` (0o700 dirs, 0o600 files).

use crate::types::{
    abs_expand_path, default_settings_from_env, normalize_ccu_history, normalize_profile,
    normalize_settings_patch, now_ms, redact_secrets, safe_slug, MAX_CCU_SAMPLES, SEVEN_DAYS_MS,
};
use crate::util::{
    acquire_file_lock, append_rotated_mode, atomic_write_mode, ensure_dir_mode, format_iso_utc,
    home_dir,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const COMPACT_LINES_THRESHOLD: usize = 3000;
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

pub fn resolve_slide_home() -> PathBuf {
    if let Ok(env) = std::env::var("COLAB_SLIDE_HOME") {
        let trimmed = env.trim();
        if !trimmed.is_empty() {
            return abs_expand_path(trimmed);
        }
    }
    home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config/colab-slide")
}

struct JsonFileStore {
    path: PathBuf,
    lock_path: PathBuf,
    lock: Mutex<u64>,
}

impl JsonFileStore {
    fn new(path: PathBuf, lock_path: PathBuf) -> Self {
        Self {
            path,
            lock_path,
            lock: Mutex::new(0),
        }
    }

    fn load_or<F: FnOnce() -> Value>(&self, default_fn: F) -> Value {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let _flock = acquire_file_lock(&self.lock_path).ok();
        let Ok(raw) = fs::read_to_string(&self.path) else {
            return default_fn();
        };
        match serde_json::from_str::<Value>(&raw) {
            Ok(v) => v,
            Err(err) => {
                // Quarantine corrupt JSON instead of silently letting the next save overwrite user data.
                let quarantine = self
                    .path
                    .with_extension(format!("json.corrupt-{}", now_ms()));
                let _ = fs::rename(&self.path, &quarantine);
                eprintln!(
                    "[colab-slide] quarantined corrupt {} -> {}: {err}",
                    self.path.display(),
                    quarantine.display()
                );
                default_fn()
            }
        }
    }

    fn save(&self, data: &Value) {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let _flock = acquire_file_lock(&self.lock_path).ok();
        if let Ok(mut text) = serde_json::to_string_pretty(data) {
            text.push('\n');
            if let Err(err) = atomic_write_mode(&self.path, text.as_bytes(), 0o600) {
                eprintln!("[colab-slide] failed to persist {}: {err}", self.path.display());
            }
        }
    }

    /// Persist only if `seq` is at least the last written sequence number (prevents stale out-of-order overwrites).
    #[cfg_attr(not(test), allow(dead_code))]
    fn save_versioned(&self, seq: u64, data: &Value) -> bool {
        let mut last = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let _flock = acquire_file_lock(&self.lock_path).ok();
        if seq < *last {
            return false;
        }
        *last = seq;
        if let Ok(mut text) = serde_json::to_string_pretty(data) {
            text.push('\n');
            if let Err(err) = atomic_write_mode(&self.path, text.as_bytes(), 0o600) {
                eprintln!("[colab-slide] failed to persist {}: {err}", self.path.display());
                return false;
            }
            return true;
        }
        false
    }
}

pub struct SlideStore {
    pub home_dir: PathBuf,
    pub images_dir: PathBuf,
    pub notebooks_dir: PathBuf,
    pub ccu_history_path: PathBuf,
    pub log_path: PathBuf,
    pub lock_path: PathBuf,
    settings: JsonFileStore,
    profiles: JsonFileStore,
    queues: JsonFileStore,
    jobs: JsonFileStore,
    keepalive: JsonFileStore,
    bindings: JsonFileStore,
    log_lock: Mutex<()>,
    ccu_lock: Mutex<()>,
}

impl SlideStore {
    pub fn new(home_override: Option<PathBuf>) -> Self {
        let home_dir = home_override.unwrap_or_else(resolve_slide_home);
        let images_dir = home_dir.join("images");
        let notebooks_dir = home_dir.join("notebooks");
        let ccu_history_path = home_dir.join("ccu-history.jsonl");
        let log_path = home_dir.join("slide.log");
        let lock_path = home_dir.join(".lock");
        let store = Self {
            settings: JsonFileStore::new(home_dir.join("settings.json"), lock_path.clone()),
            profiles: JsonFileStore::new(home_dir.join("profiles.json"), lock_path.clone()),
            queues: JsonFileStore::new(home_dir.join("queues.json"), lock_path.clone()),
            jobs: JsonFileStore::new(home_dir.join("jobs.json"), lock_path.clone()),
            keepalive: JsonFileStore::new(home_dir.join("keepalive.json"), lock_path.clone()),
            bindings: JsonFileStore::new(home_dir.join("notebook-bindings.json"), lock_path.clone()),
            home_dir,
            images_dir,
            notebooks_dir,
            ccu_history_path,
            log_path,
            lock_path,
            log_lock: Mutex::new(()),
            ccu_lock: Mutex::new(()),
        };
        store.ensure_dirs();
        store
    }

    pub fn ensure_dirs(&self) {
        for p in [&self.home_dir, &self.images_dir, &self.notebooks_dir] {
            let _ = ensure_dir_mode(p, 0o700);
        }
    }

    pub fn scratch_notebook_path(&self, session_name: &str) -> PathBuf {
        self.ensure_dirs();
        self.notebooks_dir
            .join(format!("{}.ipynb", safe_slug(session_name, "scratch", 40)))
    }

    pub fn load_settings(&self) -> Value {
        let defaults = default_settings_from_env();
        let raw = self.settings.load_or(|| defaults.clone());
        match raw.as_object() {
            Some(map) => normalize_settings_patch(&defaults, map),
            None => defaults,
        }
    }

    pub fn save_settings(&self, settings: &Value) {
        self.settings.save(settings);
    }

    pub fn load_profiles(&self) -> Vec<Value> {
        let raw = self.profiles.load_or(|| Value::Array(Vec::new()));
        let Some(arr) = raw.as_array() else {
            return Vec::new();
        };
        arr.iter()
            .filter_map(Value::as_object)
            .filter_map(|m| normalize_profile(m).ok())
            .collect()
    }

    pub fn save_profiles(&self, profiles: &[Value]) {
        self.profiles.save(&Value::Array(profiles.to_vec()));
    }

    pub fn upsert_profile(&self, raw: &serde_json::Map<String, Value>) -> Result<Value, String> {
        let mut with_ts = raw.clone();
        with_ts.insert("updatedAt".to_owned(), Value::from(now_ms()));
        let mut prof = normalize_profile(&with_ts)?;
        let prof_id = prof["id"].as_str().unwrap_or("").to_owned();
        let prof_name_low = prof["name"].as_str().unwrap_or("").to_ascii_lowercase();
        let explicit_id = raw.get("id").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty());

        let mut items = self.load_profiles();
        let mut replaced = false;
        for cur in &mut items {
            let cur_id = cur["id"].as_str().unwrap_or("").to_owned();
            let cur_name_low = cur["name"].as_str().unwrap_or("").to_ascii_lowercase();
            if cur_id == prof_id || cur_name_low == prof_name_low {
                if !explicit_id {
                    if let Some(obj) = prof.as_object_mut() {
                        obj.insert("id".to_owned(), Value::String(cur_id));
                    }
                }
                *cur = prof.clone();
                replaced = true;
                break;
            }
        }
        if !replaced {
            items.push(prof.clone());
        }
        items.sort_by_key(|p| p["name"].as_str().unwrap_or("").to_ascii_lowercase());
        self.save_profiles(&items);
        Ok(prof)
    }

    pub fn delete_profile(&self, identifier: &str) -> bool {
        let key = identifier.trim().to_ascii_lowercase();
        let items = self.load_profiles();
        let kept: Vec<Value> = items
            .iter()
            .filter(|p| {
                p["id"].as_str().unwrap_or("").to_ascii_lowercase() != key
                    && p["name"].as_str().unwrap_or("").to_ascii_lowercase() != key
            })
            .cloned()
            .collect();
        if kept.len() == items.len() {
            return false;
        }
        self.save_profiles(&kept);
        true
    }

    pub fn find_profile(&self, identifier: &str) -> Option<Value> {
        let key = identifier.trim().to_ascii_lowercase();
        self.load_profiles().into_iter().find(|p| {
            p["id"].as_str().unwrap_or("").to_ascii_lowercase() == key
                || p["name"].as_str().unwrap_or("").to_ascii_lowercase() == key
        })
    }

    pub fn load_bindings(&self) -> BTreeMap<String, Value> {
        let raw = self.bindings.load_or(|| Value::Object(Default::default()));
        raw.as_object()
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }

    pub fn save_bindings(&self, bindings: &BTreeMap<String, Value>) {
        let obj: serde_json::Map<String, Value> = bindings.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        self.bindings.save(&Value::Object(obj));
    }

    pub fn load_queues(&self) -> Vec<Value> {
        self.queues
            .load_or(|| Value::Array(Vec::new()))
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    pub fn save_queues(&self, queues: &[Value]) {
        let cap = queues.len().min(30);
        self.queues.save(&Value::Array(queues[..cap].to_vec()));
    }

    pub fn load_jobs(&self) -> Vec<Value> {
        self.jobs
            .load_or(|| Value::Array(Vec::new()))
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    pub fn save_jobs(&self, jobs: &[Value]) {
        // list_locked sorts newest-first; keep the 100 newest jobs (matching save_queues).
        let cap = jobs.len().min(100);
        self.jobs.save(&Value::Array(jobs[..cap].to_vec()));
    }

    pub fn load_keepalive(&self) -> BTreeMap<String, Value> {
        let raw = self.keepalive.load_or(|| Value::Object(Default::default()));
        raw.as_object()
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }

    pub fn save_keepalive(&self, data: &BTreeMap<String, Value>) {
        let obj: serde_json::Map<String, Value> = data.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        self.keepalive.save(&Value::Object(obj));
    }

    pub fn load_ccu_history(&self) -> Vec<Value> {
        let _g = self.ccu_lock.lock().unwrap_or_else(|e| e.into_inner());
        let _flock = acquire_file_lock(&self.lock_path).ok();
        let Ok(raw) = fs::read_to_string(&self.ccu_history_path) else {
            return Vec::new();
        };
        let cutoff = now_ms().saturating_sub(SEVEN_DAYS_MS) as f64;
        let mut pts = Vec::new();
        let mut lines = 0usize;
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            lines += 1;
            if let Ok(item) = serde_json::from_str::<Value>(trimmed) {
                if item
                    .get("timestamp")
                    .and_then(Value::as_f64)
                    .is_some_and(|ts| ts >= cutoff)
                {
                    pts.push(item);
                }
            }
        }
        let retained = normalize_ccu_history(&pts, Some(MAX_CCU_SAMPLES));
        if lines > COMPACT_LINES_THRESHOLD {
            let mut payload = String::new();
            for s in &retained {
                if let Ok(line) = serde_json::to_string(s) {
                    payload.push_str(&line);
                    payload.push('\n');
                }
            }
            let _ = atomic_write_mode(&self.ccu_history_path, payload.as_bytes(), 0o600);
        }
        retained
    }

    pub fn append_ccu_sample(&self, sample: &Value) {
        let _g = self.ccu_lock.lock().unwrap_or_else(|e| e.into_inner());
        let _flock = acquire_file_lock(&self.lock_path).ok();
        self.ensure_dirs();
        if let Ok(mut line) = serde_json::to_string(sample) {
            line.push('\n');
            if let Ok(mut fh) = crate::util::open_append_mode(&self.ccu_history_path, Some(0o600)) {
                let _ = fh.write_all(line.as_bytes());
            }
        }
    }

    pub fn append_log(&self, level: &str, scope: &str, message: &str) {
        let _g = self.log_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_dirs();
        let ts = format_iso_utc(crate::util::now_epoch());
        let line = format!(
            "{ts} [{}] [{scope}] {}\n",
            level.to_ascii_uppercase(),
            redact_secrets(message)
        );
        append_rotated_mode(&self.log_path, line.as_bytes(), MAX_LOG_BYTES, Some(0o600));
    }
}

#[cfg(test)]
pub fn temp_store_for_path(path: &std::path::Path) -> SlideStore {
    SlideStore::new(Some(path.to_path_buf()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::now_nanos;
    use serde_json::json;

    #[test]
    fn persists_profiles_and_redacts_logs() {
        let dir = std::env::temp_dir().join(format!(
            "colab-slide-store-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        let store = SlideStore::new(Some(dir.clone()));

        let prof = store
            .upsert_profile(json!({
                "name": "Train A100",
                "candidates": [{ "gpu": "a100" }],
                "mode": "queue",
            }).as_object().unwrap())
            .unwrap();
        assert_eq!(prof["id"], "train-a100");
        assert!(store.find_profile("train a100").is_some());
        assert!(store.delete_profile("train-a100"));
        assert!(store.load_profiles().is_empty());

        store.append_log("info", "auth", "token=supersecrettoken123");
        let log = fs::read_to_string(&store.log_path).unwrap();
        assert!(!log.contains("supersecrettoken123"));
        assert!(log.contains("REDACTED"));

        // list_locked sorts newest-first; save_jobs must keep indices 0..100 (newest).
        let jobs: Vec<Value> = (0..120).map(|i| json!({ "jobId": format!("j-{i}"), "createdAt": 1000 - i })).collect();
        store.save_jobs(&jobs);
        let saved = store.load_jobs();
        assert_eq!(saved.len(), 100);
        assert_eq!(saved[0]["jobId"], "j-0");
        assert_eq!(saved[99]["jobId"], "j-99");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quarantines_corrupt_json_and_rejects_stale_versioned_writes() {
        let dir = std::env::temp_dir().join(format!(
            "colab-slide-corrupt-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        let store = SlideStore::new(Some(dir.clone()));
        let prof_path = dir.join("profiles.json");
        fs::write(&prof_path, "{ not valid json").unwrap();

        // Loading must return empty defaults AND quarantine the corrupt file rather than losing it.
        assert!(store.load_profiles().is_empty());
        assert!(!prof_path.exists());
        let quarantined = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().starts_with("profiles.json.corrupt-"));
        assert!(quarantined, "corrupt profiles.json should be quarantined");

        // Out-of-order versioned save must not overwrite a newer snapshot.
        let jf = JsonFileStore::new(dir.join("ver.json"), store.lock_path.clone());
        assert!(jf.save_versioned(2, &json!({ "v": 2 })));
        assert!(!jf.save_versioned(1, &json!({ "v": 1 })));
        assert_eq!(jf.load_or(|| json!({}))["v"], 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn cross_process_file_lock_blocks_contenders_until_dropped() {
        let dir = std::env::temp_dir().join(format!(
            "colab-slide-flock-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        let store = SlideStore::new(Some(dir.clone()));
        let guard = acquire_file_lock(&store.lock_path).expect("initial flock should succeed");
        assert!(
            crate::util::try_acquire_file_lock(&store.lock_path)
                .expect("non-blocking flock check should not error")
                .is_none(),
            "second handle must observe lock contention while first guard is held"
        );
        drop(guard);
        assert!(
            crate::util::try_acquire_file_lock(&store.lock_path)
                .expect("non-blocking flock after drop should not error")
                .is_some(),
            "lock must be available immediately after guard drops"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
