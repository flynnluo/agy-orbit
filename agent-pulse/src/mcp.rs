//! MCP stdio handler exposing `open_dashboard`, `ui_query`, and `ui://agent-pulse/app.html`.

use crate::db::PulseDatabase;
use crate::format::format_dashboard_markdown;
use crate::pricing::{
    fetch_latest_pricing, read_pricing_diagnostics, write_pricing_override, PricingEngine,
};
use crate::sync::SyncEngine;
use crate::types::{PricingUpdateStatus, QueryParams, TimeRangePreset, APP_VERSION};
use crate::mcp_stdio::{
    check_allowed, dispatch_mcp, opt_bool, opt_f64 as opt_num, tool_meta_app_only,
    tool_meta_with_ui, tool_result, Entrypoint, JsonRpcRequest, RequestContext, RpcError,
    ServerInfo, UiResourceSpec,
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
    "sessionFilter",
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
    "sessionFilter",
    "sortBy",
    "sortDir",
    "tab",
    "page",
    "pageSize",
    "splitModelsBySource",
    "includePrevSeries",
    "triggerSync",
    "ifChangedSince",
    "pricingSource",
    "setPrefs",
];

const SET_PREFS_KEYS: &[&str] = &["action", "setPrefs"];
const UPDATE_PRICING_KEYS: &[&str] = &[
    "action",
    "pricingSource",
    "range",
    "startMs",
    "endMs",
    "logStartMs",
    "logEndMs",
    "tzOffsetMin",
    "agentFilter",
    "modelFilter",
    "subagentFilter",
    "sessionFilter",
    "sortBy",
    "sortDir",
    "tab",
    "page",
    "pageSize",
    "splitModelsBySource",
];
const VALID_AGENTS: &[&str] = &["all", "agy", "pi", "codex", "opencode"];
const VALID_SUBS: &[&str] = &["all", "main", "subagent"];
const VALID_TABS: &[&str] = &["logs", "providers", "models"];
const VALID_LOG_SORTS: &[&str] = &[
    "time",
    "app",
    "provider",
    "model",
    "hitRate",
    "speed",
    "ttft",
    "cacheHit",
    "cost",
    "freshIn",
    "output",
    "thinking",
    "cacheWrite",
    "totalTime",
];
const VALID_SORT_DIRS: &[&str] = &["asc", "desc"];

