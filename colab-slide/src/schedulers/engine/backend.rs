//! `ColabBackend` implementation backed by the slim Python `colab_cli` shim.

use crate::schedulers::ColabBackend;
use crate::shim::ShimClient;
use crate::ssh::detect_ssh_env;
use crate::types::redact_secrets;
use crate::mcp_stdio::CancelToken;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

pub struct ShimBackend {
    pub shim: Arc<ShimClient>,
    config_path: Mutex<Option<String>>,
    colab_bin: Mutex<Option<String>>,
}

impl ShimBackend {
    pub fn new(shim: Arc<ShimClient>) -> Arc<Self> {
        Arc::new(Self {
            shim,
            config_path: Mutex::new(None),
            colab_bin: Mutex::new(None),
        })
    }

    fn cache_config_meta(&self, val: &Value) {
        if let Some(cp) = val.get("configPath").and_then(Value::as_str) {
            if let Ok(mut g) = self.config_path.lock() {
                *g = Some(cp.to_owned());
            }
        }
        if let Some(cb) = val.get("colabBin").and_then(Value::as_str) {
            if let Ok(mut g) = self.colab_bin.lock() {
                *g = Some(cb.to_owned());
            }
        }
    }

    fn call_ok(&self, method: &str, params: Value, timeout_ms: u64, cancel: Option<&CancelToken>) -> Value {
        match self.shim.call(method, params, timeout_ms, cancel) {
            Ok(v) => v,
            Err(e) => json!({ "ok": false, "error": redact_secrets(&e) }),
        }
    }
}

impl ColabBackend for ShimBackend {
    fn python_bin(&self) -> Option<&str> {
        Some(self.shim.python_bin.as_str())
    }

    fn config_path(&self) -> Option<String> {
        self.config_path.lock().ok().and_then(|g| g.clone())
    }

    fn colab_bin(&self) -> Option<String> {
        self.colab_bin.lock().ok().and_then(|g| g.clone())
    }

    fn configure(&self, auth_provider: &str, public_api: Option<bool>) -> Value {
        let res = self.call_ok(
            "configure",
            json!({ "authProvider": auth_provider, "publicApi": public_api }),
            15_000,
            None,
        );
        self.cache_config_meta(&res);
        res
    }

    fn get_usage(&self) -> Value {
        self.call_ok("get_usage", json!({}), 25_000, None)
    }

    fn list_endpoints(&self) -> Value {
        self.call_ok("list_endpoints", json!({}), 20_000, None)
    }

    fn sync_sessions(&self) -> Value {
        self.call_ok("sync_sessions", json!({}), 25_000, None)
    }

    fn assign_once(
        &self,
        name: &str,
        candidate: &Value,
        before_endpoints: Option<&[String]>,
        notebook_hash: &str,
        cancel_flag: Arc<AtomicBool>,
    ) -> Value {
        if cancel_flag.load(Ordering::SeqCst) {
            return json!({ "ok": false, "errorKind": "cancelled", "error": "Allocation cancelled before start." });
        }
        // Mirror the per-attempt AtomicBool into a CancelToken so `shim.call` sends `cancel_rpc`
        // (setting Python's `cancel_flag`, which auto-unassigns any late allocation).
        let cancel_tok = CancelToken::default();
        let done_pair = Arc::new((Mutex::new(false), Condvar::new()));
        let watcher_tok = cancel_tok.clone();
        let watcher_done = Arc::clone(&done_pair);
        let watcher = thread::spawn(move || {
            let (m, cv) = &*watcher_done;
            let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
            while !*g {
                if cancel_flag.load(Ordering::SeqCst) {
                    watcher_tok.cancel();
                    break;
                }
                let (next, _) = cv
                    .wait_timeout(g, Duration::from_millis(50))
                    .unwrap_or_else(|e| e.into_inner());
                g = next;
            }
        });

        // Engine assign guard is 90s; give the RPC 100s (+10s grace) so the engine guard fires first.
        let res = self.call_ok(
            "assign_once",
            json!({
                "name": name,
                "gpu": candidate.get("gpu"),
                "tpu": candidate.get("tpu"),
                "highMem": candidate.get("highMem").and_then(Value::as_bool).unwrap_or(false),
                "beforeEndpoints": before_endpoints,
                "notebookHash": notebook_hash,
            }),
            100_000,
            Some(&cancel_tok),
        );

        let (m, cv) = &*done_pair;
        if let Ok(mut g) = m.lock() {
            *g = true;
            cv.notify_all();
        }
        let _ = watcher.join();
        res
    }

