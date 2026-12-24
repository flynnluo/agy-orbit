//! Tool handlers for Pi Slice MCP server.

use super::*;
use crate::formatters::{
    format_chat_items_transcript, format_run_text, format_session_brief, format_status_snapshot,
};
use crate::models::{resolve_default_cwd, resolve_mode_defaults};
use crate::shared::{extract_latest_assistant_text, now_ms};
use crate::types::{MessageOrigin, SessionSource, ThinkingLevel, THINKING_LEVELS};

pub(crate) fn handle_tool_call(mgr: &Arc<PiSessionManager>, name: &str, args: &Map<String, Value>, ctx: &RequestContext) -> Result<Value, RpcError> {
    match name {
        "pi_start" => {
            if let Err(e) = check_allowed(args, &["prompt", "context", "model", "thinking", "cwd", "mode", "session_id", "session_file", "name"], "pi_start") {
                return Ok(fail(e.message));
            }
            let mode = match opt_mode(args) {
                Ok(m) => m,
                Err(e) => return Ok(fail(e)),
            };
            let thinking_arg = trim_opt(args, "thinking");
            if let Some(ref t) = thinking_arg {
                if ThinkingLevel::parse(t).is_none() {
                    return Ok(fail(format!("Invalid thinking level: {t}")));
                }
            }
            let prompt = trim_opt(args, "prompt");
            let context = trim_opt(args, "context");
            let combined = merge_context_and_prompt(context.as_deref(), prompt.as_deref());
            let sid = trim_opt(args, "session_id");
            let sfile = trim_opt(args, "session_file");
            let model = trim_opt(args, "model");
            let cwd = trim_opt(args, "cwd");
            let name_opt = trim_opt(args, "name");

            if combined.is_none() && sfile.is_none() && sid.is_none() && name_opt.is_none() {
                let ui = build_initial_ui_payload(mgr, None);
                let count = ui["sessions"].as_array().map_or(0, Vec::len);
                let s = if count == 1 { "" } else { "s" };
                return Ok(ok(format!("Pi Slice ready ({count} active session{s})."), ui));
            }

            let is_reusing = sid.as_deref().and_then(|id| mgr.find_session(id)).is_some_and(|s| s.is_alive());
            if combined.is_some() && !is_reusing && sfile.is_none() && cwd.is_none() {
                return Ok(fail(format!(
                    "cwd is required when starting a new pi session with a prompt. Pass the target workspace directory explicitly (do not rely on default {}).",
                    resolve_default_cwd()
                )));
            }

            let (dm, dt, dw) = if !is_reusing {
                resolve_mode_defaults(mode)
            } else {
                (None, None, Vec::new())
            };
            let eff_model = model.clone().or(dm);
            let eff_thinking = thinking_arg.or_else(|| if model.is_none() { dt.map(|l| l.as_str().to_owned()) } else { None });

            match mgr.get_or_start_session(sid, sfile, name_opt, cwd, mode, dw, eff_model, eff_thinking, SessionSource::Agent) {
                Ok(session) => {
                    let mut run_id = None;
                    let mut disposition = "opened".to_owned();
                    if let Some(p) = combined {
                        match session.send_prompt(&p, MessageOrigin::Agent, None, None) {
                            Ok((rid, disp, _)) => {
                                run_id = rid;
                                disposition = disp;
                            }
                            Err(e) => return Ok(fail(e)),
                        }
                    }
                    let summary = session.get_summary();
                    let mut ui = build_initial_ui_payload(mgr, Some(&summary.session_key));
                    let warn_text = summary
                        .warnings
                        .as_ref()
                        .filter(|w| !w.is_empty())
                        .map_or_else(String::new, |w| format!(" warnings=[{}]", w.join(" ; ")));
                    let msg = if run_id.is_some() {
                        format!(
                            "Started pi run: sessionKey={} sessionId={} runId={} cwd={}{} model={} thinking={} disposition={disposition}.{warn_text} Call pi_wait with session_id=\"{}\" and run_id=\"{}\" (or poll with pi_status).",
                            summary.session_key,
                            summary.session_id,
                            run_id.as_deref().unwrap_or("none"),
                            summary.cwd,
                            summary.mode.map_or_else(String::new, |m| format!(" mode={}", m.as_str())),
                            summary.model.as_deref().unwrap_or("default"),
                            summary.thinking_level.as_deref().unwrap_or("default"),
                            summary.session_key,
                            run_id.as_deref().unwrap_or("")
                        )
                    } else {
                        format!("Opened pi session: {}{warn_text}", format_session_brief(&summary))
                    };
                    if let Some(obj) = ui.as_object_mut() {
                        obj.insert("sessionKey".to_owned(), json!(summary.session_key));
                        obj.insert("sessionId".to_owned(), json!(summary.session_id));
                        obj.insert("cwd".to_owned(), json!(summary.cwd));
                        obj.insert("mode".to_owned(), json!(summary.mode));
                        obj.insert("runId".to_owned(), json!(run_id));
                        obj.insert("status".to_owned(), json!(summary.status));
                        obj.insert("disposition".to_owned(), json!(disposition));
                        obj.insert("model".to_owned(), json!(summary.model));
                        obj.insert("thinkingLevel".to_owned(), json!(summary.thinking_level));
                        obj.insert("warnings".to_owned(), json!(summary.warnings.unwrap_or_default()));
                    }
                    Ok(ok(msg, ui))
                }
                Err(e) => Ok(fail(e)),
            }
        }
        "pi_send" => {
            if let Err(e) = check_allowed(args, &["session_id", "message", "context", "mode"], "pi_send") {
                return Ok(fail(e.message));
            }
            let Some(msg) = trim_opt(args, "message") else {
                return Ok(fail("message is required and cannot be empty"));
            };
            let session = match resolve_target_session(mgr, trim_opt(args, "session_id").as_deref()) {
                Ok(s) => s,
                Err(e) => return Ok(fail(e)),
            };
            let mode_raw = args.get("mode").and_then(Value::as_str).unwrap_or("auto");
            let behavior = match mode_raw {
                "steer" => Some("steer"),
                "follow_up" => Some("followUp"),
                "auto" if session.is_busy() => Some("steer"),
                "auto" | "prompt" => None,
                other => return Ok(fail(format!("Invalid mode: {other}"))),
            };
            let payload = merge_context_and_prompt(trim_opt(args, "context").as_deref(), Some(&msg)).unwrap();
            match session.send_prompt(&payload, MessageOrigin::Agent, behavior, None) {
                Ok((rid, disp, eff)) => {
                    let s = session.get_summary();
                    let next = if eff == "prompt" && rid.is_some() {
                        format!(
                            " Call pi_wait with session_id=\"{}\" and run_id=\"{}\" to await completion.",
                            s.session_key,
                            rid.as_deref().unwrap_or("")
                        )
                    } else {
                        String::new()
                    };
                    Ok(ok(
                        format!(
                            "Delivered to pi ({eff}): sessionKey={} sessionId={} runId={} disposition={disp}.{next}",
                            s.session_key,
                            s.session_id,
                            rid.as_deref().unwrap_or("none")
                        ),
                        json!({
                            "sessionKey": s.session_key,
                            "sessionId": s.session_id,
                            "runId": rid,
                            "mode": eff,
                            "disposition": disp,
                            "status": s.status,
                        }),
                    ))
                }
                Err(e) => Ok(fail(e)),
            }
        }
        "pi_abort" => {
            if let Err(e) = check_allowed(args, &["session_id", "clear_queue"], "pi_abort") {
                return Ok(fail(e.message));
            }
            let session = match resolve_target_session(mgr, trim_opt(args, "session_id").as_deref()) {
                Ok(s) => s,
                Err(e) => return Ok(fail(e)),
            };
            match session.abort(MessageOrigin::Agent, opt_bool_or(args, "clear_queue", false)) {
                Ok(()) => Ok(ok(
                    format!("Aborted pi session {}.", session.session_id()),
                    json!({ "sessionKey": session.session_key, "sessionId": session.session_id(), "aborted": true }),
                )),
                Err(e) => Ok(fail(e)),
            }
        }
        "pi_wait" => {
            if let Err(e) = check_allowed(args, &["session_id", "run_id", "timeout_seconds"], "pi_wait") {
                return Ok(fail(e.message));
            }
            let Some(sid) = trim_opt(args, "session_id") else {
                return Ok(fail("session_id is required"));
            };
            let timeout_sec = opt_f64_or(args, "timeout_seconds", 600.0).clamp(5.0, 1800.0);
            match mgr.wait_for_run(&sid, trim_opt(args, "run_id").as_deref(), (timeout_sec * 1000.0) as u64, Some(&ctx.cancel)) {
                Ok(res) => Ok(ok(format_run_text(&res), serde_json::to_value(res).unwrap_or(Value::Null))),
                Err(e) => Ok(fail(e)),
            }
        }
        "pi_status" => {
            if let Err(e) = check_allowed(args, &["session_ids"], "pi_status") {
                return Ok(fail(e.message));
            }
            let ids: Option<Vec<String>> = args.get("session_ids").and_then(Value::as_array).map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned))
                    .collect()
            });
            let (warm, busy, sessions, missing) = mgr.get_status_snapshots(ids.as_deref());
            let mut lines = vec![format!(
                "Active pi sessions: {} shown | warm={warm}/{MAX_WARM_SESSIONS} | busy={busy}",
                sessions.len()
            )];
            for s in &sessions {
                lines.push(format_status_snapshot(s));
            }
            if !missing.is_empty() {
                lines.push(format!("Missing session IDs: {}", missing.join(", ")));
            }
            Ok(ok(
                lines.join("\n"),
                json!({
                    "warmCount": warm,
                    "busyCount": busy,
                    "maxWarmSessions": MAX_WARM_SESSIONS,
                    "sessions": sessions,
                    "missingIds": missing,
                }),
            ))
        }
        "pi_close" => {
            if let Err(e) = check_allowed(args, &["session_id"], "pi_close") {
                return Ok(fail(e.message));
            }
            let Some(sid) = trim_opt(args, "session_id") else {
                return Ok(fail("session_id is required"));
            };
            let (closed, was_busy, sk, s_id) = mgr.close_session(&sid);
            if !closed {
                return Ok(fail(format!("Active pi session not found: {sid}")));
            }
            Ok(ok(
                format!(
                    "Closed pi session {} (key={}{}).",
                    s_id.as_deref().unwrap_or(""),
                    sk.as_deref().unwrap_or(""),
                    if was_busy { ", interrupted active run" } else { "" }
                ),
                json!({ "closed": true, "wasBusy": was_busy, "sessionKey": sk, "sessionId": s_id }),
            ))
        }
        "pi_list_sessions" => {
            if let Err(e) = check_allowed(args, &["limit"], "pi_list_sessions") {
                return Ok(fail(e.message));
            }
            let limit = opt_f64_or(args, "limit", 25.0).clamp(1.0, 100.0) as usize;
            let active = mgr.list_active_summaries();
            let historical = mgr.list_historical(limit);
            let mut lines = vec![format!("Active RPC sessions ({}):", active.len())];
            for s in &active {
                lines.push(format!("- {}", format_session_brief(s)));
            }
            lines.push(String::new());
            lines.push(format!("Historical sessions ({}):", historical.len()));
            for h in &historical {
                lines.push(format!(
                    "- {} | id={} | model={} | msgs={} | file={}",
                    h.title,
                    h.session_id,
                    h.model.as_deref().unwrap_or("?"),
                    h.message_count,
                    h.file_path
                ));
            }
            Ok(ok(lines.join("\n"), json!({ "active": active, "historical": historical })))
        }
        "pi_get_session" => {
            if let Err(e) = check_allowed(args, &["session_id", "session_file", "max_items", "latest_only"], "pi_get_session") {
                return Ok(fail(e.message));
            }
            let id = trim_opt(args, "session_id");
            let file = trim_opt(args, "session_file");
            let max_items = opt_f64_or(args, "max_items", 40.0).clamp(5.0, 200.0) as usize;
            let latest_only = opt_bool_or(args, "latest_only", false);
            if let Some(sid) = id {
                let detail = match mgr.get_session_detail(&sid) {
                    Ok(d) => d,
                    Err(e) => return Ok(fail(e)),
                };
                if latest_only {
                    let latest = extract_latest_assistant_text(&detail.items);
                    let short_m = detail.summary.model.as_deref().map_or("default", |m| m.find('/').map_or(m, |i| &m[i + 1..]));
                    return Ok(ok(
                        format!(
                            "{}\n\n— pi · {} · {short_m}",
                            if latest.is_empty() { "(No assistant text found.)" } else { &latest },
                            detail.summary.title
                        ),
                        json!({
                            "summary": {
                                "sessionKey": detail.summary.session_key,
                                "sessionId": detail.summary.session_id,
                                "title": detail.summary.title,
                                "model": detail.summary.model,
                                "thinkingLevel": detail.summary.thinking_level,
                                "status": detail.summary.status,
                            },
                            "latestText": latest
                        }),
                    ));
                }
                let start = detail.items.len().saturating_sub(max_items);
                let recent = &detail.items[start..];
                let mut lines = vec![
                    format!("Active session: {}", format_session_brief(&detail.summary)),
                    format!(
                        "cwd={} tokens={} tools={} errors={}",
                        detail.summary.cwd,
                        detail.summary.stats.total_tokens.round() as u64,
                        detail.summary.stats.tool_count,
                        detail.summary.stats.tool_errors
                    ),
                    String::new(),
                ];
                lines.extend(format_chat_items_transcript(recent, true));
                return Ok(ok(
                    lines.join("\n"),
                    json!({
                        "summary": {
                            "sessionKey": detail.summary.session_key,
                            "sessionId": detail.summary.session_id,
                            "sessionFile": detail.summary.session_file,
                            "title": detail.summary.title,
                            "cwd": detail.summary.cwd,
                            "model": detail.summary.model,
                            "thinkingLevel": detail.summary.thinking_level,
                            "status": detail.summary.status,
                            "stats": detail.summary.stats,
                        },
                        "items": recent
                    }),
                ));
            }
            if let Some(fp) = file {
                let hist = match mgr.get_historical_detail(&fp, max_items) {
                    Ok(h) => h,
                    Err(e) => return Ok(fail(e)),
                };
                if latest_only {
                    let latest = extract_latest_assistant_text(&hist.items);
                    let short_m = hist.meta.model.as_deref().map_or("?", |m| m.find('/').map_or(m, |i| &m[i + 1..]));
                    return Ok(ok(
                        format!(
                            "{}\n\n— pi history · {} · {short_m}",
                            if latest.is_empty() { "(No assistant text found.)" } else { &latest },
                            hist.meta.title
                        ),
                        json!({ "meta": hist.meta, "latestText": latest }),
                    ));
                }
                let mut lines = vec![
                    format!(
                        "Historical session: {} | id={} | model={}",
                        hist.meta.title,
                        hist.meta.session_id,
                        hist.meta.model.as_deref().unwrap_or("?")
                    ),
                    format!(
                        "cwd={} tokens={} tools={} errors={}",
                        hist.meta.cwd,
                        hist.stats.total_tokens.round() as u64,
                        hist.stats.tool_count,
                        hist.stats.tool_errors
                    ),
                    String::new(),
                ];
                lines.extend(format_chat_items_transcript(&hist.items, false));
                return Ok(ok(
                    lines.join("\n"),
                    json!({ "meta": hist.meta, "stats": hist.stats, "items": hist.items, "truncated": hist.truncated }),
                ));
            }
            Ok(fail("Provide either session_id or session_file"))
        }
        "pi_list_models" => {
            if let Err(e) = check_allowed(args, &["refresh"], "pi_list_models") {
                return Ok(fail(e.message));
            }
            let models = mgr.list_models(opt_bool_or(args, "refresh", false));
            let mut lines = vec![format!("Available pi models ({}):", models.len())];
            for m in &models {
                let think_lbl = match &m.available_thinking_levels {
                    Some(l) if !l.is_empty() => l.iter().map(|t| t.as_str()).collect::<Vec<_>>().join("|"),
                    _ if m.thinking => "yes".to_owned(),
                    _ => "off".to_owned(),
                };
                let name_part = m.name.as_deref().map_or_else(String::new, |n| format!(" ({n})"));
                lines.push(format!(
                    "- {}{name_part} [ctx={}, maxOut={}, thinking={think_lbl}]",
                    m.full_id,
                    m.context.as_deref().unwrap_or("?"),
                    m.max_out.as_deref().unwrap_or("?")
                ));
            }
            Ok(ok(lines.join("\n"), json!({ "models": models, "thinkingLevels": THINKING_LEVELS })))
        }
        "pi_slice" => {
            let ui = build_initial_ui_payload(mgr, None);
            let count = ui["sessions"].as_array().map_or(0, Vec::len);
            let s = if count == 1 { "" } else { "s" };
            Ok(ok(format!("Pi Slice opened ({count} active session{s})."), ui))
        }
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