pub struct PulseRuntime {
    pub db: Mutex<PulseDatabase>,
    pub sync: SyncEngine,
    pub pricing_gate: Mutex<()>,
    pub plugin_root: Option<PathBuf>,
    pub home_dir: PathBuf,
    pub data_dir: PathBuf,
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
    if let Some(v) = args.get("sessionFilter") {
        let s = v
            .as_str()
            .ok_or_else(|| RpcError::invalid_params("sessionFilter must be a string"))?;
        q.session_filter = Some(s.to_owned());
    }
    if let Some(v) = args.get("sortBy") {
        let s = v
            .as_str()
            .filter(|s| VALID_LOG_SORTS.contains(s))
            .ok_or_else(|| RpcError::invalid_params("Invalid sortBy"))?;
        q.sort_by = Some(s.to_owned());
    }
    if let Some(v) = args.get("sortDir") {
        let s = v
            .as_str()
            .filter(|s| VALID_SORT_DIRS.contains(s))
            .ok_or_else(|| RpcError::invalid_params("Invalid sortDir"))?;
        q.sort_dir = Some(s.to_owned());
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
    q.include_prev_series = opt_bool(args, "includePrevSeries")?;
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
                        "range": { "type": "string", "enum": ["today", "24h", "yesterday", "7d", "30d", "all"] },
                        "tzOffsetMin": { "type": "number" },
                        "agentFilter": { "type": "string", "enum": ["all", "agy", "pi", "codex", "opencode"] },
                        "modelFilter": { "type": "string" },
                        "subagentFilter": { "type": "string", "enum": ["all", "main", "subagent"] },
                        "sessionFilter": { "type": "string" },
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
                        "range": { "type": "string", "enum": ["today", "24h", "yesterday", "7d", "30d", "all"] },
                        "startMs": { "type": "number" },
                        "endMs": { "type": "number" },
                        "logStartMs": { "type": "number" },
                        "logEndMs": { "type": "number" },
                        "tzOffsetMin": { "type": "number" },
                        "agentFilter": { "type": "string", "enum": ["all", "agy", "pi", "codex", "opencode"] },
                        "modelFilter": { "type": "string" },
                        "subagentFilter": { "type": "string", "enum": ["all", "main", "subagent"] },
                        "sessionFilter": { "type": "string" },
                        "sortBy": {
                            "type": "string",
                            "enum": [
                                "time", "app", "provider", "model", "hitRate", "speed", "ttft",
                                "cacheHit", "cost", "freshIn", "output", "thinking", "cacheWrite", "totalTime"
                            ]
                        },
                        "sortDir": { "type": "string", "enum": ["asc", "desc"] },
                        "tab": { "type": "string", "enum": ["logs", "providers", "models"] },
                        "page": { "type": "number" },
                        "pageSize": { "type": "number" },
                        "splitModelsBySource": { "type": "boolean" },
                        "includePrevSeries": { "type": "boolean" },
                        "triggerSync": { "type": "boolean" },
                        "ifChangedSince": { "type": "number" },
                        "pricingSource": { "type": "string", "enum": ["all", "magpie", "models_dev", "ccswitch"] },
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
    rt: &Arc<PulseRuntime>,
    req: JsonRpcRequest,
    ctx: RequestContext,
) -> Result<Value, RpcError> {
    dispatch_mcp(
        ServerInfo { name: SERVER_NAME, version: APP_VERSION },
        &UI_RESOURCE,
        tools_list,
        req,
        |name, args_map| match name {
                "open_dashboard" => {
                    check_allowed(&args_map, OPEN_DASHBOARD_KEYS, "open_dashboard")?;
                    let mut q = parse_query_params(&args_map)?;
                    let trigger_sync = opt_bool(&args_map, "triggerSync")?;
                    let (should_sync, should_bg_sync) = match trigger_sync {
                        Some(true) => (true, false),
                        Some(false) => (false, false),
                        None => {
                            let db = rt.db.lock().map_err(|_| RpcError::internal("db lock poisoned"))?;
                            match db.get_meta("last_sync_ms").and_then(|s| s.parse::<i64>().ok()) {
                                None => (true, false),
                                Some(last_ms) => (false, crate::adapters::now_ms() - last_ms > 60_000),
                            }
                        }
                    };
                    if should_sync {
                        rt.sync.clear_discover_cache();
                        rt.sync
                            .run_two_phase_sync(&rt.db, &rt.home_dir, 8_000, 0, Some(&ctx.cancel))
                            .map_err(|e| RpcError::internal(e.to_string()))?;
                    } else if should_bg_sync && !rt.sync.is_syncing() {
                        let rt_bg = Arc::clone(rt);
                        let _ = std::thread::Builder::new()
                            .name("pulse-bg-sync".to_owned())
                            .spawn(move || {
                                let _ = rt_bg
                                    .sync
                                    .run_two_phase_sync(&rt_bg.db, &rt_bg.home_dir, 5_000, 60, None);
                            });
                    }
                    let mut db = rt.db.lock().map_err(|_| RpcError::internal("db lock poisoned"))?;
                    let prefs = db.get_prefs();
                    apply_saved_prefs(&mut q, &prefs);
                    q.tab = Some("logs".to_owned());
                    q.page = Some(1);
                    q.page_size = Some(30);
                    let sources = rt.sync.probe_all_sources(&mut db, &rt.home_dir);
                    let mut payload = db
                        .query_dashboard(&q, sources)
                        .map_err(|e| RpcError::internal(e.to_string()))?;
                    payload.pricing_sources = read_pricing_diagnostics(&rt.data_dir);
                    let md = format_dashboard_markdown(&payload);
                    let sc = serde_json::to_value(&payload).map_err(|e| RpcError::internal(e.to_string()))?;
                    Ok(tool_result(md, Some(sc), false))
                }
                "ui_query" => {
                    check_allowed(&args_map, UI_QUERY_KEYS, "ui_query")?;
                    let action = args_map.get("action").and_then(Value::as_str).unwrap_or("");
                    match action {
                        "set_prefs" => {
                            check_allowed(&args_map, SET_PREFS_KEYS, "ui_query(set_prefs)")?;
                            let prefs_obj = args_map
                                .get("setPrefs")
                                .and_then(Value::as_object)
                                .ok_or_else(|| RpcError::invalid_params("setPrefs must be a plain object"))?;
                            let db = rt.db.lock().map_err(|_| RpcError::internal("db lock poisoned"))?;
                            db.set_prefs(prefs_obj)
                                .map_err(|e| RpcError::internal(e.to_string()))?;
                            let updated = db.get_prefs();
                            Ok(tool_result("ok", Some(json!({ "ok": true, "prefs": updated })), false))
                        }
                        "update_pricing" => {
                            check_allowed(&args_map, UPDATE_PRICING_KEYS, "ui_query(update_pricing)")?;
                            let q = parse_query_params(&args_map)?;
                            let target = args_map.get("pricingSource").and_then(Value::as_str);
                            if let Some(t) = target {
                                if !matches!(t, "all" | "magpie" | "models_dev" | "ccswitch") {
                                    return Err(RpcError::invalid_params("Invalid pricingSource"));
                                }
                            }
                            let merge_existing = matches!(target, Some("magpie" | "models_dev" | "ccswitch"));
                            let _pricing_guard = rt
                                .pricing_gate
                                .lock()
                                .map_err(|_| RpcError::internal("pricing lock poisoned"))?;
                            let fetched = fetch_latest_pricing(25, Some(&rt.home_dir), target);
                            let mut db = rt.db.lock().map_err(|_| RpcError::internal("db lock poisoned"))?;
                            let pricing_update = match fetched {
                                Ok(outcome) => {
                                    match write_pricing_override(
                                        &rt.data_dir,
                                        &outcome.version,
                                        &outcome.models,
                                        &outcome.sources,
                                        merge_existing,
                                    ) {
                                        Ok(_) => {
                                            let next = PricingEngine::load(
                                                rt.plugin_root.as_deref(),
                                                Some(&rt.data_dir),
                                            );
                                            if let Err(err) = db.reload_pricing(next) {
                                                PricingUpdateStatus {
                                                    ok: false,
                                                    count: None,
                                                    version: None,
                                                    error: Some(err.to_string()),
                                                    sources: outcome.sources,
                                                }
                                            } else {
                                                PricingUpdateStatus {
                                                    ok: true,
                                                    count: Some(outcome.models.len()),
                                                    version: Some(outcome.version),
                                                    error: None,
                                                    sources: outcome.sources,
                                                }
                                            }
                                        }
                                        Err(err) => PricingUpdateStatus {
                                            ok: false,
                                            count: None,
                                            version: None,
                                            error: Some(err),
                                            sources: outcome.sources,
                                        },
                                    }
                                }
                                Err((err, diags)) => PricingUpdateStatus {
                                    ok: false,
                                    count: None,
                                    version: None,
                                    error: Some(err),
                                    sources: diags,
                                },
                            };
                            let sources = rt.sync.probe_all_sources(&mut db, &rt.home_dir);
                            let mut payload = db
                                .query_dashboard(&q, sources)
                                .map_err(|e| RpcError::internal(e.to_string()))?;
                            payload.pricing_sources = if pricing_update.sources.is_empty() {
                                read_pricing_diagnostics(&rt.data_dir)
                            } else {
                                pricing_update.sources.clone()
                            };
                            payload.pricing_update = Some(pricing_update);
                            let sc = serde_json::to_value(&payload)
                                .map_err(|e| RpcError::internal(e.to_string()))?;
                            Ok(tool_result("ok", Some(sc), false))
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
                            if let Some(prefs_val) = args_map.get("setPrefs") {
                                let prefs_obj = prefs_val
                                    .as_object()
                                    .ok_or_else(|| RpcError::invalid_params("setPrefs must be a plain object"))?;
                                let db = rt.db.lock().map_err(|_| RpcError::internal("db lock poisoned"))?;
                                db.set_prefs(prefs_obj)
                                    .map_err(|e| RpcError::internal(e.to_string()))?;
                            }
                            if trigger_sync {
                                let budget = if if_changed_since.is_some() { 1_500 } else { 8_000 };
                                if if_changed_since.is_none() {
                                    rt.sync.clear_discover_cache();
                                }
                                rt.sync
                                    .run_two_phase_sync(&rt.db, &rt.home_dir, budget, 0, Some(&ctx.cancel))
                                    .map_err(|e| RpcError::internal(e.to_string()))?;
                            }
                            let mut db = rt.db.lock().map_err(|_| RpcError::internal("db lock poisoned"))?;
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
                            let sources = rt.sync.probe_all_sources(&mut db, &rt.home_dir);
                            let mut payload = db
                                .query_dashboard(&q, sources)
                                .map_err(|e| RpcError::internal(e.to_string()))?;
                            payload.pricing_sources = read_pricing_diagnostics(&rt.data_dir);
                            let sc = serde_json::to_value(&payload)
                                .map_err(|e| RpcError::internal(e.to_string()))?;
                            Ok(tool_result("ok", Some(sc), false))
                        }
                        other => Err(RpcError::invalid_params(format!(
                            "Unknown ui_query action: {other}"
                        ))),
                    }
                }
                _ => Err(RpcError::invalid_params(format!("Unknown tool: {name}"))),
        },
    )
}
