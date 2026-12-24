//! Assistant/user message streaming and completion handlers.

use super::{ensure_block, EventCtx};
use super::super::*;

pub(super) fn on_message_start(inner: &mut SessionInner, ev: &Value, ctx: &mut EventCtx<'_>) {
    let Some(msg) = ev.get("message").and_then(Value::as_object) else {
        return;
    };
    if msg.get("role").and_then(Value::as_str) != Some("assistant") {
        return;
    }
    let ts = msg
        .get("timestamp")
        .and_then(Value::as_f64)
        .map_or_else(now_ms, |v| v.round() as i64);
    inner.stream.streaming_seq += 1;
    let id = format!("live-a-{}", inner.stream.streaming_seq);
    inner.stream.current_streaming_item_id = Some(id.clone());
    inner.stream.current_assistant_started_at = Some(now_ms());
    inner.stream.current_assistant_first_token_at = None;
    inner.stream.current_assistant_est_tokens = 0.0;
    inner.stream.last_live_tps_emit_at = 0;
    let model_name = match (
        msg.get("provider").and_then(Value::as_str),
        msg.get("model").and_then(Value::as_str),
    ) {
        (Some(p), Some(m)) => Some(format!("{p}/{m}")),
        _ => inner.model.clone(),
    };
    let item = ChatItem {
        id,
        kind: "assistant".to_owned(),
        timestamp: ts,
        origin: None,
        streaming: Some(true),
        text: Some(String::new()),
        images: None,
        blocks: Some(Vec::new()),
        tool: None,
        model: model_name,
        thinking_level: msg
            .get("thinkingLevel")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| inner.thinking_level.clone()),
        stop_reason: None,
        usage: None,
        error_message: None,
        meta: None,
    };
    inner.upsert_item(item, ctx.events);
}

pub(super) fn on_message_update(inner: &mut SessionInner, ev: &Value, ctx: &mut EventCtx<'_>) {
    if let Some(usage) = ev.get("usage") {
        let ctx = extract_context_tokens(Some(usage));
        if ctx > 0 {
            inner.context_tokens = ctx;
        }
    }
    let Some(sub) = ev.get("assistantMessageEvent").and_then(Value::as_object) else {
        return;
    };
    let item_idx = inner.ensure_streaming_assistant_idx(ctx.events);
    let idx = sub.get("contentIndex").and_then(Value::as_i64).unwrap_or(0);
    let sub_type = sub.get("type").and_then(Value::as_str).unwrap_or("");
    if inner.stream.current_assistant_started_at.is_none() {
        inner.stream.current_assistant_started_at = Some(now_ms());
    }

    if matches!(sub_type, "text_delta" | "thinking_delta" | "toolcall_delta") {
        if let Some(delta) = sub.get("delta").and_then(Value::as_str) {
            if !delta.is_empty() {
                let now = now_ms();
                let ft = *inner.stream.current_assistant_first_token_at.get_or_insert(now);
                inner.stream.current_assistant_est_tokens += estimate_delta_tokens(delta);
                let elapsed = now - ft;
                if elapsed >= 250
                    && inner.stream.current_assistant_est_tokens >= 2.0
                    && now - inner.stream.last_live_tps_emit_at >= 500
                {
                    inner.stats.live_decode_tps = Some(round_1(
                        inner.stream.current_assistant_est_tokens / (elapsed as f64 / 1000.0),
                    ));
                    inner.stream.last_live_tps_emit_at = now;
                    *ctx.emit_summary = true;
                }
            }
        }
    }

    let item_id = inner.items[item_idx].id.clone();
    let blocks = inner.items[item_idx].blocks.get_or_insert_with(Vec::new);
    match sub_type {
        "text_start" => {
            let bp = ensure_block(blocks, idx, "text");
            if blocks[bp].text.is_none() {
                blocks[bp].text = Some(String::new());
            }
            ctx.events.push(PendingEvent {
                event_type: "item_delta",
                payload: json!({ "itemId": item_id, "contentIndex": idx, "kind": "text_start" }),
            });
        }
        "text_delta" => {
            if let Some(delta) = sub.get("delta").and_then(Value::as_str) {
                let bp = ensure_block(blocks, idx, "text");
                blocks[bp].text.get_or_insert_with(String::new).push_str(delta);
                ctx.events.push(PendingEvent {
                    event_type: "item_delta",
                    payload: json!({ "itemId": item_id, "contentIndex": idx, "kind": "text_delta", "delta": delta }),
                });
            }
        }
        "text_end" => {
            if let Some(content) = sub.get("content").and_then(Value::as_str) {
                let bp = ensure_block(blocks, idx, "text");
                blocks[bp].text = Some(content.to_owned());
                ctx.events.push(PendingEvent {
                    event_type: "item_delta",
                    payload: json!({ "itemId": item_id, "contentIndex": idx, "kind": "text_end", "content": content }),
                });
            }
        }
        "thinking_start" => {
            let bp = ensure_block(blocks, idx, "thinking");
            if blocks[bp].thinking.is_none() {
                blocks[bp].thinking = Some(String::new());
            }
            ctx.events.push(PendingEvent {
                event_type: "item_delta",
                payload: json!({ "itemId": item_id, "contentIndex": idx, "kind": "thinking_start" }),
            });
        }
        "thinking_delta" => {
            if let Some(delta) = sub.get("delta").and_then(Value::as_str) {
                let bp = ensure_block(blocks, idx, "thinking");
                blocks[bp].thinking.get_or_insert_with(String::new).push_str(delta);
                ctx.events.push(PendingEvent {
                    event_type: "item_delta",
                    payload: json!({ "itemId": item_id, "contentIndex": idx, "kind": "thinking_delta", "delta": delta }),
                });
            }
        }
        "thinking_end" => {
            if let Some(content) = sub.get("content").and_then(Value::as_str) {
                let bp = ensure_block(blocks, idx, "thinking");
                blocks[bp].thinking = Some(content.to_owned());
                ctx.events.push(PendingEvent {
                    event_type: "item_delta",
                    payload: json!({ "itemId": item_id, "contentIndex": idx, "kind": "thinking_end", "content": content }),
                });
            }
        }
        "toolcall_start" => {
            let bp = ensure_block(blocks, idx, "toolCall");
            blocks[bp].tool_call_id = sub.get("id").and_then(Value::as_str).map(str::to_owned);
            blocks[bp].tool_name = Some(sub.get("toolName").and_then(Value::as_str).unwrap_or("tool").to_owned());
            blocks[bp].args_text = Some(String::new());
        }
        "toolcall_delta" => {
            if let Some(delta) = sub.get("delta").and_then(Value::as_str) {
                let bp = ensure_block(blocks, idx, "toolCall");
                blocks[bp].args_text.get_or_insert_with(String::new).push_str(delta);
            }
        }
        "toolcall_end" => {
            if let Some(tc) = sub.get("toolCall").and_then(Value::as_object) {
                let bp = ensure_block(blocks, idx, "toolCall");
                if let Some(id) = tc.get("id").and_then(Value::as_str) {
                    blocks[bp].tool_call_id = Some(id.to_owned());
                }
                if let Some(n) = tc.get("name").and_then(Value::as_str) {
                    blocks[bp].tool_name = Some(n.to_owned());
                }
                blocks[bp].args = tc.get("arguments").cloned();
            }
        }
        _ => {}
    }
}

