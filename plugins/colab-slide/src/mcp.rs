//! MCP stdio handler exposing 14 model-visible `colab_*` tools, 4 app-only `ui_*` tools,
//! and `ui://colab-slide/app.html`.

use crate::event_bus::EventBus;
use crate::formatters::{format_run_text, format_status_text};
use crate::types::{
    normalize_candidates, now_ms, APP_DISPLAY_NAME, APP_NAME, APP_URI, APP_VERSION, GPU_OPTIONS,
    TPU_OPTIONS,
};
use crate::worker::WorkerClient;
use orbit_mcp::{
    negotiate_protocol_version, tool_meta_app_only, tool_meta_with_ui, tool_result, CancelToken,
    Entrypoint, JsonRpcRequest, RequestContext, RpcError, UiResourceSpec,
};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;


pub const UI_RESOURCE: UiResourceSpec = UiResourceSpec {
    uri: APP_URI,
    name: APP_DISPLAY_NAME,
    embedded_html: include_str!("../dist/app.html"),
    dev_html_env: Some("COLAB_SLIDE_APP_HTML"),
    prefers_border: false,
    scrollable: Some(false),
};

pub struct GatewayState {
    worker: Arc<WorkerClient>,
    bus: Arc<EventBus>,
    last_touch_viewer_ms: AtomicU64,
    run_seq: AtomicU64,
}

impl GatewayState {
    pub fn new() -> Arc<Self> {
        let bus = Arc::new(EventBus::new());
        let bus_evt = Arc::clone(&bus);
        let bus_exit = Arc::clone(&bus);
        let worker = Arc::new(WorkerClient::new(
            Arc::new(move |evt, data| {
                bus_evt.handle_worker_event(evt, data);
            }),
            Arc::new(move |err| {
                bus_exit.emit(
                    "alert",
                    json!({
                        "id": format!("al-worker-{}", now_ms()),
                        "level": "warning",
                        "code": "worker_restarted",
                        "message": format!("Python asyncio worker disconnected ({err}); will respawn on next call."),
                        "timestamp": now_ms(),
                    }),
                );
            }),
        ));
        Arc::new(Self {
            worker,
            bus,
            last_touch_viewer_ms: AtomicU64::new(0),
            run_seq: AtomicU64::new(1),
        })
    }

    pub fn shutdown(&self) {
        self.worker.shutdown();
    }

    fn next_run_id(&self, prefix: &str) -> String {
        let seq = self.run_seq.fetch_add(1, Ordering::Relaxed);
        let ts = now_ms() & 0xffff_ffff;
        format!("{prefix}-{ts:08x}{seq:x}")
    }

    fn get_overview(&self, refresh: bool, cancel: Option<&CancelToken>) -> Result<Value, String> {
        self.worker
            .call("get_overview", json!({ "refresh": refresh }), 35_000, cancel)
    }

