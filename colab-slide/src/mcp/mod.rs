//! MCP stdio handler for Colab Slide: Rust `RuntimeEngine` + lazy Python `colab_cli` shim.

mod schemas;
mod tools;
mod ui_actions;

use crate::event_bus::EventBus;
use crate::schedulers::jobs::JobCreateOpts;
use crate::schedulers::{RuntimeEngine, ShimBackend};
use crate::shim::ShimClient;
use crate::store::SlideStore;
use crate::types::{normalize_env_map, now_ms, APP_DISPLAY_NAME, APP_NAME, APP_URI, APP_VERSION};
use crate::mcp_stdio::{
    dispatch_mcp, tool_fail, CancelToken, JsonRpcRequest, RequestContext, RpcError, ServerInfo,
    UiResourceSpec,
};
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

pub const UI_RESOURCE: UiResourceSpec = UiResourceSpec {
    uri: APP_URI,
    name: APP_DISPLAY_NAME,
    embedded_html: include_str!("../../dist/app.html"),
    dev_html_env: Some("COLAB_SLIDE_APP_HTML"),
    prefers_border: false,
    scrollable: Some(false),
};

pub struct GatewayState {
    pub shim: Arc<ShimClient>,
    pub engine: Arc<RuntimeEngine>,
    pub bus: Arc<EventBus>,
    pub bg_cancel: CancelToken,
    run_seq: AtomicU64,
}

impl GatewayState {
    pub fn new() -> Arc<Self> {
        let store = Arc::new(SlideStore::new(None));
        let bus = Arc::new(EventBus::new());
        let eng_slot: Arc<OnceLock<Arc<RuntimeEngine>>> = Arc::new(OnceLock::new());

        let eng_evt = Arc::clone(&eng_slot);
        let bus_evt = Arc::clone(&bus);
        let bus_exit = Arc::clone(&bus);
        let shim = Arc::new(ShimClient::new(
            Arc::new(move |evt, data| {
                if let Some(eng) = eng_evt.get() {
                    eng.on_runtime_event(evt, data);
                } else {
                    bus_evt.handle_runtime_event(evt, data);
                }
            }),
            Arc::new(move |err| {
                bus_exit.emit(
                    "alert",
                    json!({
                        "id": format!("al-shim-{}", now_ms()),
                        "level": "warning",
                        "code": "worker_restarted",
                        "message": format!("Python colab_cli shim disconnected ({err}); will respawn on next remote call."),
                        "timestamp": now_ms(),
                    }),
                );
            }),
        ));

        let backend = ShimBackend::new(Arc::clone(&shim));
        let engine = RuntimeEngine::new(store, backend, Arc::clone(&bus), true);
        let _ = eng_slot.set(Arc::clone(&engine));

        Arc::new(Self {
            shim,
            engine,
            bus,
            bg_cancel: CancelToken::default(),
            run_seq: AtomicU64::new(1),
        })
    }

    pub fn shutdown(&self) {
        self.bg_cancel.cancel();
        self.engine.shutdown();
        self.shim.shutdown();
    }

    pub fn next_run_id(&self, prefix: &str) -> String {
        let seq = self.run_seq.fetch_add(1, Ordering::Relaxed);
        let ts = now_ms() & 0xffff_ffff;
        format!("{prefix}-{ts:08x}{seq:x}")
    }

    pub fn resolve_session(&self, requested: Option<&str>) -> Result<String, String> {
        let active = self.engine.active_session_names();
        if let Some(req) = requested.map(str::trim).filter(|s| !s.is_empty()) {
            if active.iter().any(|n| n == req) {
                return Ok(req.to_owned());
            }
            // Refresh once lazily before failing if local cache is empty/stale.
            let _ = self.engine.refresh_control_plane();
            if self.engine.is_session_alive(req) {
                return Ok(req.to_owned());
            }
            return Err(format!("Active Colab session not found: '{req}'."));
        }
        if active.is_empty() {
            let _ = self.engine.refresh_control_plane();
        }
        let active = self.engine.active_session_names();
        match active.len() {
            0 => Err("No active Colab session. Call colab_session(action=\"new\") or colab_slide first.".to_owned()),
            1 => Ok(active[0].clone()),
            _ => Err(format!(
                "Multiple active Colab sessions ({}); pass session_name explicitly.",
                active.join(", ")
            )),
        }
    }
}

