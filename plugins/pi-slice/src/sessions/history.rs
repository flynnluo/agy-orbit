//! Full historical session timeline loader from active v2 tree branch.

use super::discovery::{file_mtime_size, infer_session_id, read_active_branch};
use super::*;

pub struct LoadedHistoricalSession {
    pub meta: HistoricalSessionInfo,
    pub items: Vec<ChatItem>,
    pub stats: SessionStats,
    pub context_tokens: u64,
    pub total_items: usize,
    pub truncated: bool,
}

pub fn load_historical_session(file_path: &str, max_items: usize) -> Result<LoadedHistoricalSession, String> {
    let safe_path = assert_safe_session_path(file_path)?;
    let (mtime_ms, size) = file_mtime_size(Path::new(&safe_path)).ok_or("stat failed")?;
    let parsed = read_active_branch(&safe_path, mtime_ms, true)?;

    let mut session_id = parsed.session_id;
    let mut usage_totals = parsed.usage_totals;
    let mut session_name = None;
    let mut model = None;
    let mut thinking_level = None;
    let mut first_user = String::new();
    let mut context_tokens = 0u64;

    let mut items: Vec<ChatItem> = Vec::new();
    let mut tool_idx_by_id: HashMap<String, usize> = HashMap::new();
    let mut turn_count = 0u64;
    let mut tool_count = 0u64;
    let mut tool_errors = 0u64;
    let mut msg_count = 0u64;
    let mut seq = 0u64;

    for rec in &parsed.active_branch {
        let Some(obj) = rec.as_object() else {
            continue;
        };
        let entry_ts = parse_ts_ms(obj.get("timestamp"), parsed.session_timestamp);
        match obj.get("type").and_then(Value::as_str) {
            Some("session_info") => {
                session_name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            Some("model_change") => {
                if let (Some(p), Some(m)) = (
                    obj.get("provider").and_then(Value::as_str),
                    obj.get("modelId").and_then(Value::as_str),
                ) {
                    model = Some(format!("{p}/{m}"));
                }
            }
            Some("thinking_level_change") => {
                if let Some(lvl) = obj.get("thinkingLevel").and_then(Value::as_str) {
                    thinking_level = Some(lvl.to_owned());
                }
            }
            Some("compaction") => {
                add_usage_to_totals(&mut usage_totals, obj.get("usage"));
                context_tokens = obj
                    .get("estimatedTokensAfter")
                    .and_then(Value::as_f64)
                    .filter(|n| *n >= 0.0)
                    .map_or(0, |n| n.round() as u64);
                seq += 1;
                items.push(ChatItem {
                    id: obj.get("id").and_then(Value::as_str).map_or_else(|| format!("cmp-{seq}"), str::to_owned),
                    kind: "compaction".to_owned(),
                    timestamp: entry_ts,
                    origin: None,
                    streaming: None,
                    text: obj.get("summary").and_then(Value::as_str).map(str::to_owned),
                    images: None,
                    blocks: None,
                    tool: None,
                    model: None,
                    thinking_level: None,
                    stop_reason: None,
                    usage: None,
                    error_message: None,
                    meta: Some(serde_json::json!({
                        "tokensBefore": obj.get("tokensBefore"),
                        "estimatedTokensAfter": obj.get("estimatedTokensAfter")
                    })),
                });
            }
            Some("branch_summary") => {
                add_usage_to_totals(&mut usage_totals, obj.get("usage"));
                seq += 1;
                items.push(ChatItem {
                    id: obj.get("id").and_then(Value::as_str).map_or_else(|| format!("bs-{seq}"), str::to_owned),
                    kind: "notice".to_owned(),
                    timestamp: entry_ts,
                    origin: None,
                    streaming: None,
                    text: Some(obj.get("summary").and_then(Value::as_str).unwrap_or("Branch summary").to_owned()),
                    images: None,
                    blocks: None,
                    tool: None,
                    model: None,
                    thinking_level: None,
                    stop_reason: None,
                    usage: None,
                    error_message: None,
                    meta: Some(serde_json::json!({"kind": "branch_summary"})),
                });
            }
            Some("custom_message") => {
                if obj.get("display").and_then(Value::as_bool) == Some(false) {
                    continue;
                }
                seq += 1;
                items.push(ChatItem {
                    id: obj.get("id").and_then(Value::as_str).map_or_else(|| format!("cm-{seq}"), str::to_owned),
                    kind: "notice".to_owned(),
                    timestamp: entry_ts,
                    origin: None,
                    streaming: None,
                    text: Some(extract_text_from_content(obj.get("content"))),
                    images: None,
                    blocks: None,
                    tool: None,
                    model: None,
                    thinking_level: None,
                    stop_reason: None,
                    usage: None,
                    error_message: None,
                    meta: Some(serde_json::json!({"customType": obj.get("customType")})),
                });
            }
            Some("message") => {
                let Some(msg) = obj.get("message").and_then(Value::as_object) else {
                    continue;
                };
                let msg_ts = parse_ts_ms(msg.get("timestamp"), entry_ts);
                match msg.get("role").and_then(Value::as_str) {
                    Some("user") => {
                        let text = extract_text_from_content(msg.get("content"));
                        if first_user.is_empty() && !text.trim().is_empty() {
                            first_user = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
                        }
                        msg_count += 1;
                        seq += 1;
                        items.push(ChatItem {
                            id: obj.get("id").and_then(Value::as_str).map_or_else(|| format!("u-{seq}"), str::to_owned),
                            kind: "user".to_owned(),
                            timestamp: msg_ts,
                            origin: Some(MessageOrigin::System),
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
                        });
                    }
                    Some("assistant") => {
                        msg_count += 1;
                        turn_count += 1;
                        add_usage_to_totals(&mut usage_totals, msg.get("usage"));
                        let mctx = extract_context_tokens(msg.get("usage"));
                        if mctx > 0 {
                            context_tokens = mctx;
                        }
                        if let (Some(p), Some(m)) = (
                            msg.get("provider").and_then(Value::as_str),
                            msg.get("model").and_then(Value::as_str),
                        ) {
                            model = Some(format!("{p}/{m}"));
                        }
                        if let Some(lvl) = msg.get("thinkingLevel").and_then(Value::as_str) {
                            thinking_level = Some(lvl.to_owned());
                        }
                        let mut blocks = Vec::new();
                        let mut created_tool_ids = Vec::new();
                        if let Some(content) = msg.get("content").and_then(Value::as_array) {
                            for (idx, raw_bl) in content.iter().enumerate() {
                                let Some(b) = raw_bl.as_object() else {
                                    continue;
                                };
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
                                        let tc_id = b.get("id").and_then(Value::as_str).map_or_else(|| format!("tc-{seq}-{idx}"), str::to_owned);
                                        let tc_name = b.get("name").and_then(Value::as_str).unwrap_or("tool").to_owned();
                                        let args = b.get("arguments").cloned();
                                        blocks.push(AssistantBlock {
                                            block_type: "toolCall".to_owned(),
                                            content_index: idx as i64,
                                            text: None,
                                            thinking: None,
                                            tool_call_id: Some(tc_id.clone()),
                                            tool_name: Some(tc_name.clone()),
                                            args_text: None,
                                            args: args.clone(),
                                        });
                                        created_tool_ids.push(tc_id.clone());
                                        tool_count += 1;
                                        let titem = ChatItem {
                                            id: format!("tool-{tc_id}"),
                                            kind: "tool".to_owned(),
                                            timestamp: msg_ts,
                                            origin: None,
                                            streaming: None,
                                            text: None,
                                            images: None,
                                            blocks: None,
                                            tool: Some(ToolItem {
                                                tool_call_id: tc_id.clone(),
                                                tool_name: tc_name,
                                                args,
                                                status: "done".to_owned(),
                                                output_text: String::new(),
                                                truncated: None,
                                                duration_ms: None,
                                                started_at: msg_ts,
                                                ended_at: None,
                                            }),
                                            model: None,
                                            thinking_level: None,
                                            stop_reason: None,
                                            usage: None,
                                            error_message: None,
                                            meta: None,
                                        };
                                        tool_idx_by_id.insert(tc_id, items.len());
                                        items.push(titem);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        seq += 1;
                        let assistant_item = ChatItem {
                            id: obj.get("id").and_then(Value::as_str).map_or_else(|| format!("a-{seq}"), str::to_owned),
                            kind: "assistant".to_owned(),
                            timestamp: msg_ts,
                            origin: None,
                            streaming: None,
                            text: None,
                            images: None,
                            blocks: Some(blocks),
                            tool: None,
                            model: model.clone(),
                            thinking_level: thinking_level.clone(),
                            stop_reason: msg.get("stopReason").and_then(Value::as_str).map(str::to_owned),
                            usage: None,
                            error_message: msg.get("errorMessage").and_then(Value::as_str).map(str::to_owned),
                            meta: None,
                        };
                        if let Some(first_pos) = created_tool_ids.iter().filter_map(|id| tool_idx_by_id.get(id).copied()).min() {
                            items.insert(first_pos, assistant_item);
                            for v in tool_idx_by_id.values_mut() {
                                if *v >= first_pos {
                                    *v += 1;
                                }
                            }
                        } else {
                            items.push(assistant_item);
                        }
                    }
                    Some("toolResult") => {
                        seq += 1;
                        let tc_id = msg.get("toolCallId").and_then(Value::as_str).map_or_else(|| format!("tr-{seq}"), str::to_owned);
                        let tc_name = msg.get("toolName").and_then(Value::as_str).unwrap_or("tool").to_owned();
                        let is_err = msg.get("isError").and_then(Value::as_bool).unwrap_or(false);
                        if is_err {
                            tool_errors += 1;
                        }
                        let (out_txt, truncated) = truncate_text(&extract_text_from_content(msg.get("content")), MAX_TOOL_OUTPUT_CHARS);
                        if let Some(&pos) = tool_idx_by_id.get(&tc_id) {
                            if let Some(tool) = items[pos].tool.as_mut() {
                                tool.status = if is_err { "error" } else { "done" }.to_owned();
                                tool.output_text = out_txt;
                                tool.truncated = Some(truncated);
                                tool.ended_at = Some(msg_ts);
                            }
                        } else {
                            tool_count += 1;
                            let pos = items.len();
                            items.push(ChatItem {
                                id: format!("tool-{tc_id}"),
                                kind: "tool".to_owned(),
                                timestamp: msg_ts,
                                origin: None,
                                streaming: None,
                                text: None,
                                images: None,
                                blocks: None,
                                tool: Some(ToolItem {
                                    tool_call_id: tc_id.clone(),
                                    tool_name: tc_name,
                                    args: None,
                                    status: if is_err { "error" } else { "done" }.to_owned(),
                                    output_text: out_txt,
                                    truncated: Some(truncated),
                                    duration_ms: None,
                                    started_at: msg_ts,
                                    ended_at: Some(msg_ts),
                                }),
                                model: None,
                                thinking_level: None,
                                stop_reason: None,
                                usage: None,
                                error_message: None,
                                meta: None,
                            });
                            tool_idx_by_id.insert(tc_id, pos);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    if session_id.is_empty() {
        session_id = infer_session_id(&safe_path);
    }
    let total_items = items.len();
    let truncated = total_items > max_items;
    let sliced = if truncated {
        items.split_off(total_items - max_items)
    } else {
        items
    };
    let title = session_name
        .clone()
        .or_else(|| (!first_user.is_empty()).then_some(first_user))
        .unwrap_or_else(|| session_id.chars().take(16).collect());

    Ok(LoadedHistoricalSession {
        meta: HistoricalSessionInfo {
            file_path: safe_path,
            session_id,
            cwd: parsed.cwd,
            timestamp: parsed.session_timestamp,
            mtime_ms,
            size,
            session_name,
            title,
            model,
            thinking_level,
            message_count: msg_count,
            active_session_key: None,
        },
        items: sliced,
        stats: SessionStats {
            input: usage_totals.input,
            output: usage_totals.output,
            cache_read: usage_totals.cache_read,
            cache_write: usage_totals.cache_write,
            total_tokens: usage_totals.total_tokens,
            cost_total: usage_totals.cost_total,
            turn_count,
            tool_count,
            tool_errors,
            ..Default::default()
        },
        context_tokens,
        total_items,
        truncated,
    })
}

