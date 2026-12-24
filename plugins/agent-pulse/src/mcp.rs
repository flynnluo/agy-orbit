//! MCP stdio handler exposing `open_dashboard`, `ui_query`, and `ui://agent-pulse/app.html`.

use crate::db::PulseDatabase;
use crate::format::format_dashboard_markdown;
use crate::pricing::{fetch_ccswitch_pricing, write_pricing_override, PricingEngine};
use crate::sync::SyncEngine;
use crate::types::{PricingUpdateStatus, QueryParams, TimeRangePreset, APP_VERSION};
use orbit_mcp::{
    negotiate_protocol_version, tool_meta_app_only, tool_meta_with_ui, tool_result, Entrypoint,
    JsonRpcRequest, RequestContext, RpcError, UiResourceSpec,
};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const SERVER_NAME: &str = "agent-pulse";
const APP_URI: &str = "ui://agent-pulse/app.html";

pub const UI_RESOURCE: UiResourceSpec = UiResourceSpec {
    uri: APP_URI,
    name: "Agent Pulse Dashboard",
    embedded_html: include_str!("../dist/app.html"),
    dev_html_env: Some("AGENT_PULSE_APP_HTML"),
    prefers_border: false,
    scrollable: None,
};

const OPEN_DASHBOARD_KEYS: &[&str] = &[
    "range",
    "tzOffsetMin",
    "agentFilter",
    "modelFilter",
    "subagentFilter",
    "triggerSync",
];

const UI_QUERY_KEYS: &[&str] = &[
    "action",
    "range",
    "startMs",
    "endMs",
    "logStartMs",
    "logEndMs",
    "tzOffsetMin",
    "agentFilter",
    "modelFilter",
    "subagentFilter",
    "tab",
    "page",
    "pageSize",
    "splitModelsBySource",
    "triggerSync",
    "ifChangedSince",
    "setPrefs",
];

const SET_PREFS_KEYS: &[&str] = &["action", "setPrefs"];
const VALID_AGENTS: &[&str] = &["all", "agy", "pi", "codex", "opencode"];
const VALID_SUBS: &[&str] = &["all", "main", "subagent"];
const VALID_TABS: &[&str] = &["logs", "providers", "models"];

pub struct PulseRuntime {
    pub db: PulseDatabase,
    pub sync: SyncEngine,
    pub plugin_root: Option<PathBuf>,
    pub home_dir: PathBuf,
    pub data_dir: PathBuf,
}

fn assert_allowed_keys(args: &Map<String, Value>, allowed: &[&str], tool_name: &str) -> Result<(), RpcError> {
    for k in args.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(RpcError::invalid_params(format!(
                "Unexpected argument \"{k}\" for {tool_name}"
            )));
        }
    }
    Ok(())
}

fn opt_bool(args: &Map<String, Value>, key: &str) -> Result<Option<bool>, RpcError> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(RpcError::invalid_params(format!("{key} must be a boolean"))),
    }
}

fn opt_num(args: &Map<String, Value>, key: &str) -> Result<Option<f64>, RpcError> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::Number(n)) => n
            .as_f64()
            .filter(|v| v.is_finite())
            .map(Some)
            .ok_or_else(|| RpcError::invalid_params(format!("{key} must be a finite number"))),
        Some(_) => Err(RpcError::invalid_params(format!("{key} must be a finite number"))),
    }
}

