//! Rust-native schedulers, RuntimeEngine, and `ColabBackend` trait decoupling the Python shim.

pub mod engine;
pub mod jobs;
pub mod keepalive;
pub mod queue;

use crate::types::now_ms;
use crate::mcp_stdio::CancelToken;
use serde_json::Value;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub trait ColabBackend: Send + Sync {
    fn python_bin(&self) -> Option<&str> {
        None
    }
    fn config_path(&self) -> Option<String> {
        None
    }
    fn colab_bin(&self) -> Option<String> {
        None
    }
    fn configure(&self, auth_provider: &str, public_api: Option<bool>) -> Value;
    fn get_usage(&self) -> Value;
    fn list_endpoints(&self) -> Value;
    fn sync_sessions(&self) -> Value;
    fn assign_once(
        &self,
        name: &str,
        candidate: &Value,
        before_endpoints: Option<&[String]>,
        notebook_hash: &str,
        cancel_flag: Arc<AtomicBool>,
    ) -> Value;
    fn stop_session(&self, name: Option<&str>, endpoint: Option<&str>, reason: &str) -> Value;
    fn adopt_orphan(&self, endpoint: &str, name: Option<&str>) -> Value;
    fn rename_session(&self, old_name: &str, new_name: &str) -> Value;
    fn get_web_url(&self, name: Option<&str>, endpoint: Option<&str>) -> Value;
    fn get_history(&self, name: &str, limit: usize) -> Value;
    fn diagnostics(&self, check_tokeninfo: bool) -> Value;
    fn run_silent(&self, name: &str, code: &str, origin: &str, timeout_sec: f64) -> Value;
    fn execute(&self, params: Value, cancel: Option<&CancelToken>) -> Value;
    fn interrupt(&self, name: &str) -> Value;
    fn restart_kernel(&self, name: &str) -> Value;
    fn files_ls(&self, name: &str, path: &str) -> Value;
    fn files_upload(&self, name: &str, local_path: &str, remote_path: &str) -> Value;
    fn files_download(&self, name: &str, remote_path: &str, local_path: &str) -> Value;
    fn files_rm(&self, name: &str, remote_path: &str) -> Value;
    fn files_mkdir(&self, _name: &str, _remote_path: &str) -> Value {
        serde_json::json!({ "ok": false, "error": "mkdir is unsupported by this backend" })
    }
    fn files_preview(&self, _name: &str, _remote_path: &str, _max_bytes: usize) -> Value {
        serde_json::json!({ "ok": false, "error": "preview is unsupported by this backend" })
    }
}

pub fn jitter_factor() -> f64 {
    let n = crate::util::now_nanos() % 10_000;
    0.85 + (n as f64 / 10_000.0) * 0.30
}

pub fn short_id(prefix: &str, hex_len: usize) -> String {
    let ts = crate::util::now_nanos();
    let mix = ts ^ (now_ms() as u128).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let hex = format!("{mix:032x}");
    let take = hex_len.min(hex.len());
    format!("{prefix}-{}", &hex[hex.len() - take..])
}

pub use engine::{RuntimeEngine, ShimBackend};