    fn stop_session(&self, name: Option<&str>, endpoint: Option<&str>, reason: &str) -> Value {
        self.call_ok(
            "stop_session",
            json!({ "name": name, "endpoint": endpoint, "reason": reason }),
            45_000,
            None,
        )
    }

    fn adopt_orphan(&self, endpoint: &str, name: Option<&str>) -> Value {
        self.call_ok("adopt_orphan", json!({ "endpoint": endpoint, "name": name }), 25_000, None)
    }

    fn rename_session(&self, old_name: &str, new_name: &str) -> Value {
        self.call_ok(
            "rename_session",
            json!({ "oldName": old_name, "newName": new_name }),
            15_000,
            None,
        )
    }

    fn get_web_url(&self, name: Option<&str>, endpoint: Option<&str>) -> Value {
        self.call_ok("get_web_url", json!({ "name": name, "endpoint": endpoint }), 15_000, None)
    }

    fn get_history(&self, name: &str, limit: usize) -> Value {
        self.call_ok("get_history", json!({ "name": name, "limit": limit }), 15_000, None)
    }

    fn diagnostics(&self, check_tokeninfo: bool) -> Value {
        let mut res = self.call_ok("diagnostics", json!({ "checkTokenInfo": check_tokeninfo }), 25_000, None);
        if let Some(cfg) = res.get("config") {
            self.cache_config_meta(cfg);
        }
        if let Some(obj) = res.as_object_mut() {
            obj.insert("ssh".to_owned(), detect_ssh_env(true));
        }
        res
    }

    fn run_silent(&self, name: &str, code: &str, origin: &str, timeout_sec: f64) -> Value {
        let tm = ((timeout_sec * 1000.0) as u64).max(5_000) + 5_000;
        self.call_ok(
            "run_silent",
            json!({ "name": name, "code": code, "origin": origin, "timeoutSec": timeout_sec }),
            tm,
            None,
        )
    }

    fn execute(&self, params: Value, cancel: Option<&CancelToken>) -> Value {
        let tm = params
            .get("timeoutSec")
            .and_then(Value::as_f64)
            .map(|s| ((s * 1000.0) as u64).max(60_000))
            .unwrap_or(1_800_000);
        self.call_ok("execute", params, tm, cancel)
    }

    fn interrupt(&self, name: &str) -> Value {
        self.call_ok("interrupt", json!({ "name": name }), 15_000, None)
    }

    fn restart_kernel(&self, name: &str) -> Value {
        self.call_ok("restart_kernel", json!({ "name": name }), 45_000, None)
    }

    fn files_ls(&self, name: &str, path: &str) -> Value {
        self.call_ok("files_ls", json!({ "name": name, "path": path }), 30_000, None)
    }

    fn files_upload(&self, name: &str, local_path: &str, remote_path: &str) -> Value {
        self.call_ok(
            "files_upload",
            json!({ "name": name, "localPath": local_path, "remotePath": remote_path }),
            180_000,
            None,
        )
    }

    fn files_download(&self, name: &str, remote_path: &str, local_path: &str) -> Value {
        self.call_ok(
            "files_download",
            json!({ "name": name, "remotePath": remote_path, "localPath": local_path }),
            180_000,
            None,
        )
    }

    fn files_rm(&self, name: &str, remote_path: &str) -> Value {
        self.call_ok("files_rm", json!({ "name": name, "remotePath": remote_path }), 30_000, None)
    }

    fn files_mkdir(&self, name: &str, remote_path: &str) -> Value {
        self.call_ok("files_mkdir", json!({ "name": name, "remotePath": remote_path }), 30_000, None)
    }

    fn files_preview(&self, name: &str, remote_path: &str, max_bytes: usize) -> Value {
        self.call_ok(
            "files_preview",
            json!({ "name": name, "remotePath": remote_path, "maxBytes": max_bytes }),
            30_000,
            None,
        )
    }
}
