//! Stream event state transitions for `pi --mode rpc`.

use super::*;


pub struct EventOutcome {
    pub events: Vec<PendingEvent>,
    pub emit_summary: bool,
    pub finalize_run: Option<(String, Option<GitSnapshot>, String, String)>,
    pub refresh_stats: bool,
}

fn ensure_block(blocks: &mut Vec<AssistantBlock>, idx: i64, kind: &str) -> usize {
    if let Some(pos) = blocks.iter().position(|b| b.content_index == idx) {
        return pos;
    }
    blocks.push(AssistantBlock {
        block_type: kind.to_owned(),
        content_index: idx,
        text: (kind == "text").then(String::new),
        thinking: (kind == "thinking").then(String::new),
        tool_call_id: None,
        tool_name: None,
        args_text: None,
        args: None,
    });
    blocks.sort_by_key(|b| b.content_index);
    blocks.iter().position(|b| b.content_index == idx).unwrap()
}

pub fn handle_session_event(inner: &mut SessionInner, ev: &Value) -> EventOutcome {
    let mut events = Vec::new();
    let mut emit_summary = false;
    let mut finalize_run = None;
    let mut refresh_stats = false;

    let ev_type = ev.get("type").and_then(Value::as_str).unwrap_or("");
    inner.touch();

    match ev_type {
        "agent_start" => {
            inner.stream.is_streaming = true;
            inner.recompute_status();
            emit_summary = true;
        }
        "turn_start" => {
            inner.stats.turn_count += 1;
            inner.stream.is_streaming = true;
            if inner.stream.current_turn_request_at.is_none() {
                inner.stream.current_turn_request_at = Some(now_ms());
            }
            inner.recompute_status();
            emit_summary = true;
        }
        "message_start" => {
            let Some(msg) = ev.get("message").and_then(Value::as_object) else {
                return EventOutcome { events, emit_summary, finalize_run, refresh_stats };
            };
            if msg.get("role").and_then(Value::as_str) != Some("assistant") {
                return EventOutcome { events, emit_summary, finalize_run, refresh_stats };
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
            inner.upsert_item(item, &mut events);
        }
        "message_update" => {
            if let Some(usage) = ev.get("usage") {
                let ctx = extract_context_tokens(Some(usage));
                if ctx > 0 {
                    inner.context_tokens = ctx;
                }
            }
            let Some(sub) = ev.get("assistantMessageEvent").and_then(Value::as_object) else {
                return EventOutcome { events, emit_summary, finalize_run, refresh_stats };
            };
            let item_idx = inner.ensure_streaming_assistant_idx(&mut events);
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
                            emit_summary = true;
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
                    events.push(PendingEvent {
                        event_type: "item_delta",
                        payload: json!({ "itemId": item_id, "contentIndex": idx, "kind": "text_start" }),
                    });
                }
                "text_delta" => {
                    if let Some(delta) = sub.get("delta").and_then(Value::as_str) {
                        let bp = ensure_block(blocks, idx, "text");
                        blocks[bp].text.get_or_insert_with(String::new).push_str(delta);
                        events.push(PendingEvent {
                            event_type: "item_delta",
                            payload: json!({ "itemId": item_id, "contentIndex": idx, "kind": "text_delta", "delta": delta }),
                        });
                    }
                }
                "text_end" => {
                    if let Some(content) = sub.get("content").and_then(Value::as_str) {
                        let bp = ensure_block(blocks, idx, "text");
                        blocks[bp].text = Some(content.to_owned());
                        events.push(PendingEvent {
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
                    events.push(PendingEvent {
                        event_type: "item_delta",
                        payload: json!({ "itemId": item_id, "contentIndex": idx, "kind": "thinking_start" }),
                    });
                }
                "thinking_delta" => {
                    if let Some(delta) = sub.get("delta").and_then(Value::as_str) {
                        let bp = ensure_block(blocks, idx, "thinking");
                        blocks[bp].thinking.get_or_insert_with(String::new).push_str(delta);
                        events.push(PendingEvent {
                            event_type: "item_delta",
                            payload: json!({ "itemId": item_id, "contentIndex": idx, "kind": "thinking_delta", "delta": delta }),
                        });
                    }
                }
                "thinking_end" => {
                    if let Some(content) = sub.get("content").and_then(Value::as_str) {
                        let bp = ensure_block(blocks, idx, "thinking");
                        blocks[bp].thinking = Some(content.to_owned());
                        events.push(PendingEvent {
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
        "message_end" => {
            let Some(msg) = ev.get("message").and_then(Value::as_object) else {
                return EventOutcome { events, emit_summary, finalize_run, refresh_stats };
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
                inner.upsert_item(item, &mut events);
                emit_summary = true;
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

                let ctx = extract_context_tokens(msg.get("usage"));
                if ctx > 0 {
                    inner.context_tokens = ctx;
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
                inner.upsert_item(item, &mut events);
                emit_summary = true;
            }
        }
        "tool_execution_start" => {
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
            inner.track_touched_file(&tc_name, ev.get("args"), &mut events);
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
            inner.upsert_item(item, &mut events);
            emit_summary = true;
        }
        "tool_execution_update" => {
            if let Some(tc_id) = ev.get("toolCallId").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                let id = format!("tool-{tc_id}");
                if let Some(&pos) = inner.item_by_id.get(&id) {
                    if let Some(tool) = inner.items[pos].tool.as_mut() {
                        let (txt, trunc) = truncate_text(&extract_result_text(ev.get("partialResult")), MAX_TOOL_OUTPUT_CHARS);
                        tool.output_text = txt;
                        tool.truncated = Some(trunc);
                        events.push(PendingEvent {
                            event_type: "tool_update",
                            payload: serde_json::to_value(&inner.items[pos]).unwrap_or(Value::Null),
                        });
                    }
                }
            }
        }
        "tool_execution_end" => {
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
                    events.push(PendingEvent {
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
                inner.upsert_item(item, &mut events);
            }
            inner.stream.current_turn_request_at = Some(now);
            emit_summary = true;
        }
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
            events.push(PendingEvent {
                event_type: "queue_update",
                payload: serde_json::to_value(&inner.queue).unwrap_or(Value::Null),
            });
            emit_summary = true;
        }
        "thinking_level_changed" => {
            if let Some(lvl) = ev.get("level").and_then(Value::as_str) {
                inner.thinking_level = Some(lvl.to_owned());
                emit_summary = true;
            }
        }
        "session_info_changed" => {
            inner.session_name = ev
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            emit_summary = true;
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
                &mut events,
            );
            emit_summary = true;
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
                &mut events,
            );
            refresh_stats = needs_refresh && !aborted && err.is_none();
            emit_summary = true;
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
                &mut events,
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
                        &mut events,
                    );
                }
            }
            emit_summary = true;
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
                &mut events,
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
                                events.push(PendingEvent {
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
                    finalize_run = Some((
                        run.run_id.clone(),
                        run.git_before.clone(),
                        inner.cwd.clone(),
                        status.to_owned(),
                    ));
                }
            } else {
                inner.recompute_status();
            }
            emit_summary = true;
        }
        _ => {}
    }

    EventOutcome {
        events,
        emit_summary,
        finalize_run,
        refresh_stats,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{SessionMode, SessionSource};

    fn make_inner() -> SessionInner {
        SessionInner::new(
            "k1".to_owned(),
            "s1".to_owned(),
            None,
            "/tmp".to_owned(),
            Some(SessionMode::Readonly),
            Vec::new(),
            SessionSource::Agent,
        )
    }

    #[test]
    fn handles_message_lifecycle_and_tool_events() {
        let mut inner = make_inner();
        let out_start = handle_session_event(
            &mut inner,
            &json!({ "type": "agent_start" }),
        );
        assert!(out_start.events.iter().any(|e| e.event_type == "session_updated") || inner.is_busy());

        let _ = handle_session_event(
            &mut inner,
            &json!({
                "type": "message_start",
                "message": { "role": "assistant", "content": [] }
            }),
        );
        let _ = handle_session_event(
            &mut inner,
            &json!({
                "type": "message_update",
                "assistantMessageEvent": { "type": "text_delta", "contentIndex": 0, "delta": "hello " }
            }),
        );
        let _ = handle_session_event(
            &mut inner,
            &json!({
                "type": "message_update",
                "assistantMessageEvent": { "type": "text_delta", "contentIndex": 0, "delta": "world" }
            }),
        );
        let last = inner.items.iter().rev().find(|it| it.kind == "assistant").unwrap();
        let txt = last.blocks.as_ref().unwrap()[0].text.as_deref().unwrap();
        assert_eq!(txt, "hello world");

        let _ = handle_session_event(
            &mut inner,
            &json!({
                "type": "tool_execution_start",
                "toolCallId": "tc1",
                "toolName": "read",
                "args": { "path": "/tmp/demo.rs" }
            }),
        );
        assert!(inner.items.iter().any(|it| it.tool.as_ref().is_some_and(|t| t.tool_call_id == "tc1")));
    }
}