pub fn create_queue_from_map(engine: &Arc<RuntimeEngine>, p: &Map<String, Value>) -> Value {
    let prof = engine.resolve_profile(p.get("profile").and_then(Value::as_str));
    let candidates = p
        .get("candidates")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .cloned()
        .or_else(|| prof.as_ref()?.get("candidates").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    let mode = p
        .get("mode")
        .and_then(Value::as_str)
        .or_else(|| prof.as_ref()?.get("mode").and_then(Value::as_str))
        .unwrap_or("fallback")
        .to_owned();
    let poll_iv = p
        .get("pollIntervalSec")
        .and_then(Value::as_f64)
        .map(|v| v.round() as i64)
        .or_else(|| prof.as_ref()?.get("pollIntervalSec").and_then(Value::as_i64))
        .unwrap_or(45);
    let max_wait = p
        .get("maxWaitMin")
        .and_then(Value::as_f64)
        .map(|v| v.round() as i64)
        .or_else(|| prof.as_ref()?.get("maxWaitMin").and_then(Value::as_i64))
        .unwrap_or(60);
    let name = p.get("name").and_then(Value::as_str);
    engine
        .queues
        .enqueue(name, &candidates, &mode, poll_iv, max_wait, None, prof)
}

pub fn create_job_from_map(engine: &Arc<RuntimeEngine>, p: &Map<String, Value>) -> Result<Value, String> {
    let prof = engine.resolve_profile(p.get("profile").and_then(Value::as_str));
    let script_path = p
        .get("scriptPath")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| prof.as_ref()?.get("startupScript").and_then(Value::as_str))
        .map(str::to_owned)
        .ok_or("scriptPath is required (or specify a profile with startupScript).")?;
    let args: Vec<String> = p
        .get("args")
        .and_then(Value::as_array)
        .or_else(|| prof.as_ref().and_then(|pr| pr.get("args").and_then(Value::as_array)))
        .map(|a| a.iter().map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())).collect())
        .unwrap_or_default();
    let candidates = p
        .get("candidates")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .cloned()
        .or_else(|| prof.as_ref()?.get("candidates").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    let queue_mode = p
        .get("queueMode")
        .and_then(Value::as_str)
        .or_else(|| prof.as_ref()?.get("mode").and_then(Value::as_str))
        .unwrap_or("fallback")
        .to_owned();
    let poll_iv = p
        .get("pollIntervalSec")
        .and_then(Value::as_f64)
        .map(|v| v.round() as i64)
        .or_else(|| prof.as_ref()?.get("pollIntervalSec").and_then(Value::as_i64))
        .unwrap_or(45);
    let max_wait = p
        .get("maxWaitMin")
        .and_then(Value::as_f64)
        .map(|v| v.round() as i64)
        .or_else(|| prof.as_ref()?.get("maxWaitMin").and_then(Value::as_i64))
        .unwrap_or(60);
    let uploads = p
        .get("uploads")
        .and_then(Value::as_array)
        .or_else(|| prof.as_ref().and_then(|pr| pr.get("uploads").and_then(Value::as_array)))
        .cloned()
        .unwrap_or_default();
    let outputs = p
        .get("outputs")
        .and_then(Value::as_array)
        .or_else(|| prof.as_ref().and_then(|pr| pr.get("outputs").and_then(Value::as_array)))
        .cloned()
        .unwrap_or_default();
    let env_vars = normalize_env_map(p.get("envVars"))
        .or_else(|| prof.as_ref().and_then(|pr| normalize_env_map(pr.get("envVars"))));

    engine.jobs.create(JobCreateOpts {
        script_path,
        args,
        candidates,
        queue_mode,
        poll_interval_sec: poll_iv,
        max_wait_min: max_wait,
        uploads,
        outputs,
        keep: p.get("keep").and_then(Value::as_bool).unwrap_or(false),
        keep_on_error: p.get("keepOnError").and_then(Value::as_bool).unwrap_or(false),
        session_name: p.get("sessionName").and_then(Value::as_str).map(str::to_owned),
        env_vars,
    })
}

pub fn handle_request(
    gw: &Arc<GatewayState>,
    req: JsonRpcRequest,
    ctx: RequestContext,
) -> Result<Value, RpcError> {
    dispatch_mcp(
        ServerInfo { name: APP_NAME, version: APP_VERSION },
        &UI_RESOURCE,
        || json!({ "tools": schemas::tool_definitions() }),
        req,
        |name, args| {
            if name.is_empty() {
                return Err(RpcError::invalid_params("Missing tool name"));
            }
            match tools::call_tool(gw, name, &args, &ctx) {
                Ok(res) => Ok(res),
                Err(msg) if msg.starts_with("Unknown tool:") => Err(RpcError::invalid_params(msg)),
                Err(msg) => Ok(tool_fail(msg)),
            }
        },
    )
}