    fn resolve_session(
        &self,
        requested: Option<&str>,
        cancel: Option<&CancelToken>,
    ) -> Result<String, String> {
        let ov = self.get_overview(false, cancel)?;
        let empty = Vec::new();
        let active = ov.get("sessions").and_then(Value::as_array).unwrap_or(&empty);
        if let Some(req) = requested.map(str::trim).filter(|s| !s.is_empty()) {
            if active
                .iter()
                .any(|s| s.get("name").and_then(Value::as_str) == Some(req))
            {
                return Ok(req.to_owned());
            }
            return Err(format!("Active Colab session not found: '{req}'."));
        }
        if active.is_empty() {
            return Err("No active Colab session found. Call colab_new first.".to_owned());
        }
        if active.len() >= 2 {
            let list = active
                .iter()
                .map(|s| {
                    format!(
                        "- {} ({}, {})",
                        s.get("name").and_then(Value::as_str).unwrap_or("?"),
                        s.get("hardwareLabel").and_then(Value::as_str).unwrap_or("?"),
                        s.get("status").and_then(Value::as_str).unwrap_or("?")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            return Err(format!(
                "Multiple active Colab sessions ({}); pass session_name explicitly:\n{list}",
                active.len()
            ));
        }
        active[0]
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| "Active session missing name".to_owned())
    }

    fn execute_and_track(&self, mut params: Map<String, Value>, timeout_sec: f64) -> Result<Value, String> {
        let run_id = params
            .get("runId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| self.next_run_id("run"));
        params.insert("runId".to_owned(), json!(run_id));
        params
            .entry("outputNotebook".to_owned())
            .or_insert_with(|| json!(true));
        let timeout_ms = ((timeout_sec + 60.0) * 1000.0).max(120_000.0) as u64;
        let res = self
            .worker
            .call("execute", Value::Object(params), timeout_ms, None)?;
        self.bus.record_run_result(res.clone());
        Ok(res)
    }
}

fn ok(text: impl Into<String>, sc: Option<Value>) -> Value {
    tool_result(text, sc, false)
}

fn fail(msg: impl Into<String>) -> Value {
    let m = msg.into();
    tool_result(m.clone(), Some(json!({ "error": m })), true)
}

fn trim_opt(args: &Map<String, Value>, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn as_num(args: &Map<String, Value>, key: &str, fallback: f64) -> f64 {
    args.get(key)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .unwrap_or(fallback)
}

fn opt_bool(args: &Map<String, Value>, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn is_valid_env_key(k: &str) -> bool {
    let mut chars = k.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn as_env_map(v: Option<&Value>) -> Option<Value> {
    let obj = v?.as_object()?;
    let mut out = Map::new();
    for (k, val) in obj {
        if is_valid_env_key(k) {
            if let Some(s) = val.as_str() {
                out.insert(k.clone(), json!(s));
            }
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(Value::Object(out))
    }
}

fn expand_home(p: &str) -> PathBuf {
    if p == "~" {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home);
        }
    } else if let Some(rest) = p.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(p)
}

fn normalize_candidates_from_args(args: &Map<String, Value>) -> Vec<Value> {
    let list = normalize_candidates(args.get("candidates"));
    if !list.is_empty() {
        return list;
    }
    let high_mem = opt_bool(args, "high_mem");
    if let Some(gpu) = trim_opt(args, "gpu") {
        return vec![json!({ "gpu": gpu.to_uppercase(), "highMem": high_mem })];
    }
    if let Some(tpu) = trim_opt(args, "tpu") {
        return vec![json!({ "tpu": tpu.to_lowercase(), "highMem": high_mem })];
    }
    if high_mem {
        return vec![json!({ "cpu": true, "highMem": true })];
    }
    Vec::new()
}

fn candidate_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "gpu": { "type": "string", "enum": GPU_OPTIONS },
            "tpu": { "type": "string", "enum": TPU_OPTIONS },
            "cpu": { "type": "boolean" },
            "highMem": { "type": "boolean" },
        },
        "additionalProperties": false,
    })
}

fn tool_definitions() -> Value {
    let app_only = tool_meta_app_only();
    let aux_meta = tool_meta_with_ui(
        APP_URI,
        &[Entrypoint::AuxPane {
            title: APP_DISPLAY_NAME,
            hide_floating_composer: true,
        }],
    );
    let global_meta = tool_meta_with_ui(APP_URI, &[Entrypoint::Global { title: APP_DISPLAY_NAME }]);
    let exec_ui_meta = tool_meta_with_ui(APP_URI, &[]);
    let cand = candidate_schema();

    json!([
        {
            "name": "colab_slide",
            "title": APP_DISPLAY_NAME,
            "description": "Open the global Colab Slide workspace (split-pane sessions, Notebook editor, GPU queues, headless jobs, profiles, CCU metrics, and diagnostics).",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "_meta": global_meta,
        },
        {
            "name": "colab_start",
            "title": APP_DISPLAY_NAME,
            "description": "Open/refresh the Colab Slide side pane. Optionally pass profile or candidates/name/mode to immediately start allocating or queueing a runtime.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "profile": { "type": "string", "description": "Optional saved Profile name or id." },
                    "candidates": { "type": "array", "items": cand },
                    "mode": { "type": "string", "enum": ["fallback", "queue"] },
                    "poll_interval_sec": { "type": "number" },
                    "max_wait_min": { "type": "number" },
                },
                "additionalProperties": false,
            },
            "_meta": aux_meta,
        },
        {
            "name": "colab_status",
            "title": "Colab status & CCU usage",
            "description": "Non-blocking snapshot of CCU balance, burn rate, eligible GPUs/TPUs, active & [?] orphan sessions, probes, keep-alive, queues, jobs, and profiles.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "refresh": { "type": "boolean" },
                    "probe": { "type": "boolean" },
                },
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_new",
            "title": "Allocate Colab runtime",
            "description": "Allocate a Colab session via saved profile or ordered candidates (gpu/tpu/cpu/highMem). Supports fallback (one pass) and queue (backoff loop).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "profile": { "type": "string", "description": "Optional saved Profile name or id." },
                    "candidates": { "type": "array", "items": cand },
                    "gpu": { "type": "string", "enum": GPU_OPTIONS },
                    "tpu": { "type": "string", "enum": TPU_OPTIONS },
                    "high_mem": { "type": "boolean" },
                    "mode": { "type": "string", "enum": ["fallback", "queue"] },
                    "poll_interval_sec": { "type": "number" },
                    "max_wait_min": { "type": "number" },
                    "wait": { "type": "boolean", "description": "Wait until allocation settles (default false)." },
                },
                "additionalProperties": false,
            },
            "_meta": exec_ui_meta,
        },
        {
            "name": "colab_stop",
            "title": "Stop Colab session",
            "description": "Stop and unassign one session/orphan endpoint, or pass all=true to stop all billed runtimes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "endpoint": { "type": "string" },
                    "all": { "type": "boolean" },
                },
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_exec",
            "title": "Execute on Colab",
            "description": "Execute Python/IPython code or a local .py/.ipynb file with live streaming in Colab Slide. Pass session_name explicitly when >= 2 sessions exist.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "code": { "type": "string" },
                    "file_path": { "type": "string" },
                    "argv": { "type": "array", "items": { "type": "string" } },
                    "env_vars": { "type": "object" },
                    "timeout_sec": { "type": "number" },
                    "output_notebook": { "type": "boolean" },
                    "wait": { "type": "boolean" },
                },
                "additionalProperties": false,
            },
            "_meta": exec_ui_meta,
        },
        {
            "name": "colab_wait",
            "title": "Wait for Colab run/queue/job",
            "description": "Await completion of a run_id, queue_id, or job_id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "run_id": { "type": "string" },
                    "queue_id": { "type": "string" },
                    "job_id": { "type": "string" },
                    "timeout_sec": { "type": "number" },
                },
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_interrupt",
            "title": "Interrupt or restart Colab kernel",
            "description": "Send kernel interrupt, or pass restart_kernel=true to restart the session kernel.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "restart_kernel": { "type": "boolean" },
                },
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_keepalive",
            "title": "Configure Colab keep-alive",
            "description": "Enable/disable/tune per-session kernel or ssh keep-alive (OFF by default).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "mode": { "type": "string", "enum": ["kernel", "ssh"] },
                    "interval_min": { "type": "number" },
                    "max_hours": { "type": "number" },
                    "stop_on_expire": { "type": "boolean" },
                },
                "required": ["enabled"],
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_run_job",
            "title": "Run headless Colab batch job",
            "description": "Queue a runtime (or reuse a saved profile), upload optional files, execute .py/.ipynb, retrieve artifacts (supports tarGz), and auto-stop the VM.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "profile": { "type": "string" },
                    "script_path": { "type": "string" },
                    "args": { "type": "array", "items": { "type": "string" } },
                    "candidates": { "type": "array", "items": cand },
                    "queue_mode": { "type": "string", "enum": ["fallback", "queue"] },
                    "poll_interval_sec": { "type": "number" },
                    "max_wait_min": { "type": "number" },
                    "uploads": { "type": "array", "items": { "type": "object" } },
                    "outputs": { "type": "array", "items": { "type": "object" } },
                    "env_vars": { "type": "object" },
                    "keep": { "type": "boolean" },
                    "keep_on_error": { "type": "boolean" },
                    "session_name": { "type": "string" },
                    "wait": { "type": "boolean" },
                },
                "additionalProperties": false,
            },
            "_meta": exec_ui_meta,
        },
        {
            "name": "colab_files",
            "title": "Manage remote Colab files",
            "description": "Remote ls, upload, download (supports tar_gz directory packing), or rm on a Colab session.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "action": { "type": "string", "enum": ["ls", "upload", "download", "rm"] },
                    "path": { "type": "string" },
                    "local_path": { "type": "string" },
                    "remote_path": { "type": "string" },
                    "tar_gz": { "type": "boolean" },
                },
                "required": ["action"],
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_export_log",
            "title": "Export Colab session log",
            "description": "Export session execution history to .ipynb, .md, .txt, or .jsonl.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "output_path": { "type": "string" },
                    "lines": { "type": "number" },
                    "event_type": { "type": "string" },
                },
                "required": ["output_path"],
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_url",
            "title": "Get Colab web URL",
            "description": "Build a browser URL attaching Colab web UI to an existing runtime.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "endpoint": { "type": "string" },
                },
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_profile",
            "title": "Manage Colab Slide profiles",
            "description": "List, save, or delete reusable hardware/keep-alive/job Profiles stored in ~/.config/colab-slide/profiles.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "save", "delete"] },
                    "id": { "type": "string" },
                    "profile": { "type": "object" },
                },
                "required": ["action"],
                "additionalProperties": false,
            },
        },
        // ---- Standardized app-only UI tools ----
        {
            "name": "ui_poll_events",
            "title": "UI poll events",
            "description": "Long-poll incremental delta events for Colab Slide UI.",
            "inputSchema": {
                "type": "object",
                "properties": { "cursor": { "type": "number" }, "waitMs": { "type": "number" } },
                "additionalProperties": false,
            },
            "_meta": app_only,
        },
        {
            "name": "ui_overview",
            "title": "UI overview",
            "description": "Fetch full overview snapshot for Colab Slide UI.",
            "inputSchema": {
                "type": "object",
                "properties": { "refresh": { "type": "boolean" } },
                "additionalProperties": false,
            },
            "_meta": app_only,
        },
        {
            "name": "ui_session_detail",
            "title": "UI session detail",
            "description": "Fetch console execution history for a session.",
            "inputSchema": {
                "type": "object",
                "properties": { "sessionName": { "type": "string" } },
                "required": ["sessionName"],
                "additionalProperties": false,
            },
            "_meta": app_only,
        },
        {
            "name": "ui_action",
            "title": "UI action",
            "description": "Dispatch Colab Slide UI mutations, notebook I/O, files, profiles, queues, jobs, settings, and diagnostics.",
            "inputSchema": {
                "type": "object",
                "properties": { "action": { "type": "string" } },
                "required": ["action"],
                "additionalProperties": true,
            },
            "_meta": app_only,
        },
    ])
}

