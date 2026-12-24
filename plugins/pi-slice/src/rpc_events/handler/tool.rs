//! Tool execution start, update, and completion handlers.

use super::EventCtx;
use super::super::*;

pub(super) fn on_tool_start(inner: &mut SessionInner, ev: &Value, ctx: &mut EventCtx<'_>) {
    inner.stream.streaming_seq += 1;
    let tc_id = ev
        .get("toolCallId")
        .and_then(Value::as_str)
        .map_or_else(|| format!("tc-{}", inner.stream.streaming_seq), str::to_owned);
    let tc_name = ev.get("toolName").and_then(Value::as_str).unwrap_or("tool").to_owned();
    inner.stats.tool_count += 1;
    if let Some(run) = inner.active_run.as_mut() {
        run.tool_count += 1;
    }
    inner.track_touched_file(&tc_name, ev.get("args"), ctx.events);
    let now = now_ms();
    let item = ChatItem {
        id: format!("tool-{tc_id}"),
        kind: "tool".to_owned(),
        timestamp: now,
        origin: None,
        streaming: None,
        text: None,
        images: None,
        blocks: None,
        tool: Some(ToolItem {
            tool_call_id: tc_id,
            tool_name: tc_name,
            args: ev.get("args").cloned(),
            status: "running".to_owned(),
            output_text: String::new(),
            truncated: None,
            duration_ms: None,
            started_at: now,
            ended_at: None,
        }),
        model: None,
        thinking_level: None,
        stop_reason: None,
        usage: None,
        error_message: None,
        meta: None,
    };
    inner.upsert_item(item, ctx.events);
    *ctx.emit_summary = true;
}

pub(super) fn on_tool_update(inner: &mut SessionInner, ev: &Value, ctx: &mut EventCtx<'_>) {
    if let Some(tc_id) = ev.get("toolCallId").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        let id = format!("tool-{tc_id}");
        if let Some(&pos) = inner.item_by_id.get(&id) {
            if let Some(tool) = inner.items[pos].tool.as_mut() {
                let (txt, trunc) = truncate_text(&extract_result_text(ev.get("partialResult")), MAX_TOOL_OUTPUT_CHARS);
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

pub(super) fn on_tool_end(inner: &mut SessionInner, ev: &Value, ctx: &mut EventCtx<'_>) {
    let tc_id = ev.get("toolCallId").and_then(Value::as_str).unwrap_or("");
    let tc_name = ev.get("toolName").and_then(Value::as_str).unwrap_or("tool").to_owned();
    let is_err = ev.get("isError").and_then(Value::as_bool).unwrap_or(false);
    let dur = ev.get("durationMs").and_then(Value::as_f64).map(|n| n.round() as i64);
    if is_err {
        inner.stats.tool_errors += 1;
        if let Some(run) = inner.active_run.as_mut() {
            run.tool_errors += 1;
        }
    }
    let (txt, trunc) = truncate_text(&extract_result_text(ev.get("result")), MAX_TOOL_OUTPUT_CHARS);
    let id = format!("tool-{tc_id}");
    let now = now_ms();
    if let Some(&pos) = inner.item_by_id.get(&id) {
        if let Some(tool) = inner.items[pos].tool.as_mut() {
            tool.status = if is_err { "error" } else { "done" }.to_owned();
            tool.output_text = txt;
            tool.truncated = Some(trunc);
            tool.duration_ms = dur;
            tool.ended_at = Some(now);
            ctx.events.push(PendingEvent {
                event_type: "tool_update",
                payload: serde_json::to_value(&inner.items[pos]).unwrap_or(Value::Null),
            });
        }
    } else {
        let item = ChatItem {
            id,
            kind: "tool".to_owned(),
            timestamp: now,
            origin: None,
            streaming: None,
            text: None,
            images: None,
            blocks: None,
            tool: Some(ToolItem {
                tool_call_id: tc_id.to_owned(),
                tool_name: tc_name,
                args: None,
                status: if is_err { "error" } else { "done" }.to_owned(),
                output_text: txt,
                truncated: Some(trunc),
                duration_ms: dur,
                started_at: now,
                ended_at: Some(now),
            }),
            model: None,
            thinking_level: None,
            stop_reason: None,
            usage: None,
            error_message: None,
            meta: None,
        };
        inner.upsert_item(item, ctx.events);
    }
    inner.stream.current_turn_request_at = Some(now);
    *ctx.emit_summary = true;
}