pub(super) fn on_message_end(inner: &mut SessionInner, ev: &Value, ctx: &mut EventCtx<'_>) {
    let Some(msg) = ev.get("message").and_then(Value::as_object) else {
        return;
    };
    let role = msg.get("role").and_then(Value::as_str).unwrap_or("");
    let ts = msg.get("timestamp").and_then(Value::as_f64).map_or_else(now_ms, |v| v.round() as i64);

    if role == "user" {
        let text = extract_text_from_content(msg.get("content"));
        let mut imgs = Vec::new();
        if let Some(arr) = msg.get("content").and_then(Value::as_array) {
            for raw_bl in arr {
                let Some(b) = raw_bl.as_object() else { continue };
                if b.get("type").and_then(Value::as_str) == Some("image") {
                    let data = b.get("data").and_then(Value::as_str).unwrap_or("");
                    let mime = b.get("mimeType").and_then(Value::as_str).unwrap_or("");
                    if mime.starts_with("image/") && data.len() <= MAX_IMAGE_BASE64_BYTES && imgs.len() < MAX_IMAGE_ATTACHMENTS {
                        imgs.push(ImageAttachment {
                            data: data.to_owned(),
                            mime_type: mime.to_owned(),
                        });
                    }
                }
            }
        }
        let origin = inner.consume_user_origin(&text);
        if inner.title_fallback.is_empty() && !text.trim().is_empty() {
            let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            inner.title_fallback = clean.chars().take(120).collect();
        }
        inner.message_count += 1;
        inner.stream.streaming_seq += 1;
        let item = ChatItem {
            id: format!("u-{}", inner.stream.streaming_seq),
            kind: "user".to_owned(),
            timestamp: ts,
            origin: Some(origin),
            streaming: None,
            text: Some(text),
            images: (!imgs.is_empty()).then_some(imgs),
            blocks: None,
            tool: None,
            model: None,
            thinking_level: None,
            stop_reason: None,
            usage: None,
            error_message: None,
            meta: None,
        };
        inner.upsert_item(item, ctx.events);
        *ctx.emit_summary = true;
    } else if role == "assistant" {
        inner.message_count += 1;
        let mut u = UsageTotals::default();
        add_usage_to_totals(&mut u, msg.get("usage"));
        inner.stats.input += u.input;
        inner.stats.output += u.output;
        inner.stats.cache_read += u.cache_read;
        inner.stats.cache_write += u.cache_write;
        inner.stats.total_tokens += u.total_tokens;
        inner.stats.cost_total += u.cost_total;

        let ctx_tokens = extract_context_tokens(msg.get("usage"));
        if ctx_tokens > 0 {
            inner.context_tokens = ctx_tokens;
        }
        let item_id = inner.stream.current_streaming_item_id.take().unwrap_or_else(|| {
            inner.stream.streaming_seq += 1;
            format!("a-{}", inner.stream.streaming_seq)
        });

        let mut blocks = Vec::new();
        let mut text_parts = Vec::new();
        if let Some(content) = msg.get("content").and_then(Value::as_array) {
            for (idx, raw_bl) in content.iter().enumerate() {
                let Some(b) = raw_bl.as_object() else { continue };
                match b.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(t) = b.get("text").and_then(Value::as_str) {
                            blocks.push(AssistantBlock {
                                block_type: "text".to_owned(),
                                content_index: idx as i64,
                                text: Some(t.to_owned()),
                                thinking: None,
                                tool_call_id: None,
                                tool_name: None,
                                args_text: None,
                                args: None,
                            });
                            if !t.trim().is_empty() {
                                text_parts.push(t.to_owned());
                            }
                        }
                    }
                    Some("thinking") => {
                        if let Some(th) = b.get("thinking").and_then(Value::as_str) {
                            blocks.push(AssistantBlock {
                                block_type: "thinking".to_owned(),
                                content_index: idx as i64,
                                text: None,
                                thinking: Some(th.to_owned()),
                                tool_call_id: None,
                                tool_name: None,
                                args_text: None,
                                args: None,
                            });
                        }
                    }
                    Some("toolCall") => {
                        blocks.push(AssistantBlock {
                            block_type: "toolCall".to_owned(),
                            content_index: idx as i64,
                            text: None,
                            thinking: None,
                            tool_call_id: b.get("id").and_then(Value::as_str).map(str::to_owned),
                            tool_name: Some(b.get("name").and_then(Value::as_str).unwrap_or("tool").to_owned()),
                            args_text: None,
                            args: b.get("arguments").cloned(),
                        });
                    }
                    _ => {}
                }
            }
        }

        let model_name = match (
            msg.get("provider").and_then(Value::as_str),
            msg.get("model").and_then(Value::as_str),
        ) {
            (Some(p), Some(m)) => Some(format!("{p}/{m}")),
            _ => inner.model.clone(),
        };

        let ended_at = now_ms();
        let started_at = inner.stream.current_assistant_started_at.take();
        let first_token_at = inner.stream.current_assistant_first_token_at.take();
        let est_tokens = inner.stream.current_assistant_est_tokens;
        let request_at = inner.stream.current_turn_request_at.take();
        inner.stream.current_assistant_est_tokens = 0.0;
        inner.stats.live_decode_tps = None;

        if u.output > 0.0 {
            if let Some(st_at) = started_at {
                let speed = compute_turn_speed(u.output, est_tokens, st_at, first_token_at, request_at, ended_at);
                inner.stats.last_output_tokens = Some(u.output);
                inner.stats.last_decode_ms = Some(speed.decode_ms);
                inner.stats.last_e2e_ms = Some(speed.e2e_ms);
                inner.stats.last_decode_tps = Some(speed.decode_tps);
                inner.stats.last_e2e_tps = Some(speed.e2e_tps);
                inner.stream.total_decode_output_tokens += u.output;
                inner.stream.total_decode_ms += speed.decode_ms;
                if inner.stream.total_decode_ms > 0 {
                    inner.stats.avg_decode_tps = Some(round_1(
                        inner.stream.total_decode_output_tokens / (inner.stream.total_decode_ms as f64 / 1000.0),
                    ));
                }
                if let Some(ttft) = speed.ttft_ms {
                    inner.stats.last_ttft_ms = Some(ttft);
                }
                if let Some(run) = inner.active_run.as_mut() {
                    run.output_tokens += u.output;
                    run.decode_ms += speed.decode_ms;
                    run.e2e_ms += speed.e2e_ms;
                    if run.first_ttft_ms.is_none() {
                        run.first_ttft_ms = speed.ttft_ms;
                    }
                }
            }
        }

        let err_msg = msg
            .get("errorMessage")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if let Some(em) = &err_msg {
            if inner.active_run.is_some() {
                inner.last_error = Some(em.clone());
            }
        }

        if let Some(run) = inner.active_run.as_mut() {
            if !text_parts.is_empty() {
                let joined = text_parts.join("\n").trim().to_owned();
                if !run.assistant_texts.contains_key(&item_id) {
                    run.assistant_order.push(item_id.clone());
                }
                run.assistant_texts.insert(item_id.clone(), joined);
            }
        }

        let item = ChatItem {
            id: item_id,
            kind: "assistant".to_owned(),
            timestamp: ts,
            origin: None,
            streaming: Some(false),
            text: None,
            images: None,
            blocks: Some(blocks),
            tool: None,
            model: model_name,
            thinking_level: msg
                .get("thinkingLevel")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| inner.thinking_level.clone()),
            stop_reason: msg.get("stopReason").and_then(Value::as_str).map(str::to_owned),
            usage: Some(u),
            error_message: err_msg,
            meta: None,
        };
        inner.upsert_item(item, ctx.events);
        *ctx.emit_summary = true;
    }
}