fn open_entrypoint(gw: &GatewayState, args: &Map<String, Value>, ctx: &RequestContext) -> Result<Value, String> {
    let cands = normalize_candidates(args.get("candidates"));
    let profile = trim_opt(args, "profile");
    if !cands.is_empty() || profile.is_some() {
        let mut qparams = Map::new();
        if let Some(n) = trim_opt(args, "name") {
            qparams.insert("name".to_owned(), json!(n));
        }
        if let Some(p) = profile {
            qparams.insert("profile".to_owned(), json!(p));
        }
        if !cands.is_empty() {
            qparams.insert("candidates".to_owned(), Value::Array(cands));
        }
        if let Some(mode) = args.get("mode").and_then(Value::as_str) {
            if mode == "queue" || mode == "fallback" {
                qparams.insert("mode".to_owned(), json!(mode));
            }
        }
        if let Some(v) = args.get("poll_interval_sec").and_then(Value::as_f64) {
            qparams.insert("pollIntervalSec".to_owned(), json!(v));
        }
        if let Some(v) = args.get("max_wait_min").and_then(Value::as_f64) {
            qparams.insert("maxWaitMin".to_owned(), json!(v));
        }
        let res = gw
            .worker
            .call("queue_create", Value::Object(qparams), 35_000, Some(&ctx.cancel))?;
        let mut ov = gw.get_overview(false, Some(&ctx.cancel))?;
        let q = res.get("queue").cloned().unwrap_or_else(|| json!({}));
        let qid = q.get("queueId").and_then(Value::as_str).unwrap_or("?");
        let qmode = q.get("mode").and_then(Value::as_str).unwrap_or("fallback");
        let qname = q.get("name").and_then(Value::as_str).unwrap_or("session");
        let labels = q
            .get("candidates")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|c| c.get("label").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(" -> ")
            })
            .unwrap_or_default();
        if let Some(obj) = ov.as_object_mut() {
            obj.insert("focusSessionName".to_owned(), json!(qname));
            obj.insert("queueId".to_owned(), json!(qid));
        }
        return Ok(ok(
            format!("Started Colab allocation queue {qid} ({qmode}) for '{qname}': {labels}."),
            Some(ov),
        ));
    }

    // Fast cold-start: return cached overview immediately; UI refreshes in background.
    let ov = gw.get_overview(false, Some(&ctx.cancel))?;
    let bal = if ov.get("usage").and_then(|u| u.get("ok")).and_then(Value::as_bool) == Some(true) {
        ov.get("usage")
            .and_then(|u| u.get("balance"))
            .and_then(Value::as_f64)
            .map(|b| format!("{b:.2} CCU"))
            .unwrap_or_else(|| "unavailable".to_owned())
    } else {
        "unavailable".to_owned()
    };
    let active = ov.get("sessions").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    let orphans = ov.get("orphans").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    let queues = ov
        .get("queues")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|q| {
                    matches!(
                        q.get("status").and_then(Value::as_str),
                        Some("running" | "paused_412")
                    )
                })
                .count()
        })
        .unwrap_or(0);
    Ok(ok(
        format!("{APP_DISPLAY_NAME} ready | balance={bal} | active={active} | orphans={orphans} | queues={queues}"),
        Some(ov),
    ))
}