fn parse_query_params(args: &Map<String, Value>) -> Result<QueryParams, RpcError> {
    let mut q = QueryParams::default();
    if let Some(v) = args.get("range") {
        let s = v
            .as_str()
            .ok_or_else(|| RpcError::invalid_params("range must be a string"))?;
        q.range = Some(
            TimeRangePreset::parse(s)
                .ok_or_else(|| RpcError::invalid_params(format!("Invalid range: {s}")))?,
        );
    }
    q.start_ms = opt_num(args, "startMs")?.map(|v| v.trunc() as i64);
    q.end_ms = opt_num(args, "endMs")?.map(|v| v.trunc() as i64);
    q.log_start_ms = opt_num(args, "logStartMs")?.map(|v| v.trunc() as i64);
    q.log_end_ms = opt_num(args, "logEndMs")?.map(|v| v.trunc() as i64);
    q.tz_offset_min = opt_num(args, "tzOffsetMin")?.map(|v| v.round() as i32);

    if let Some(v) = args.get("agentFilter") {
        let s = v
            .as_str()
            .filter(|s| VALID_AGENTS.contains(s))
            .ok_or_else(|| RpcError::invalid_params("Invalid agentFilter"))?;
        q.agent_filter = Some(s.to_owned());
    }
    if let Some(v) = args.get("modelFilter") {
        let s = v
            .as_str()
            .ok_or_else(|| RpcError::invalid_params("modelFilter must be a string"))?;
        q.model_filter = Some(s.to_owned());
    }
    if let Some(v) = args.get("subagentFilter") {
        let s = v
            .as_str()
            .filter(|s| VALID_SUBS.contains(s))
            .ok_or_else(|| RpcError::invalid_params("Invalid subagentFilter"))?;
        q.subagent_filter = Some(s.to_owned());
    }
    if let Some(v) = args.get("tab") {
        let s = v
            .as_str()
            .filter(|s| VALID_TABS.contains(s))
            .ok_or_else(|| RpcError::invalid_params("Invalid tab"))?;
        q.tab = Some(s.to_owned());
    }
    q.page = opt_num(args, "page")?.map(|v| v.trunc() as i64);
    q.page_size = opt_num(args, "pageSize")?.map(|v| v.trunc() as i64);
    q.split_models_by_source = opt_bool(args, "splitModelsBySource")?;
    Ok(q)
}

fn apply_saved_prefs(q: &mut QueryParams, prefs: &std::collections::BTreeMap<String, Value>) {
    if q.range.is_none() {
        if let Some(r) = prefs.get("range").and_then(Value::as_str).and_then(TimeRangePreset::parse) {
            q.range = Some(r);
        }
    }
    if q.subagent_filter.is_none() {
        if let Some(s) = prefs.get("subagentFilter").and_then(Value::as_str).filter(|s| VALID_SUBS.contains(s)) {
            q.subagent_filter = Some(s.to_owned());
        }
    }
    if q.split_models_by_source.is_none() {
        if let Some(b) = prefs.get("splitModelsBySource").and_then(Value::as_bool) {
            q.split_models_by_source = Some(b);
        }
    }
}

fn tools_list() -> Value {
    json!({
        "tools": [
            {
                "name": "open_dashboard",
                "title": "Agent Pulse",
                "description": "Open the Agent Pulse usage dashboard and return a Markdown summary of token usage, cache hit rate, cost, TTFT, and TPS across Antigravity, Pi, Codex, and OpenCode.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "range": { "type": "string", "enum": ["today", "yesterday", "7d", "30d", "all"] },
                        "tzOffsetMin": { "type": "number" },
                        "agentFilter": { "type": "string", "enum": ["all", "agy", "pi", "codex", "opencode"] },
                        "modelFilter": { "type": "string" },
                        "subagentFilter": { "type": "string", "enum": ["all", "main", "subagent"] },
                        "triggerSync": { "type": "boolean" }
                    },
                    "additionalProperties": false
                },
                "_meta": tool_meta_with_ui(
                    APP_URI,
                    &[
                        Entrypoint::Global { title: "Agent Pulse" },
                        Entrypoint::AuxPane { title: "Agent Pulse", hide_floating_composer: true },
                    ],
                )
            },
            {
                "name": "ui_query",
                "title": "Query Usage Data (UI)",
                "description": "Unified app-only endpoint dispatched by action: query | set_prefs | update_pricing.",
                "inputSchema": {
                    "type": "object",
                    "required": ["action"],
                    "properties": {
                        "action": { "type": "string", "enum": ["query", "set_prefs", "update_pricing"] },
                        "range": { "type": "string", "enum": ["today", "yesterday", "7d", "30d", "all"] },
                        "startMs": { "type": "number" },
                        "endMs": { "type": "number" },
                        "logStartMs": { "type": "number" },
                        "logEndMs": { "type": "number" },
                        "tzOffsetMin": { "type": "number" },
                        "agentFilter": { "type": "string", "enum": ["all", "agy", "pi", "codex", "opencode"] },
                        "modelFilter": { "type": "string" },
                        "subagentFilter": { "type": "string", "enum": ["all", "main", "subagent"] },
                        "tab": { "type": "string", "enum": ["logs", "providers", "models"] },
                        "page": { "type": "number" },
                        "pageSize": { "type": "number" },
                        "splitModelsBySource": { "type": "boolean" },
                        "triggerSync": { "type": "boolean" },
                        "ifChangedSince": { "type": "number" },
                        "setPrefs": { "type": "object" }
                    },
                    "additionalProperties": false
                },
                "_meta": tool_meta_app_only()
            }
        ]
    })
}

