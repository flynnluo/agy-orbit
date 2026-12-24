//! Queue, compaction, retry, bash, extension, and settle lifecycle handlers.

use super::EventCtx;
use super::super::*;

pub(super) fn handle_lifecycle_event(inner: &mut SessionInner, ev_type: &str, ev: &Value, ctx: &mut EventCtx<'_>) {
    match ev_type {
        "queue_update" => {
            inner.queue = QueueState {
                steering: ev
                    .get("steering")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).collect())
                    .unwrap_or_default(),
                follow_up: ev
                    .get("followUp")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).collect())
                    .unwrap_or_default(),
            };
            ctx.events.push(PendingEvent {
                event_type: "queue_update",
                payload: serde_json::to_value(&inner.queue).unwrap_or(Value::Null),
            });
            *ctx.emit_summary = true;
        }
        "thinking_level_changed" => {
            if let Some(lvl) = ev.get("level").and_then(Value::as_str) {
                inner.thinking_level = Some(lvl.to_owned());
                *ctx.emit_summary = true;
            }
        }
        "session_info_changed" => {
            inner.session_name = ev
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            *ctx.emit_summary = true;
        }
        "compaction_start" => {
            inner.stream.is_compacting = true;
            inner.recompute_status();
            inner.stream.streaming_seq += 1;
            let reason = ev.get("reason").and_then(Value::as_str).unwrap_or("auto");
            inner.upsert_item(
                ChatItem {
                    id: format!("cmp-start-{}", inner.stream.streaming_seq),
                    kind: "compaction".to_owned(),
                    timestamp: now_ms(),
                    origin: None,
                    streaming: None,
                    text: Some(format!("Compacting context ({reason})...")),
                    images: None,
                    blocks: None,
                    tool: None,
                    model: None,
                    thinking_level: None,
                    stop_reason: None,
                    usage: None,
                    error_message: None,
                    meta: None,
                },
                ctx.events,
            );
            *ctx.emit_summary = true;
        }
        "compaction_end" => {
            inner.stream.is_compacting = false;
            inner.recompute_status();
            let mut needs_refresh = true;
            if let Some(res) = ev.get("result").and_then(Value::as_object) {
                let mut u = UsageTotals::default();
                add_usage_to_totals(&mut u, res.get("usage"));
                inner.stats.input += u.input;
                inner.stats.output += u.output;
                inner.stats.cache_read += u.cache_read;
                inner.stats.cache_write += u.cache_write;
                inner.stats.total_tokens += u.total_tokens;
                inner.stats.cost_total += u.cost_total;
                if let Some(after) = res.get("estimatedTokensAfter").and_then(Value::as_f64).filter(|n| *n >= 0.0) {
                    inner.context_tokens = after.round() as u64;
                    needs_refresh = false;
                }
            }
            let aborted = ev.get("aborted").and_then(Value::as_bool).unwrap_or(false);
            let err = ev.get("errorMessage").and_then(Value::as_str);
            let text = if aborted {
                "Compaction aborted.".to_owned()
            } else if let Some(em) = err {
                format!("Compaction failed: {em}")
            } else if let Some(before) = ev.get("result").and_then(|r| r.get("tokensBefore")).and_then(Value::as_f64) {
                let after = ev
                    .get("result")
                    .and_then(|r| r.get("estimatedTokensAfter"))
                    .and_then(Value::as_f64)
                    .map_or_else(|| "?".to_owned(), |v| (v.round() as u64).to_string());
                format!("Context compacted ({} → {after} tokens).", before.round() as u64)
            } else {
                "Context compacted.".to_owned()
            };
            inner.stream.streaming_seq += 1;
            inner.upsert_item(
                ChatItem {
                    id: format!("cmp-end-{}", inner.stream.streaming_seq),
                    kind: "compaction".to_owned(),
                    timestamp: now_ms(),
                    origin: None,
                    streaming: None,
                    text: Some(text),
                    images: None,
                    blocks: None,
                    tool: None,
                    model: None,
                    thinking_level: None,
                    stop_reason: None,
                    usage: None,
                    error_message: None,
                    meta: Some(json!({"aborted": aborted, "willRetry": ev.get("willRetry")})),
                },
                ctx.events,
            );
            *ctx.refresh_stats = needs_refresh && !aborted && err.is_none();
            *ctx.emit_summary = true;
        }
        "auto_retry_start" => {
            inner.stream.streaming_seq += 1;
            let text = format!(
                "Retry {}/{} in {}ms: {}",
                ev.get("attempt").map_or("?".to_owned(), |v| v.to_string()),
                ev.get("maxAttempts").map_or("?".to_owned(), |v| v.to_string()),
                ev.get("delayMs").map_or("?".to_owned(), |v| v.to_string()),
                ev.get("errorMessage").and_then(Value::as_str).unwrap_or(""),
            );
            inner.upsert_item(
                ChatItem {
                    id: format!("retry-{}", inner.stream.streaming_seq),
                    kind: "retry".to_owned(),
                    timestamp: now_ms(),
                    origin: None,
                    streaming: None,
                    text: Some(text),
                    images: None,
                    blocks: None,
                    tool: None,
                    model: None,
                    thinking_level: None,
                    stop_reason: None,
                    usage: None,
                    error_message: None,
                    meta: None,
                },
                ctx.events,
            );
        }
        "auto_retry_end" => {
            if !ev.get("success").and_then(Value::as_bool).unwrap_or(false) {
                if let Some(fe) = ev.get("finalError").and_then(Value::as_str) {
                    inner.last_error = Some(fe.to_owned());
                    inner.stream.streaming_seq += 1;
                    inner.upsert_item(
                        ChatItem {
                            id: format!("retry-err-{}", inner.stream.streaming_seq),
                            kind: "error".to_owned(),
                            timestamp: now_ms(),
                            origin: None,
                            streaming: None,
                            text: Some(format!("Retry failed: {fe}")),
                            images: None,
                            blocks: None,
                            tool: None,
                            model: None,
                            thinking_level: None,
                            stop_reason: None,
                            usage: None,
                            error_message: None,
                            meta: None,
                        },
                        ctx.events,
                    );
                }
            }
            *ctx.emit_summary = true;
        }
        "extension_error" => {
            inner.stream.streaming_seq += 1;
            let text = format!(
                "[extension_error] {}: {}",
                ev.get("event").and_then(Value::as_str).unwrap_or(""),
                ev.get("error").and_then(Value::as_str).unwrap_or(""),
            );
            inner.upsert_item(
                ChatItem {
                    id: format!("ext-err-{}", inner.stream.streaming_seq),
                    kind: "error".to_owned(),
                    timestamp: now_ms(),
                    origin: None,
                    streaming: None,
                    text: Some(text),
                    images: None,
                    blocks: None,
                    tool: None,
                    model: None,
                    thinking_level: None,
                    stop_reason: None,
                    usage: None,
                    error_message: None,
                    meta: None,
                },
                ctx.events,
            );
        }
        "bash_execution_update" => {
            let ev_id = ev.get("id").and_then(Value::as_str);
            let matches_cmd = match (ev_id, inner.stream.active_bash_cmd_id.as_deref()) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            };
            if matches_cmd {
                if let Some(item_id) = inner.stream.active_bash_item_id.clone() {
                    if let Some(delta) = ev.get("delta").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        inner.stream.active_bash_raw_output.push_str(delta);
                        let stripped = strip_ansi(&inner.stream.active_bash_raw_output);
                        let (txt, trunc) = truncate_text(&stripped, MAX_TOOL_OUTPUT_CHARS);
                        if let Some(&pos) = inner.item_by_id.get(&item_id) {
                            if let Some(tool) = inner.items[pos].tool.as_mut() {
                                tool.output_text = txt;
                                tool.truncated = Some(trunc);
                                ctx.events.push(PendingEvent {
                                    event_type: "tool_update",
                                    payload: serde_json::to_value(&inner.items[pos]).unwrap_or(Value::Null),
                                });
                            }
                        }
                    }
                }
            }
        }
        "agent_settled" => {
            inner.stream.is_streaming = false;
            inner.stream.current_streaming_item_id = None;
            inner.stream.current_assistant_started_at = None;
            inner.stream.current_assistant_first_token_at = None;
            inner.stream.current_assistant_est_tokens = 0.0;
            inner.stream.current_turn_request_at = None;
            inner.stats.live_decode_tps = None;
            let aborted = ev.get("aborted").and_then(Value::as_bool).unwrap_or(false);
            let status = if aborted { "aborted" } else { "settled" };
            if let Some(run) = inner.active_run.as_mut() {
                if !run.settled && !run.settling {
                    run.settling = true;
                    *ctx.finalize_run = Some((
                        run.run_id.clone(),
                        run.git_before.clone(),
                        inner.cwd.clone(),
                        status.to_owned(),
                    ));
                }
            } else {
                inner.recompute_status();
            }
            *ctx.emit_summary = true;
        }
        _ => {}
    }
}
