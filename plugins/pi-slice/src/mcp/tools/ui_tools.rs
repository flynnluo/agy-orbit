//! App-only `ui_*` MCP tool handlers for the Pi Slice UI.

use crate::mcp::*;
use crate::models::{resolve_default_cwd, resolve_mode_defaults};
use crate::types::{MessageOrigin, SessionSource, THINKING_LEVELS};

pub(super) fn handle(
    mgr: &Arc<PiSessionManager>,
    name: &str,
    args: &Map<String, Value>,
    ctx: &RequestContext,
) -> Result<Value, RpcError> {
    match name {
        "ui_poll_events" => {
            if let Err(e) = check_allowed(args, &["cursor", "waitMs", "sessionKey", "sessionsSeq"], "ui_poll_events") {
                return Ok(fail(e.message));
            }
            let cursor = opt_f64_or(args, "cursor", 0.0).max(0.0) as u64;
            let wait_ms = opt_f64_or(args, "waitMs", 10_000.0).max(0.0) as u64;
            let sk = trim_opt(args, "sessionKey");
            let sseq = opt_f64(args, "sessionsSeq").ok().flatten().map(|v| v.max(0.0) as u64);
            let poll = mgr.poll_events(cursor, wait_ms, sk.as_deref(), Some(&ctx.cancel), sseq);
            Ok(ok("ok", serde_json::to_value(poll).unwrap_or(Value::Null)))
        }
        "ui_sessions" => {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("");
            match action {
                "list" => {
                    let limit = opt_f64_or(args, "limit", 60.0).clamp(1.0, 200.0) as usize;
                    let historical = mgr.list_historical(limit);
                    let models = mgr.list_models(opt_bool_or(args, "refreshModels", false));
                    Ok(ok(
                        "ok",
                        json!({
                            "sessions": mgr.list_active_summaries(),
                            "historical": historical,
                            "models": models,
                            "defaultCwd": resolve_default_cwd(),
                            "thinkingLevels": THINKING_LEVELS,
                            "serverTime": now_ms(),
                        }),
                    ))
                }
                "get" => {
                    let Some(sk) = trim_opt(args, "sessionKey") else {
                        return Ok(fail("sessionKey is required"));
                    };
                    match mgr.get_session_detail(&sk) {
                        Ok(d) => Ok(ok("ok", serde_json::to_value(d).unwrap_or(Value::Null))),
                        Err(e) => Ok(fail(e)),
                    }
                }
                "history" => {
                    let Some(fp) = trim_opt(args, "filePath") else {
                        return Ok(fail("filePath is required"));
                    };
                    let max_items = opt_f64_or(args, "maxItems", 200.0).clamp(20.0, 400.0) as usize;
                    match mgr.get_historical_detail(&fp, max_items) {
                        Ok(h) => Ok(ok(
                            "ok",
                            json!({
                                "meta": h.meta,
                                "items": h.items,
                                "stats": h.stats,
                                "contextTokens": h.context_tokens,
                                "totalItems": h.total_items,
                                "truncated": h.truncated,
                            }),
                        )),
                        Err(e) => Ok(fail(e)),
                    }
                }
                "create" => {
                    let mode = match opt_mode(args) {
                        Ok(m) => m,
                        Err(e) => return Ok(fail(e)),
                    };
                    let req_model = trim_opt(args, "model");
                    let req_thinking = trim_opt(args, "thinking");
                    let (dm, dt, dw) = if mode.is_some() {
                        resolve_mode_defaults(mode)
                    } else {
                        (None, None, Vec::new())
                    };
                    let eff_m = req_model.clone().or(dm);
                    let eff_t = req_thinking.or_else(|| if req_model.is_none() { dt.map(|l| l.as_str().to_owned()) } else { None });
                    match mgr.get_or_start_session(None, None, trim_opt(args, "name"), trim_opt(args, "cwd"), mode, dw, eff_m, eff_t, SessionSource::Sidebar) {
                        Ok(session) => {
                            if let Some(p) = trim_opt(args, "prompt") {
                                if let Err(e) = session.send_prompt(&p, MessageOrigin::Sidebar, None, None) {
                                    return Ok(fail(e));
                                }
                            }
                            Ok(ok("ok", serde_json::to_value(session.get_detail()).unwrap_or(Value::Null)))
                        }
                        Err(e) => Ok(fail(e)),
                    }
                }
                "resume" => {
                    let Some(fp) = trim_opt(args, "filePath") else {
                        return Ok(fail("filePath is required"));
                    };
                    match mgr.get_or_start_session(None, Some(fp), None, trim_opt(args, "cwd"), None, Vec::new(), None, None, SessionSource::Resumed) {
                        Ok(s) => Ok(ok("ok", serde_json::to_value(s.get_detail()).unwrap_or(Value::Null))),
                        Err(e) => Ok(fail(e)),
                    }
                }
                "close" => {
                    let Some(sk) = trim_opt(args, "sessionKey") else {
                        return Ok(fail("sessionKey is required"));
                    };
                    let _ = mgr.close_session(&sk);
                    Ok(ok("ok", json!({ "closed": true, "sessions": mgr.list_active_summaries() })))
                }
                "delete_history" => {
                    let Some(fp) = trim_opt(args, "filePath") else {
                        return Ok(fail("filePath is required"));
                    };
                    match mgr.delete_historical(&fp) {
                        Ok((safe, method)) => Ok(ok(
                            "ok",
                            json!({
                                "deleted": true,
                                "filePath": safe,
                                "method": method,
                                "sessions": mgr.list_active_summaries(),
                                "historical": mgr.list_historical(60),
                            }),
                        )),
                        Err(e) => Ok(fail(e)),
                    }
                }
                other => Ok(fail(format!("Unknown ui_sessions action: {other}"))),
            }
        }
        "ui_action" => {
            let Some(sk) = trim_opt(args, "sessionKey") else {
                return Ok(fail("sessionKey is required"));
            };
            let Some(session) = mgr.find_session(&sk) else {
                return Ok(fail(format!("Active session not found: {sk}")));
            };
            let action = args.get("action").and_then(Value::as_str).unwrap_or("");
            match action {
                "send" => {
                    let msg = args.get("message").and_then(Value::as_str).unwrap_or("");
                    let imgs = match parse_images(args) {
                        Ok(i) => i,
                        Err(e) => return Ok(fail(e)),
                    };
                    let behavior = match args.get("delivery").and_then(Value::as_str) {
                        Some("steer") => Some("steer"),
                        Some("follow_up") => Some("followUp"),
                        _ => None,
                    };
                    match session.send_prompt(msg, MessageOrigin::Sidebar, behavior, imgs.as_deref()) {
                        Ok((rid, disp, eff)) => Ok(ok(
                            "ok",
                            json!({ "runId": rid, "disposition": disp, "effectiveMode": eff }),
                        )),
                        Err(e) => Ok(fail(e)),
                    }
                }
                "abort" => match session.abort(MessageOrigin::Sidebar, opt_bool_or(args, "clearQueue", false)) {
                    Ok(()) => Ok(ok("ok", json!({ "aborted": true }))),
                    Err(e) => Ok(fail(e)),
                },
                "clear_queue" => match session.clear_queue(MessageOrigin::Sidebar) {
                    Ok(q) => Ok(ok("ok", serde_json::to_value(q).unwrap_or(Value::Null))),
                    Err(e) => Ok(fail(e)),
                },
                "compact" => match session.compact(trim_opt(args, "customInstructions").as_deref()) {
                    Ok(d) => Ok(ok("ok", serde_json::to_value(d).unwrap_or(Value::Null))),
                    Err(e) => Ok(fail(e)),
                },
                "new" => match session.new_session() {
                    Ok(d) => Ok(ok("ok", serde_json::to_value(d).unwrap_or(Value::Null))),
                    Err(e) => Ok(fail(e)),
                },
                "set_model" => {
                    let Some(m) = trim_opt(args, "model") else {
                        return Ok(fail("model is required"));
                    };
                    match session.set_model(&m, MessageOrigin::Sidebar) {
                        Ok(s) => Ok(ok("ok", serde_json::to_value(s).unwrap_or(Value::Null))),
                        Err(e) => Ok(fail(e)),
                    }
                }
                "set_thinking" => {
                    let Some(l) = trim_opt(args, "level") else {
                        return Ok(fail("level is required"));
                    };
                    match session.set_thinking(&l, MessageOrigin::Sidebar) {
                        Ok(s) => Ok(ok("ok", serde_json::to_value(s).unwrap_or(Value::Null))),
                        Err(e) => Ok(fail(e)),
                    }
                }
                "set_name" => {
                    let Some(n) = trim_opt(args, "name") else {
                        return Ok(fail("name is required"));
                    };
                    match session.set_session_name(&n) {
                        Ok(s) => Ok(ok("ok", serde_json::to_value(s).unwrap_or(Value::Null))),
                        Err(e) => Ok(fail(e)),
                    }
                }
                "bash" => {
                    let Some(cmd) = trim_opt(args, "command") else {
                        return Ok(fail("command is required"));
                    };
                    match session.run_bash(&cmd, opt_bool_or(args, "excludeFromContext", false)) {
                        Ok(item) => Ok(ok("ok", json!({ "item": item }))),
                        Err(e) => Ok(fail(e)),
                    }
                }
                "abort_bash" => match session.abort_bash() {
                    Ok(()) => Ok(ok("ok", json!({ "aborted": true }))),
                    Err(e) => Ok(fail(e)),
                },
                "respond_ui" => {
                    let Some(did) = trim_opt(args, "dialogId") else {
                        return Ok(fail("dialogId is required"));
                    };
                    let val = args.get("value").and_then(Value::as_str);
                    let conf = args.get("confirmed").and_then(Value::as_bool);
                    let canc = opt_bool_or(args, "cancelled", false);
                    match session.respond_ui_dialog(&did, val, conf, canc) {
                        Ok(()) => Ok(ok("ok", json!({ "responded": true }))),
                        Err(e) => Ok(fail(e)),
                    }
                }
                other => Ok(fail(format!("Unknown ui_action action: {other}"))),
            }
        }
        other => Err(RpcError::invalid_params(format!("Unknown tool: {other}"))),
    }
}
