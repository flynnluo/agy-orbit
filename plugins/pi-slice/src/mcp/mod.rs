//! MCP stdio handler exposing 10 model tools + 3 app-only `ui_*` tools and `ui://pi-slice/app.html`.

mod schemas;
mod tools;

use crate::manager::{PiSessionManager, MAX_WARM_SESSIONS};
use crate::models::resolve_default_cwd;
use crate::shared::now_ms;
use crate::types::{ImageAttachment, SessionMode, THINKING_LEVELS};
use orbit_mcp::{
    check_allowed, dispatch_mcp, opt_bool_or, opt_f64, opt_f64_or, tool_fail, tool_ok, trim_opt,
    JsonRpcRequest, RequestContext, RpcError, ServerInfo, UiResourceSpec,
};
use serde_json::{json, Map, Value};
use std::sync::Arc;

pub(crate) const SERVER_NAME: &str = "pi-slice";
pub(crate) const APP_URI: &str = "ui://pi-slice/app.html";

pub const UI_RESOURCE: UiResourceSpec = UiResourceSpec {
    uri: APP_URI,
    name: "Pi Slice App",
    embedded_html: include_str!("../../dist/app.html"),
    dev_html_env: Some("PI_SLICE_APP_HTML"),
    prefers_border: false,
    scrollable: None,
};

pub(crate) fn ok(text: impl Into<String>, sc: Value) -> Value {
    tool_ok(text, Some(sc))
}

pub(crate) fn fail(msg: impl Into<String>) -> Value {
    tool_fail(msg)
}

pub(crate) fn opt_mode(args: &Map<String, Value>) -> Result<Option<SessionMode>, String> {
    match args.get("mode") {
        None => Ok(None),
        Some(Value::String(s)) => SessionMode::parse(s)
            .map(Some)
            .ok_or_else(|| format!("Invalid mode: {s} (expected readonly or write)")),
        Some(_) => Err("mode must be a string".to_owned()),
    }
}

pub(crate) fn parse_images(args: &Map<String, Value>) -> Result<Option<Vec<ImageAttachment>>, String> {
    let Some(val) = args.get("images") else {
        return Ok(None);
    };
    let arr = val.as_array().ok_or_else(|| "images must be an array".to_owned())?;
    if arr.len() > 4 {
        return Err(format!("Too many images ({}). Maximum is 4.", arr.len()));
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = item.as_object().ok_or_else(|| "image entry must be an object".to_owned())?;
        let data = obj.get("data").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or("image.data is required")?;
        let mime = obj.get("mimeType").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or("image.mimeType is required")?;
        out.push(ImageAttachment { data: data.to_owned(), mime_type: mime.to_owned() });
    }
    Ok(Some(out))
}

pub(crate) fn merge_context_and_prompt(context: Option<&str>, prompt: Option<&str>) -> Option<String> {
    match (context, prompt) {
        (Some(c), Some(p)) => Some(format!("<agy_context>\n{c}\n</agy_context>\n\n{p}")),
        (None, Some(p)) => Some(p.to_owned()),
        (Some(c), None) => Some(format!("<agy_context>\n{c}\n</agy_context>")),
        (None, None) => None,
    }
}

pub(crate) fn resolve_target_session(
    mgr: &PiSessionManager,
    requested_id: Option<&str>,
) -> Result<Arc<crate::rpc_session::PiRpcSession>, String> {
    if let Some(id) = requested_id {
        return mgr
            .find_session(id)
            .ok_or_else(|| format!("Active pi session not found: {id}"));
    }
    let active = mgr.list_active_summaries();
    if active.is_empty() {
        return Err("No active pi session found. Call pi_start first.".to_owned());
    }
    if active.len() >= 2 {
        let mut lines = vec![format!(
            "Multiple active pi sessions ({}) are running; pass session_id explicitly to avoid targeting the wrong session:",
            active.len()
        )];
        for s in active {
            lines.push(format!(
                "- {} | key={} | status={} | cwd={}",
                s.title,
                s.session_key,
                s.status.as_str(),
                s.cwd
            ));
        }
        return Err(lines.join("\n"));
    }
    mgr.find_session(&active[0].session_key)
        .ok_or_else(|| "No active pi session found.".to_owned())
}

pub(crate) fn build_initial_ui_payload(mgr: &PiSessionManager, focus_key: Option<&str>) -> Value {
    let sessions = mgr.list_active_summaries();
    let historical = mgr.list_historical(40);
    let models = mgr.list_models_nonblocking();
    let focus = focus_key
        .map(str::to_owned)
        .or_else(|| sessions.first().map(|s| s.session_key.clone()));
    json!({
        "focusSessionKey": focus,
        "sessions": sessions,
        "historical": historical,
        "models": models,
        "defaultCwd": resolve_default_cwd(),
        "thinkingLevels": THINKING_LEVELS,
        "serverTime": now_ms(),
    })
}


pub fn handle_request(
    mgr: &Arc<PiSessionManager>,
    req: JsonRpcRequest,
    ctx: RequestContext,
) -> Result<Value, RpcError> {
    dispatch_mcp(
        ServerInfo { name: SERVER_NAME, version: crate::shared::APP_VERSION },
        &UI_RESOURCE,
        schemas::tools_list,
        req,
        |name, args| tools::handle_tool_call(mgr, name, &args, &ctx),
    )
}