pub fn handle_request(
    rt: &Arc<Mutex<PulseRuntime>>,
    req: JsonRpcRequest,
    ctx: RequestContext,
) -> Result<Value, RpcError> {
    let params = req.params.unwrap_or_else(|| json!({}));
    match req.method.as_str() {
        "initialize" => {
            let version = negotiate_protocol_version(params.get("protocolVersion").and_then(Value::as_str));
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "listChanged": false, "subscribe": false }
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": APP_VERSION
                }
            }))
        }
        "notifications/initialized" | "initialized" | "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list()),
        "resources/list" => Ok(json!({ "resources": [UI_RESOURCE.list_entry()] })),
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
            if uri != APP_URI {
                return Err(RpcError::new(-32002, format!("Resource not found: {uri}")));
            }
            Ok(UI_RESOURCE.read_result())
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args_map = match params.get("arguments") {
                None => Map::new(),
                Some(Value::Object(m)) => m.clone(),
                Some(_) => return Err(RpcError::invalid_params("Tool arguments must be an object")),
            };
            match name {
                "open_dashboard" => {
                    assert_allowed_keys(&args_map, OPEN_DASHBOARD_KEYS, "open_dashboard")?;
                    let mut q = parse_query_params(&args_map)?;
                    let trigger_sync = opt_bool(&args_map, "triggerSync")?;
                    let mut guard = rt.lock().map_err(|_| RpcError::internal("runtime lock poisoned"))?;
                    let PulseRuntime { db, sync, home_dir, .. } = &mut *guard;
                    let should_sync = match trigger_sync {
                        Some(b) => b,
                        None => db.get_meta("last_sync_ms").is_none(),
                    };
                    if should_sync {
                        sync.run_incremental_sync(db, home_dir, 8_000, 0, Some(&ctx.cancel))
                            .map_err(|e| RpcError::internal(e.to_string()))?;
                    }
                    let prefs = db.get_prefs();
                    apply_saved_prefs(&mut q, &prefs);
                    q.tab = Some("logs".to_owned());
                    q.page = Some(1);
                    q.page_size = Some(30);
                    let sources = sync.probe_all_sources(db, home_dir);
                    let payload = db
                        .query_dashboard(&q, sources)
                        .map_err(|e| RpcError::internal(e.to_string()))?;
                    let md = format_dashboard_markdown(&payload);
                    let sc = serde_json::to_value(&payload).map_err(|e| RpcError::internal(e.to_string()))?;
                    Ok(tool_result(md, Some(sc), false))
                }
                "ui_query" => {
                    assert_allowed_keys(&args_map, UI_QUERY_KEYS, "ui_query")?;
                    let action = args_map.get("action").and_then(Value::as_str).unwrap_or("");
                    match action {
                        "set_prefs" => {
                            assert_allowed_keys(&args_map, SET_PREFS_KEYS, "ui_query(set_prefs)")?;
                            let prefs_obj = args_map
                                .get("setPrefs")
                                .and_then(Value::as_object)
                                .ok_or_else(|| RpcError::invalid_params("setPrefs must be a plain object"))?;
                            let guard = rt.lock().map_err(|_| RpcError::internal("runtime lock poisoned"))?;
                            guard
                                .db
                                .set_prefs(prefs_obj)
                                .map_err(|e| RpcError::internal(e.to_string()))?;
                            let updated = guard.db.get_prefs();
                            Ok(tool_result("ok", Some(json!({ "ok": true, "prefs": updated })), false))
                        }
                        "update_pricing" => {
                            let q = parse_query_params(&args_map)?;
                            let fetched = fetch_ccswitch_pricing(10);
                            let mut guard = rt.lock().map_err(|_| RpcError::internal("runtime lock poisoned"))?;
                            let pricing_update = match fetched {
                                Ok((version, models)) => {
                                    match write_pricing_override(&guard.data_dir, &version, &models) {
                                        Ok(_) => {
                                            let next = PricingEngine::load(
                                                guard.plugin_root.as_deref(),
                                                Some(&guard.data_dir),
                                            );
                                            if let Err(err) = guard.db.reload_pricing(next) {
                                                PricingUpdateStatus {
                                                    ok: false,
                                                    count: None,
                                                    version: None,
                                                    error: Some(err.to_string()),
                                                }
                                            } else {
                                                PricingUpdateStatus {
                                                    ok: true,
                                                    count: Some(models.len()),
                                                    version: Some(version),
                                                    error: None,
                                                }
                                            }
                                        }
                                        Err(err) => PricingUpdateStatus {
                                            ok: false,
                                            count: None,
                                            version: None,
                                            error: Some(err),
                                        },
                                    }
                                }
                                Err(err) => PricingUpdateStatus {
                                    ok: false,
                                    count: None,
                                    version: None,
                                    error: Some(err),
                                },
                            };
                            let PulseRuntime { db, sync, home_dir, .. } = &mut *guard;
                            let sources = sync.probe_all_sources(db, home_dir);
                            let mut payload = db
                                .query_dashboard(&q, sources)
                                .map_err(|e| RpcError::internal(e.to_string()))?;
                            payload.pricing_update = Some(pricing_update);
                            let md = format_dashboard_markdown(&payload);
                            let sc = serde_json::to_value(&payload)
                                .map_err(|e| RpcError::internal(e.to_string()))?;
                            Ok(tool_result(md, Some(sc), false))
                        }
                        "query" => {
                            let has_prefs = args_map.contains_key("setPrefs");
                            let trigger_sync = opt_bool(&args_map, "triggerSync")? == Some(true);
                            let if_changed_since = if has_prefs {
                                None
                            } else {
                                opt_num(&args_map, "ifChangedSince")?.map(|v| v.trunc() as i64)
                            };
                            let q = parse_query_params(&args_map)?;
                            let mut guard = rt.lock().map_err(|_| RpcError::internal("runtime lock poisoned"))?;
                            if let Some(prefs_val) = args_map.get("setPrefs") {
                                let prefs_obj = prefs_val
                                    .as_object()
                                    .ok_or_else(|| RpcError::invalid_params("setPrefs must be a plain object"))?;
                                guard
                                    .db
                                    .set_prefs(prefs_obj)
                                    .map_err(|e| RpcError::internal(e.to_string()))?;
                            }
                            let PulseRuntime { db, sync, home_dir, .. } = &mut *guard;
                            if trigger_sync {
                                let budget = if if_changed_since.is_some() { 1_500 } else { 8_000 };
                                sync.run_incremental_sync(db, home_dir, budget, 0, Some(&ctx.cancel))
                                    .map_err(|e| RpcError::internal(e.to_string()))?;
                            }
                            if let Some(expected_rev) = if_changed_since {
                                let rev = db.get_data_rev();
                                if rev == expected_rev {
                                    let last_sync = db
                                        .get_meta("last_sync_ms")
                                        .and_then(|s| s.parse::<i64>().ok());
                                    return Ok(tool_result(
                                        "Unchanged",
                                        Some(json!({
                                            "unchanged": true,
                                            "dataRev": rev,
                                            "lastSyncMs": last_sync
                                        })),
                                        false,
                                    ));
                                }
                            }
                            let sources = sync.probe_all_sources(db, home_dir);
                            let payload = db
                                .query_dashboard(&q, sources)
                                .map_err(|e| RpcError::internal(e.to_string()))?;
                            let md = format_dashboard_markdown(&payload);
                            let sc = serde_json::to_value(&payload)
                                .map_err(|e| RpcError::internal(e.to_string()))?;
                            Ok(tool_result(md, Some(sc), false))
                        }
                        other => Err(RpcError::invalid_params(format!(
                            "Unknown ui_query action: {other}"
                        ))),
                    }
                }
                _ => Err(RpcError::invalid_params(format!("Unknown tool: {name}"))),
            }
        }
        other => Err(RpcError::method_not_found(format!("Method not found: {other}"))),
    }
}