fn handle_ui_action(
    gw: &Arc<GatewayState>,
    args: &Map<String, Value>,
    ctx: &RequestContext,
) -> Result<Value, String> {
    let action = trim_opt(args, "action").ok_or("Missing action for ui_action")?;
    let cancel = Some(&ctx.cancel);
    match action.as_str() {
        "execute" => {
            let session_name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let code = args.get("code").and_then(Value::as_str).ok_or("code is required")?.to_owned();
            let run_id = gw.next_run_id("run");
            let mut params = Map::new();
            params.insert("name".to_owned(), json!(session_name));
            params.insert("runId".to_owned(), json!(run_id));
            params.insert("code".to_owned(), json!(code));
            params.insert("origin".to_owned(), json!("sidebar"));
            let gw_bg = Arc::clone(gw);
            thread::spawn(move || {
                let _ = gw_bg.execute_and_track(params, 3600.0);
            });
            Ok(ok("started", Some(json!({ "runId": run_id, "sessionName": session_name }))))
        }
        "interrupt" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let res = gw.worker.call("interrupt", json!({ "name": name }), 20_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "restart_kernel" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let res = gw.worker.call("restart_kernel", json!({ "name": name }), 45_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "stop" => {
            let mut p = Map::new();
            if let Some(n) = trim_opt(args, "sessionName") {
                p.insert("name".to_owned(), json!(n));
            }
            if let Some(ep) = trim_opt(args, "endpoint") {
                p.insert("endpoint".to_owned(), json!(ep));
            }
            p.insert("reason".to_owned(), json!("ui_stop"));
            let res = gw.worker.call("stop_session", Value::Object(p), 45_000, cancel)?;
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(ok("ok", Some(res)))
            } else {
                Ok(fail(res.get("error").and_then(Value::as_str).unwrap_or("Stop failed.")))
            }
        }
        "stop_all" => {
            let res = gw.worker.call("stop_all", json!({ "reason": "ui_stop_all" }), 60_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "adopt_orphan" => {
            let ep = trim_opt(args, "endpoint").ok_or("endpoint is required")?;
            let mut p = Map::new();
            p.insert("endpoint".to_owned(), json!(ep));
            if let Some(n) = trim_opt(args, "name") {
                p.insert("name".to_owned(), json!(n));
            }
            let res = gw.worker.call("adopt_orphan", Value::Object(p), 35_000, cancel)?;
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(ok("ok", Some(res)))
            } else {
                Ok(fail(res.get("error").and_then(Value::as_str).unwrap_or("Adopt failed.")))
            }
        }
        "queue_create" => {
            let mut p = args.clone();
            p.remove("action");
            let res = gw.worker.call("queue_create", Value::Object(p), 35_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "queue_resume" => {
            let qid = trim_opt(args, "queueId").ok_or("queueId is required")?;
            let res = gw.worker.call("queue_resume", json!({ "queueId": qid }), 20_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "queue_cancel" => {
            let qid = trim_opt(args, "queueId").ok_or("queueId is required")?;
            let res = gw.worker.call("queue_cancel", json!({ "queueId": qid }), 20_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "keepalive_update" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let mut p = Map::new();
            p.insert("name".to_owned(), json!(name));
            p.insert("enabled".to_owned(), json!(opt_bool(args, "enabled")));
            if let Some(m) = trim_opt(args, "mode") {
                p.insert("mode".to_owned(), json!(m));
            }
            if let Some(v) = args.get("intervalMin").and_then(Value::as_f64) {
                p.insert("intervalMin".to_owned(), json!(v));
            }
            if let Some(v) = args.get("maxHours").and_then(Value::as_f64) {
                p.insert("maxHours".to_owned(), json!(v));
            }
            if let Some(v) = args.get("stopOnExpire").and_then(Value::as_bool) {
                p.insert("stopOnExpire".to_owned(), json!(v));
            }
            let res = gw.worker.call("keepalive_configure", Value::Object(p), 20_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "probe_now" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let res = gw.worker.call("probe", json!({ "name": name }), 35_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "job_create" => {
            let mut p = args.clone();
            p.remove("action");
            let res = gw.worker.call("job_create", Value::Object(p), 35_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "job_cancel" => {
            let jid = trim_opt(args, "jobId").ok_or("jobId is required")?;
            let res = gw.worker.call("job_cancel", json!({ "jobId": jid }), 20_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "job_dismiss_cleanup" => {
            let jid = trim_opt(args, "jobId").ok_or("jobId is required")?;
            let res = gw.worker.call("job_dismiss_cleanup", json!({ "jobId": jid }), 20_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "files_op" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let file_action = trim_opt(args, "fileAction")
                .ok_or("fileAction is required")?;
            let mut p = Map::new();
            p.insert("name".to_owned(), json!(name));
            p.insert("action".to_owned(), json!(file_action));
            if let Some(v) = trim_opt(args, "path") {
                p.insert("path".to_owned(), json!(v));
            }
            if let Some(v) = trim_opt(args, "localPath") {
                p.insert("localPath".to_owned(), json!(v));
            }
            if let Some(v) = trim_opt(args, "remotePath") {
                p.insert("remotePath".to_owned(), json!(v));
            }
            p.insert("tarGz".to_owned(), json!(opt_bool(args, "tarGz")));
            let res = gw.worker.call("files_op", Value::Object(p), 300_000, cancel)?;
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(ok("ok", Some(res)))
            } else {
                Ok(fail(res.get("error").and_then(Value::as_str).unwrap_or("File op failed.")))
            }
        }
        "get_url" => {
            let mut p = Map::new();
            if let Some(n) = trim_opt(args, "sessionName") {
                p.insert("name".to_owned(), json!(n));
            }
            if let Some(ep) = trim_opt(args, "endpoint") {
                p.insert("endpoint".to_owned(), json!(ep));
            }
            let res = gw.worker.call("get_web_url", Value::Object(p), 20_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "settings_update" => {
            let patch = args.get("patch").cloned().unwrap_or_else(|| json!({}));
            let res = gw.worker.call("update_settings", json!({ "patch": patch }), 20_000, cancel)?;
            Ok(ok("ok", Some(json!({ "settings": res }))))
        }
        "diagnostics_refresh" => {
            let check = args.get("checkTokenInfo").and_then(Value::as_bool).unwrap_or(true);
            let res = gw.worker.call("diagnostics", json!({ "checkTokenInfo": check }), 25_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "profile_upsert" => {
            let prof = args.get("profile").cloned().ok_or("profile is required")?;
            let res = gw.worker.call("profile_upsert", json!({ "profile": prof }), 20_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "profile_delete" => {
            let id = trim_opt(args, "id").ok_or("id is required")?;
            let res = gw.worker.call("profile_delete", json!({ "id": id }), 20_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "notebook_open" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let location = trim_opt(args, "location").unwrap_or_else(|| "scratch".to_owned());
            let mut p = Map::new();
            p.insert("sessionName".to_owned(), json!(name));
            p.insert("location".to_owned(), json!(location));
            if let Some(path) = trim_opt(args, "path") {
                p.insert("path".to_owned(), json!(path));
            }
            let res = gw.worker.call("notebook_open", Value::Object(p), 60_000, cancel)?;
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(ok("ok", Some(res)))
            } else {
                Ok(fail(
                    res.get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("Failed to open notebook."),
                ))
            }
        }
        "notebook_save" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let location = trim_opt(args, "location").ok_or("location is required")?;
            let path = trim_opt(args, "path").ok_or("path is required")?;
            let notebook = args.get("notebook").cloned().ok_or("notebook is required")?;
            let mut p = Map::new();
            p.insert("sessionName".to_owned(), json!(name));
            p.insert("location".to_owned(), json!(location));
            p.insert("path".to_owned(), json!(path));
            p.insert("notebook".to_owned(), notebook);
            if let Some(eh) = trim_opt(args, "expectedHash") {
                p.insert("expectedHash".to_owned(), json!(eh));
            }
            p.insert("force".to_owned(), json!(opt_bool(args, "force")));
            let res = gw.worker.call("notebook_save", Value::Object(p), 60_000, cancel)?;
            Ok(ok("ok", Some(res)))
        }
        "notebook_run_cell" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let cell_id = trim_opt(args, "cellId").ok_or("cellId is required")?;
            let code = args
                .get("code")
                .and_then(Value::as_str)
                .ok_or("code is required")?
                .to_owned();
            let run_id = gw.next_run_id("cell");
            let mut params = Map::new();
            params.insert("name".to_owned(), json!(name));
            params.insert("runId".to_owned(), json!(run_id));
            params.insert("cellId".to_owned(), json!(cell_id));
            params.insert("code".to_owned(), json!(code));
            params.insert("origin".to_owned(), json!("sidebar"));
            let res = gw.execute_and_track(params, 3600.0)?;
            let is_ok = res.get("ok").and_then(Value::as_bool).unwrap_or(false);
            Ok(ok(
                if is_ok { "ok" } else { "error" },
                Some(json!({
                    "ok": is_ok,
                    "runId": res.get("runId").cloned().unwrap_or(Value::Null),
                    "cellId": cell_id,
                    "executionCount": res.get("executionCount").cloned().unwrap_or(Value::Null),
                    "exitCode": res.get("exitCode").cloned().unwrap_or(json!(0)),
                    "durationMs": res.get("durationMs").cloned().unwrap_or(json!(0)),
                    "outputs": res.get("outputs").cloned().unwrap_or_else(|| json!([])),
                    "error": res.get("error").cloned().unwrap_or(Value::Null),
                })),
            ))
        }
        other => Err(format!("Unknown ui_action: {other}")),
    }
}

fn call_tool(
    gw: &Arc<GatewayState>,
    name: &str,
    args: &Map<String, Value>,
    ctx: &RequestContext,
) -> Result<Value, String> {
    let cancel = Some(&ctx.cancel);
    match name {
        "colab_slide" | "colab_start" => open_entrypoint(gw, args, ctx),
        "colab_status" => {
            if args.get("refresh").and_then(Value::as_bool) != Some(false) {
                let _ = gw.worker.call("refresh_control_plane", json!({}), 30_000, cancel)?;
            }
            if opt_bool(args, "probe") {
                let _ = gw.worker.call("probe_all", json!({}), 35_000, cancel)?;
            }
            let ov = gw.get_overview(false, cancel)?;
            let filter = trim_opt(args, "session_name");
            Ok(ok(format_status_text(&ov, filter.as_deref()), Some(ov)))
        }
        "colab_new" => {
            let profile = trim_opt(args, "profile");
            let mut candidates = normalize_candidates_from_args(args);
            if profile.is_none() && candidates.is_empty() {
                candidates.push(json!({ "cpu": true }));
            }
            let mut p = Map::new();
            if let Some(n) = trim_opt(args, "name") {
                p.insert("name".to_owned(), json!(n));
            }
            if let Some(prof) = profile {
                p.insert("profile".to_owned(), json!(prof));
            }
            if !candidates.is_empty() {
                p.insert("candidates".to_owned(), Value::Array(candidates));
            }
            if let Some(mode) = args.get("mode").and_then(Value::as_str) {
                if mode == "queue" || mode == "fallback" {
                    p.insert("mode".to_owned(), json!(mode));
                }
            }
            if let Some(v) = args.get("poll_interval_sec").and_then(Value::as_f64) {
                p.insert("pollIntervalSec".to_owned(), json!(v));
            }
            if let Some(v) = args.get("max_wait_min").and_then(Value::as_f64) {
                p.insert("maxWaitMin".to_owned(), json!(v));
            }
            let res = gw.worker.call("queue_create", Value::Object(p), 35_000, cancel)?;
            let q = res.get("queue").cloned().unwrap_or_else(|| json!({}));
            let qid = q.get("queueId").and_then(Value::as_str).unwrap_or("?").to_owned();
            if opt_bool(args, "wait") {
                let done = gw.worker.call(
                    "queue_wait",
                    json!({ "queueId": qid, "timeoutSec": 600 }),
                    610_000,
                    cancel,
                )?;
                let dq = done.get("queue").cloned().unwrap_or_else(|| json!({}));
                let mut ov = gw.get_overview(false, cancel)?;
                let status = dq.get("status").and_then(Value::as_str).unwrap_or("?");
                let alloc = dq.get("allocatedSession");
                let text = if status == "succeeded" && alloc.is_some_and(Value::is_object) {
                    let s = alloc.unwrap();
                    let hw = s.get("hardwareLabel").and_then(Value::as_str).unwrap_or("?");
                    let shape = s.get("shapeLabel").and_then(Value::as_str).unwrap_or("?");
                    let sname = s.get("name").and_then(Value::as_str).unwrap_or("?");
                    if let Some(obj) = ov.as_object_mut() {
                        obj.insert("focusSessionName".to_owned(), json!(sname));
                    }
                    format!("Allocated {hw} ({shape}) as '{sname}'.")
                } else {
                    let err = dq.get("error").and_then(Value::as_str).unwrap_or("");
                    format!("Queue {qid} ended with status={status}: {err}")
                };
                if let Some(obj) = ov.as_object_mut() {
                    obj.insert("queue".to_owned(), dq);
                }
                return Ok(ok(text, Some(ov)));
            }
            let mut ov = gw.get_overview(false, cancel)?;
            let qname = q.get("name").and_then(Value::as_str).unwrap_or("session");
            let qmode = q.get("mode").and_then(Value::as_str).unwrap_or("fallback");
            let labels = q
                .get("candidates")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|c| c.get("label").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join(" -> ")
                })
                .unwrap_or_default();
            if let Some(obj) = ov.as_object_mut() {
                obj.insert("queueId".to_owned(), json!(qid));
                obj.insert("focusSessionName".to_owned(), json!(qname));
            }
            Ok(ok(
                format!("Queued Colab allocation {qid} ({qmode}) for '{qname}': {labels}."),
                Some(ov),
            ))
        }
        "colab_stop" => {
            if opt_bool(args, "all") {
                let res = gw
                    .worker
                    .call("stop_all", json!({ "reason": "agent_stop_all" }), 60_000, cancel)?;
                let stopped = res
                    .get("stopped")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
                    .unwrap_or_default();
                let errors = res
                    .get("errors")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
                    .unwrap_or_default();
                let text = if res.get("ok").and_then(Value::as_bool) == Some(true) {
                    format!(
                        "Stopped {} runtime(s): {}.",
                        stopped.len(),
                        if stopped.is_empty() {
                            "none".to_owned()
                        } else {
                            stopped.join(", ")
                        }
                    )
                } else {
                    format!(
                        "Partial stop: stopped=[{}] errors=[{}].",
                        stopped.join(", "),
                        errors.join("; ")
                    )
                };
                return Ok(ok(text, Some(res)));
            }
            let session_name = trim_opt(args, "session_name");
            let endpoint = trim_opt(args, "endpoint");
            if session_name.is_none() && endpoint.is_none() {
                return Ok(fail("Provide session_name, endpoint, or all: true."));
            }
            let mut p = Map::new();
            if let Some(ref n) = session_name {
                p.insert("name".to_owned(), json!(n));
            }
            if let Some(ref ep) = endpoint {
                p.insert("endpoint".to_owned(), json!(ep));
            }
            p.insert("reason".to_owned(), json!("agent_stop"));
            let res = gw.worker.call("stop_session", Value::Object(p), 45_000, cancel)?;
            if res.get("ok").and_then(Value::as_bool) != Some(true) {
                return Ok(fail(
                    res.get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("Failed to stop session."),
                ));
            }
            let target = session_name.or(endpoint).unwrap_or_default();
            let text = if res.get("alreadyGone").and_then(Value::as_bool) == Some(true) {
                format!("Session '{target}' was already stopped.")
            } else {
                format!("Stopped '{target}'.")
            };
            Ok(ok(text, Some(res)))
        }
        "colab_exec" => {
            let code = trim_opt(args, "code");
            let file_path = trim_opt(args, "file_path");
            if code.is_none() && file_path.is_none() {
                return Ok(fail("Provide code or file_path."));
            }
            let session_name = gw.resolve_session(trim_opt(args, "session_name").as_deref(), cancel)?;
            let run_id = gw.next_run_id("run");
            let timeout_sec = as_num(args, "timeout_sec", 3600.0);

            let mut params = Map::new();
            params.insert("name".to_owned(), json!(session_name));
            params.insert("runId".to_owned(), json!(run_id));
            params.insert("origin".to_owned(), json!("agent"));
            params.insert(
                "outputNotebook".to_owned(),
                json!(args.get("output_notebook").and_then(Value::as_bool) != Some(false)),
            );
            if let Some(c) = code {
                params.insert("code".to_owned(), json!(c));
            }
            if let Some(fp) = file_path {
                params.insert("filePath".to_owned(), json!(expand_home(&fp).to_string_lossy()));
            }
            if let Some(argv) = args.get("argv").and_then(Value::as_array) {
                let s_argv: Vec<String> = argv
                    .iter()
                    .map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string()))
                    .collect();
                params.insert("argv".to_owned(), json!(s_argv));
            }
            if let Some(env_map) = as_env_map(args.get("env_vars")) {
                params.insert("envVars".to_owned(), env_map);
            }
            if args.get("timeout_sec").and_then(Value::as_f64).is_some() {
                params.insert("timeoutSec".to_owned(), json!(timeout_sec));
            }

            if opt_bool(args, "wait") {
                let res = gw.execute_and_track(params, timeout_sec)?;
                return Ok(ok(format_run_text(&res), Some(res)));
            }

            let gw_bg = Arc::clone(gw);
            thread::spawn(move || {
                let _ = gw_bg.execute_and_track(params, timeout_sec);
            });
            let mut ov = gw.get_overview(false, cancel)?;
            if let Some(obj) = ov.as_object_mut() {
                obj.insert("focusSessionName".to_owned(), json!(session_name));
                obj.insert("runId".to_owned(), json!(run_id));
                obj.insert("sessionName".to_owned(), json!(session_name));
            }
            Ok(ok(
                format!(
                    "Submitted execution runId={run_id} on '{session_name}'. Call colab_wait(run_id=\"{run_id}\") for final result."
                ),
                Some(ov),
            ))
        }
        "colab_wait" => {
            let timeout_ms = (as_num(args, "timeout_sec", 600.0) * 1000.0).max(5_000.0) as u64;
            if let Some(run_id) = trim_opt(args, "run_id") {
                let res = gw.bus.wait_for_run(&run_id, timeout_ms, &ctx.cancel)?;
                return Ok(ok(format_run_text(&res), Some(res)));
            }
            if let Some(queue_id) = trim_opt(args, "queue_id") {
                let res = gw.worker.call(
                    "queue_wait",
                    json!({ "queueId": queue_id, "timeoutSec": (timeout_ms as f64) / 1000.0 }),
                    timeout_ms + 10_000,
                    cancel,
                )?;
                let q = res.get("queue").cloned().unwrap_or_else(|| json!({}));
                let status = q.get("status").and_then(Value::as_str).unwrap_or("?");
                let sess_part = q
                    .get("allocatedSession")
                    .and_then(|s| s.get("name"))
                    .and_then(Value::as_str)
                    .map(|n| format!(" session='{n}'"))
                    .unwrap_or_default();
                let err_part = q
                    .get("error")
                    .and_then(Value::as_str)
                    .map(|e| format!(" error={e}"))
                    .unwrap_or_default();
                return Ok(ok(
                    format!("Queue {queue_id} status={status}{sess_part}{err_part}"),
                    Some(json!({ "queue": q })),
                ));
            }
            if let Some(job_id) = trim_opt(args, "job_id") {
                let res = gw.worker.call(
                    "job_wait",
                    json!({ "jobId": job_id, "timeoutSec": (timeout_ms as f64) / 1000.0 }),
                    timeout_ms + 10_000,
                    cancel,
                )?;
                let j = res.get("job").cloned().unwrap_or_else(|| json!({}));
                let status = j.get("status").and_then(Value::as_str).unwrap_or("?");
                let ec = j
                    .get("exitCode")
                    .and_then(Value::as_i64)
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "-".to_owned());
                let files = j
                    .get("downloadedFiles")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>())
                    .unwrap_or_default();
                let files_part = if files.is_empty() {
                    String::new()
                } else {
                    format!(" files={}", files.join(","))
                };
                let err_part = j
                    .get("error")
                    .and_then(Value::as_str)
                    .map(|e| format!(" error={e}"))
                    .unwrap_or_default();
                return Ok(ok(
                    format!("Job {job_id} status={status} exit={ec}{files_part}{err_part}"),
                    Some(json!({ "job": j })),
                ));
            }
            Ok(fail("Provide one of run_id, queue_id, or job_id."))
        }
        "colab_interrupt" => {
            let name = gw.resolve_session(trim_opt(args, "session_name").as_deref(), cancel)?;
            let method = if opt_bool(args, "restart_kernel") {
                "restart_kernel"
            } else {
                "interrupt"
            };
            let res = gw.worker.call(method, json!({ "name": name }), 45_000, cancel)?;
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(ok(format!("{method} succeeded on '{name}'."), Some(res)))
            } else {
                Ok(fail(
                    res.get("error")
                        .and_then(Value::as_str)
                        .unwrap_or(&format!("{method} failed.")),
                ))
            }
        }
        "colab_keepalive" => {
            let name = gw.resolve_session(trim_opt(args, "session_name").as_deref(), cancel)?;
            let enabled = opt_bool(args, "enabled");
            let mut p = Map::new();
            p.insert("name".to_owned(), json!(name));
            p.insert("enabled".to_owned(), json!(enabled));
            if let Some(m) = trim_opt(args, "mode") {
                p.insert("mode".to_owned(), json!(m));
            }
            if let Some(v) = args.get("interval_min").and_then(Value::as_f64) {
                p.insert("intervalMin".to_owned(), json!(v));
            }
            if let Some(v) = args.get("max_hours").and_then(Value::as_f64) {
                p.insert("maxHours".to_owned(), json!(v));
            }
            if let Some(v) = args.get("stop_on_expire").and_then(Value::as_bool) {
                p.insert("stopOnExpire".to_owned(), json!(v));
            }
            let res = gw.worker.call("keepalive_configure", Value::Object(p), 20_000, cancel)?;
            Ok(ok(
                format!("Keep-alive updated for '{name}' (enabled={enabled})."),
                Some(res),
            ))
        }
        "colab_run_job" => {
            let mut p = Map::new();
            if let Some(v) = trim_opt(args, "profile") {
                p.insert("profile".to_owned(), json!(v));
            }
            if let Some(v) = trim_opt(args, "script_path") {
                p.insert("scriptPath".to_owned(), json!(v));
            }
            if let Some(arr) = args.get("args").and_then(Value::as_array) {
                p.insert("args".to_owned(), Value::Array(arr.clone()));
            }
            let cands = normalize_candidates(args.get("candidates"));
            if !cands.is_empty() {
                p.insert("candidates".to_owned(), Value::Array(cands));
            }
            if let Some(v) = trim_opt(args, "queue_mode") {
                p.insert("queueMode".to_owned(), json!(v));
            }
            if let Some(v) = args.get("poll_interval_sec").and_then(Value::as_f64) {
                p.insert("pollIntervalSec".to_owned(), json!(v));
            }
            if let Some(v) = args.get("max_wait_min").and_then(Value::as_f64) {
                p.insert("maxWaitMin".to_owned(), json!(v));
            }
            if let Some(v) = args.get("uploads").and_then(Value::as_array) {
                p.insert("uploads".to_owned(), Value::Array(v.clone()));
            }
            if let Some(v) = args.get("outputs").and_then(Value::as_array) {
                p.insert("outputs".to_owned(), Value::Array(v.clone()));
            }
            if let Some(env_map) = as_env_map(args.get("env_vars")) {
                p.insert("envVars".to_owned(), env_map);
            }
            p.insert("keep".to_owned(), json!(opt_bool(args, "keep")));
            p.insert("keepOnError".to_owned(), json!(opt_bool(args, "keep_on_error")));
            if let Some(v) = trim_opt(args, "session_name") {
                p.insert("sessionName".to_owned(), json!(v));
            }
            let res = gw.worker.call("job_create", Value::Object(p), 35_000, cancel)?;
            let job = res.get("job").cloned().unwrap_or_else(|| json!({}));
            let jid = job.get("jobId").and_then(Value::as_str).unwrap_or("?").to_owned();
            if opt_bool(args, "wait") {
                let done = gw.worker.call(
                    "job_wait",
                    json!({ "jobId": jid, "timeoutSec": 900 }),
                    910_000,
                    cancel,
                )?;
                let dj = done.get("job").cloned().unwrap_or_else(|| json!({}));
                let status = dj.get("status").and_then(Value::as_str).unwrap_or("?");
                let ec = dj
                    .get("exitCode")
                    .and_then(Value::as_i64)
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "-".to_owned());
                return Ok(ok(
                    format!("Job {jid} finished: status={status} exit={ec}."),
                    Some(json!({ "job": dj })),
                ));
            }
            let mut ov = gw.get_overview(false, cancel)?;
            let sp = job
                .get("scriptPath")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if let Some(obj) = ov.as_object_mut() {
                obj.insert("job".to_owned(), job);
            }
            Ok(ok(format!("Started headless job {jid} ({sp})."), Some(ov)))
        }
        "colab_files" => {
            let name = gw.resolve_session(trim_opt(args, "session_name").as_deref(), cancel)?;
            let action = trim_opt(args, "action").unwrap_or_else(|| "ls".to_owned());
            let local_path = trim_opt(args, "local_path");
            if (action == "upload" || action == "download") && local_path.is_none() {
                return Ok(fail(format!("local_path is required for '{action}'.")));
            }
            if action == "upload" {
                if let Some(ref lp) = local_path {
                    let expanded = expand_home(lp);
                    if !expanded.exists() {
                        return Ok(fail(format!("Local file not found: {}", expanded.display())));
                    }
                }
            }
            let mut p = Map::new();
            p.insert("name".to_owned(), json!(name));
            p.insert("action".to_owned(), json!(action));
            if let Some(v) = trim_opt(args, "path") {
                p.insert("path".to_owned(), json!(v));
            }
            if let Some(v) = local_path {
                p.insert("localPath".to_owned(), json!(v));
            }
            let remote = trim_opt(args, "remote_path").or_else(|| trim_opt(args, "path"));
            if let Some(v) = remote {
                p.insert("remotePath".to_owned(), json!(v));
            }
            p.insert("tarGz".to_owned(), json!(opt_bool(args, "tar_gz")));
            let res = gw.worker.call("files_op", Value::Object(p), 300_000, cancel)?;
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(ok(format!("files {action} OK"), Some(res)))
            } else {
                Ok(fail(
                    res.get("error")
                        .and_then(Value::as_str)
                        .unwrap_or(&format!("files {action} failed.")),
                ))
            }
        }
        "colab_export_log" => {
            let name = gw.resolve_session(trim_opt(args, "session_name").as_deref(), cancel)?;
            let output_path = trim_opt(args, "output_path").ok_or("output_path is required")?;
            let mut p = Map::new();
            p.insert("name".to_owned(), json!(name));
            p.insert("outputPath".to_owned(), json!(output_path));
            if let Some(v) = args.get("lines").and_then(Value::as_f64) {
                p.insert("lines".to_owned(), json!(v));
            }
            if let Some(v) = trim_opt(args, "event_type") {
                p.insert("eventType".to_owned(), json!(v));
            }
            let res = gw.worker.call("export_log", Value::Object(p), 35_000, cancel)?;
            let count = res.get("count").and_then(Value::as_u64).unwrap_or(0);
            let out_p = res.get("path").and_then(Value::as_str).unwrap_or(&output_path);
            Ok(ok(format!("Exported {count} events -> {out_p}"), Some(res)))
        }
        "colab_url" => {
            let mut p = Map::new();
            if let Some(n) = trim_opt(args, "session_name") {
                p.insert("name".to_owned(), json!(n));
            }
            if let Some(ep) = trim_opt(args, "endpoint") {
                p.insert("endpoint".to_owned(), json!(ep));
            }
            let res = gw.worker.call("get_web_url", Value::Object(p), 20_000, cancel)?;
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                if let Some(url) = res.get("url").and_then(Value::as_str) {
                    return Ok(ok(url.to_owned(), Some(res)));
                }
            }
            Ok(fail(
                res.get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Failed to build URL."),
            ))
        }
        "colab_profile" => {
            let action = trim_opt(args, "action").unwrap_or_default();
            match action.as_str() {
                "list" => {
                    let res = gw.worker.call("profile_list", json!({}), 20_000, cancel)?;
                    let list = res
                        .get("profiles")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .map(|p| {
                                    format!(
                                        "- {} ({})",
                                        p.get("name").and_then(Value::as_str).unwrap_or("?"),
                                        p.get("mode").and_then(Value::as_str).unwrap_or("fallback")
                                    )
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    let text = if list.is_empty() {
                        "No saved profiles.".to_owned()
                    } else {
                        list.join("\n")
                    };
                    Ok(ok(text, Some(res)))
                }
                "save" => {
                    let Some(prof) = args.get("profile").filter(|v| v.is_object()) else {
                        return Ok(fail("profile object is required."));
                    };
                    let res = gw
                        .worker
                        .call("profile_upsert", json!({ "profile": prof }), 20_000, cancel)?;
                    let pname = res
                        .get("profile")
                        .and_then(|p| p.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("?");
                    Ok(ok(format!("Saved profile '{pname}'."), Some(res)))
                }
                "delete" => {
                    let Some(id) = trim_opt(args, "id") else {
                        return Ok(fail("id or name is required."));
                    };
                    let res = gw.worker.call("profile_delete", json!({ "id": id }), 20_000, cancel)?;
                    if res.get("ok").and_then(Value::as_bool) == Some(true) {
                        Ok(ok(format!("Deleted profile '{id}'."), Some(res)))
                    } else {
                        Ok(fail(format!("Profile '{id}' not found.")))
                    }
                }
                _ => Ok(fail("action must be list, save, or delete.")),
            }
        }
        // ---- Standardized app-only UI tools ----
        "ui_poll_events" => {
            let now = now_ms();
            let last = gw.last_touch_viewer_ms.load(Ordering::Relaxed);
            if now.saturating_sub(last) >= 15_000 {
                gw.last_touch_viewer_ms.store(now, Ordering::Relaxed);
                let w = Arc::clone(&gw.worker);
                thread::spawn(move || {
                    let _ = w.call("touch_viewer", json!({}), 5_000, None);
                });
            }
            let cursor = as_num(args, "cursor", 0.0).max(0.0) as u64;
            let wait_ms = as_num(args, "waitMs", 10_000.0).max(0.0) as u64;
            let poll = gw.bus.poll(cursor, wait_ms, &ctx.cancel);
            Ok(ok("ok", Some(poll)))
        }
        "ui_overview" => {
            let ov = gw.get_overview(opt_bool(args, "refresh"), cancel)?;
            Ok(ok("ok", Some(ov)))
        }
        "ui_session_detail" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            if !gw.bus.has_console_history(&name) {
                let events = gw
                    .worker
                    .call("get_history", json!({ "name": name, "limit": 60 }), 20_000, cancel)
                    .ok()
                    .and_then(|v| v.get("events").and_then(Value::as_array).cloned())
                    .unwrap_or_default();
                gw.bus.seed_session_history(&name, &events);
            }
            let ov = gw.get_overview(false, cancel)?;
            let session = ov
                .get("sessions")
                .and_then(Value::as_array)
                .and_then(|a| {
                    a.iter()
                        .find(|s| s.get("name").and_then(Value::as_str) == Some(name.as_str()))
                        .cloned()
                })
                .unwrap_or(Value::Null);
            let items = gw.bus.get_console_items(&name);
            Ok(ok("ok", Some(json!({ "session": session, "items": items }))))
        }
        "ui_action" => handle_ui_action(gw, args, ctx),
        other => Err(format!("Unknown tool: {other}")),
    }
}

pub fn handle_request(
    gw: &Arc<GatewayState>,
    req: JsonRpcRequest,
    ctx: RequestContext,
) -> Result<Value, RpcError> {
    let params = req.params.as_ref().and_then(Value::as_object);
    match req.method.as_str() {
        "initialize" => {
            let negotiated = negotiate_protocol_version(
                params
                    .and_then(|p| p.get("protocolVersion"))
                    .and_then(Value::as_str),
            );
            Ok(json!({
                "protocolVersion": negotiated,
                "capabilities": { "tools": {}, "resources": {} },
                "serverInfo": { "name": APP_NAME, "version": APP_VERSION },
            }))
        }
        "notifications/initialized" => Ok(Value::Null),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if name.is_empty() {
                return Err(RpcError::invalid_params("Missing tool name"));
            }
            let empty = Map::new();
            let args = params
                .and_then(|p| p.get("arguments"))
                .and_then(Value::as_object)
                .unwrap_or(&empty);
            match call_tool(gw, name, args, &ctx) {
                Ok(res) => Ok(res),
                Err(msg) if msg.starts_with("Unknown tool:") => Err(RpcError::invalid_params(msg)),
                Err(msg) => Ok(fail(msg)),
            }
        }
        "resources/list" => Ok(json!({ "resources": [UI_RESOURCE.list_entry()] })),
        "resources/read" => {
            let uri = params
                .and_then(|p| p.get("uri"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if uri != APP_URI {
                return Err(RpcError::new(-32002, format!("Resource not found: {uri}")));
            }
            Ok(UI_RESOURCE.read_result())
        }
        other => Err(RpcError::method_not_found(other)),
    }
}
