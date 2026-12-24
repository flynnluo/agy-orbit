//! Handlers for `pi --mode rpc` stream events and `extension_ui_request` dialogs.

use crate::git::GitSnapshot;
use crate::protocol::{MAX_IMAGE_ATTACHMENTS, MAX_IMAGE_BASE64_BYTES, MAX_ITEMS_IN_MEMORY};
use crate::shared::{
    add_usage_to_totals, compute_turn_speed, estimate_delta_tokens, extract_context_tokens,
    extract_result_text, extract_text_from_content, gen_id, now_ms, round_1, strip_ansi,
    truncate_text, MAX_TOOL_OUTPUT_CHARS,
};
use crate::types::{
    AssistantBlock, ChatItem, GitSummary, ImageAttachment, InterventionRecord, MessageOrigin,
    ModelInfo, NotificationEntry, PendingUiDialog, QueueState, RunResult, SessionMode, SessionSource,
    SessionStats, SessionStatus, ThinkingLevel, ToolItem, TouchedFile, UsageTotals, WidgetEntry,
    THINKING_LEVELS,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};

#[derive(Debug, Clone)]
pub struct PendingEvent {
    pub event_type: &'static str,
    pub payload: Value,
}

#[derive(Debug, Clone)]
pub struct RunState {
    pub run_id: String,
    pub origin: MessageOrigin,
    pub started_at: i64,
    pub prompt_preview: String,
    pub interventions: Vec<InterventionRecord>,
    pub auto_cancelled_dialogs: u64,
    pub touched_files: BTreeMap<String, TouchedFile>,
    pub git_before: Option<GitSnapshot>,
    pub git_summary: Option<GitSummary>,
    pub assistant_texts: HashMap<String, String>,
    pub assistant_order: Vec<String>,
    pub output_tokens: f64,
    pub decode_ms: i64,
    pub e2e_ms: i64,
    pub first_ttft_ms: Option<i64>,
    pub tool_count: u64,
    pub tool_errors: u64,
    pub usage_start: UsageTotals,
    pub settling: bool,
    pub settled: bool,
    pub result: Option<RunResult>,
}

#[derive(Debug, Default)]
pub struct StreamTimingState {
    pub current_streaming_item_id: Option<String>,
    pub current_assistant_started_at: Option<i64>,
    pub current_assistant_first_token_at: Option<i64>,
    pub current_assistant_est_tokens: f64,
    pub current_turn_request_at: Option<i64>,
    pub total_decode_output_tokens: f64,
    pub total_decode_ms: i64,
    pub last_live_tps_emit_at: i64,
    pub streaming_seq: u64,
    pub is_streaming: bool,
    pub is_compacting: bool,
    pub active_bash_cmd_id: Option<String>,
    pub active_bash_item_id: Option<String>,
    pub active_bash_raw_output: String,
}

pub struct SessionInner {
    pub session_key: String,
    pub session_id: String,
    pub session_file: Option<String>,
    pub session_name: Option<String>,
    pub cwd: String,
    pub mode: Option<SessionMode>,
    pub model: Option<String>,
    pub thinking_level: Option<String>,
    pub status: SessionStatus,
    pub source: SessionSource,
    pub created_at: i64,
    pub last_activity_at: i64,
    pub last_error: Option<String>,
    pub startup_warnings: Vec<String>,
    pub closing: bool,

    pub items: Vec<ChatItem>,
    pub item_by_id: HashMap<String, usize>,
    pub pending_user_origins: VecDeque<(MessageOrigin, String)>,
    pub message_count: u64,
    pub title_fallback: String,
    pub stats: SessionStats,
    pub queue: QueueState,
    pub available_models: Vec<ModelInfo>,
    pub available_thinking_levels: Vec<ThinkingLevel>,

    pub active_run: Option<RunState>,
    pub last_run: Option<RunState>,
    pub runs_by_id: HashMap<String, RunState>,
    pub run_order: VecDeque<String>,
    pub last_run_interventions: Vec<InterventionRecord>,
    pub touched_files: BTreeMap<String, TouchedFile>,
    pub context_tokens: u64,
    pub context_window_override: Option<u64>,
    pub dropped_items_count: u64,
    pub is_bash_running: bool,
    pub status_git_cache: Option<(String, i64, Option<GitSummary>)>,

    pub pending_dialogs: BTreeMap<String, PendingUiDialog>,
    pub notifications: VecDeque<NotificationEntry>,
    pub statuses: BTreeMap<String, String>,
    pub widgets: BTreeMap<String, WidgetEntry>,
    pub auto_cancelled_dialogs: u64,

    pub stream: StreamTimingState,
}

impl SessionInner {
    pub fn new(
        session_key: String,
        session_id: String,
        session_name: Option<String>,
        cwd: String,
        mode: Option<SessionMode>,
        warnings: Vec<String>,
        source: SessionSource,
    ) -> Self {
        let now = now_ms();
        let title_fallback = session_name.clone().unwrap_or_default();
        let all_levels = THINKING_LEVELS.iter().filter_map(|s| ThinkingLevel::parse(s)).collect();
        Self {
            session_key,
            session_id,
            session_file: None,
            session_name,
            cwd,
            mode,
            model: None,
            thinking_level: None,
            status: SessionStatus::Starting,
            source,
            created_at: now,
            last_activity_at: now,
            last_error: None,
            startup_warnings: warnings,
            closing: false,
            items: Vec::new(),
            item_by_id: HashMap::new(),
            pending_user_origins: VecDeque::new(),
            message_count: 0,
            title_fallback,
            stats: SessionStats::default(),
            queue: QueueState::default(),
            available_models: Vec::new(),
            available_thinking_levels: all_levels,
            active_run: None,
            last_run: None,
            runs_by_id: HashMap::new(),
            run_order: VecDeque::new(),
            last_run_interventions: Vec::new(),
            touched_files: BTreeMap::new(),
            context_tokens: 0,
            context_window_override: None,
            dropped_items_count: 0,
            is_bash_running: false,
            status_git_cache: None,
            pending_dialogs: BTreeMap::new(),
            notifications: VecDeque::new(),
            statuses: BTreeMap::new(),
            widgets: BTreeMap::new(),
            auto_cancelled_dialogs: 0,
            stream: StreamTimingState::default(),
        }
    }

    pub fn title(&self) -> String {
        if let Some(n) = &self.session_name {
            if !n.is_empty() {
                return n.clone();
            }
        }
        if !self.title_fallback.is_empty() {
            return self.title_fallback.clone();
        }
        self.session_id.chars().take(12).collect()
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.status,
            SessionStatus::Running | SessionStatus::Compacting | SessionStatus::AwaitingUi | SessionStatus::Starting
        ) || self.is_bash_running
            || !self.pending_dialogs.is_empty()
    }

    pub fn touch(&mut self) {
        self.last_activity_at = now_ms();
    }

    pub fn recompute_status(&mut self) {
        self.status = if self.closing {
            SessionStatus::Closed
        } else if !self.pending_dialogs.is_empty() {
            SessionStatus::AwaitingUi
        } else if self.stream.is_compacting {
            SessionStatus::Compacting
        } else if self.stream.is_streaming || self.active_run.is_some() || self.is_bash_running {
            SessionStatus::Running
        } else {
            SessionStatus::Idle
        };
    }

    pub fn rebuild_item_index(&mut self) {
        self.item_by_id.clear();
        for (i, it) in self.items.iter().enumerate() {
            self.item_by_id.insert(it.id.clone(), i);
        }
    }

    pub fn upsert_item(&mut self, item: ChatItem, events: &mut Vec<PendingEvent>) {
        if let Some(&idx) = self.item_by_id.get(&item.id) {
            if idx < self.items.len() {
                self.items[idx] = item.clone();
                events.push(PendingEvent {
                    event_type: "item_upsert",
                    payload: serde_json::to_value(item).unwrap_or(Value::Null),
                });
                return;
            }
        }
        let idx = self.items.len();
        self.item_by_id.insert(item.id.clone(), idx);
        self.items.push(item.clone());
        if self.items.len() > MAX_ITEMS_IN_MEMORY {
            self.items.remove(0);
            self.dropped_items_count += 1;
            self.rebuild_item_index();
        }
        events.push(PendingEvent {
            event_type: "item_upsert",
            payload: serde_json::to_value(item).unwrap_or(Value::Null),
        });
    }

    pub fn ensure_streaming_assistant_idx(&mut self, events: &mut Vec<PendingEvent>) -> usize {
        if let Some(id) = self.stream.current_streaming_item_id.clone() {
            if let Some(&idx) = self.item_by_id.get(&id) {
                return idx;
            }
        }
        self.stream.streaming_seq += 1;
        let id = format!("live-a-{}", self.stream.streaming_seq);
        self.stream.current_streaming_item_id = Some(id.clone());
        let item = ChatItem {
            id: id.clone(),
            kind: "assistant".to_owned(),
            timestamp: now_ms(),
            origin: None,
            streaming: Some(true),
            text: Some(String::new()),
            images: None,
            blocks: Some(Vec::new()),
            tool: None,
            model: self.model.clone(),
            thinking_level: self.thinking_level.clone(),
            stop_reason: None,
            usage: None,
            error_message: None,
            meta: None,
        };
        self.upsert_item(item, events);
        self.item_by_id[&id]
    }

    fn consume_user_origin(&mut self, text: &str) -> MessageOrigin {
        let trimmed = text.trim();
        if let Some(pos) = self.pending_user_origins.iter().position(|(_, preview)| {
            !preview.is_empty() && trimmed.starts_with(preview.chars().take(40).collect::<String>().as_str())
        }) {
            return self.pending_user_origins.remove(pos).unwrap().0;
        }
        self.pending_user_origins
            .pop_front()
            .map_or(MessageOrigin::Sidebar, |(o, _)| o)
    }

    pub fn track_touched_file(&mut self, tool_name: &str, args: Option<&Value>, events: &mut Vec<PendingEvent>) {
        let lower = tool_name.to_ascii_lowercase();
        let action = match lower.as_str() {
            "write" | "write_file" | "create_file" => "created",
            "edit" | "edit_file" | "str_replace" | "apply_patch" | "multi_edit" => "modified",
            _ => return,
        };
        let Some(raw_path) = crate::shared::extract_tool_file_path(args) else {
            return;
        };
        let abs = crate::shared::resolve_posix_path(&self.cwd, &raw_path);
        let ts = now_ms();
        let bump = |map: &mut BTreeMap<String, TouchedFile>| {
            if let Some(ent) = map.get_mut(&abs) {
                ent.count += 1;
                ent.timestamp = ts;
                ent.tool_name = tool_name.to_owned();
            } else {
                map.insert(
                    abs.clone(),
                    TouchedFile {
                        path: abs.clone(),
                        action: action.to_owned(),
                        tool_name: tool_name.to_owned(),
                        timestamp: ts,
                        count: 1,
                    },
                );
            }
        };
        bump(&mut self.touched_files);
        if let Some(run) = self.active_run.as_mut() {
            bump(&mut run.touched_files);
        }
        let mut list: Vec<TouchedFile> = self.touched_files.values().cloned().collect();
        list.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        events.push(PendingEvent {
            event_type: "files_updated",
            payload: json!({ "touchedFiles": list }),
        });
    }

    pub fn record_intervention(
        &mut self,
        kind: &str,
        origin: MessageOrigin,
        detail: &str,
        events: &mut Vec<PendingEvent>,
    ) {
        if origin != MessageOrigin::Sidebar {
            return;
        }
        let Some(run) = self.active_run.as_mut() else {
            return;
        };
        if run.origin != MessageOrigin::Agent {
            return;
        }
        let iv = InterventionRecord {
            kind: kind.to_owned(),
            timestamp: now_ms(),
            detail: detail.chars().take(300).collect(),
        };
        run.interventions.push(iv);
        events.push(PendingEvent {
            event_type: "interventions_updated",
            payload: json!({ "interventions": run.interventions.clone() }),
        });
    }

    pub fn handle_ui_request(&mut self, rec: &Value, events: &mut Vec<PendingEvent>) -> bool {
        let id = rec
            .get("id")
            .and_then(Value::as_str)
            .map_or_else(gen_id, str::to_owned);
        let method = rec.get("method").and_then(Value::as_str).unwrap_or("");
        self.touch();

        match method {
            "select" | "confirm" | "input" | "editor" => {
                let dlg = PendingUiDialog {
                    id: id.clone(),
                    method: method.to_owned(),
                    title: rec.get("title").and_then(Value::as_str).unwrap_or(method).to_owned(),
                    message: rec.get("message").and_then(Value::as_str).map(str::to_owned),
                    options: rec.get("options").and_then(Value::as_array).map(|arr| {
                        arr.iter()
                            .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_owned))
                            .collect()
                    }),
                    placeholder: rec.get("placeholder").and_then(Value::as_str).map(str::to_owned),
                    prefill: rec.get("prefill").and_then(Value::as_str).map(str::to_owned),
                    timeout: rec.get("timeout").and_then(Value::as_f64).map(|n| n.round() as i64),
                    created_at: now_ms(),
                };
                self.pending_dialogs.insert(id, dlg.clone());
                self.recompute_status();
                events.push(PendingEvent {
                    event_type: "ui_request",
                    payload: serde_json::to_value(dlg).unwrap_or(Value::Null),
                });
                true
            }
            "notify" => {
                let ntype = match rec.get("notifyType").and_then(Value::as_str) {
                    Some("warning") => "warning",
                    Some("error") => "error",
                    _ => "info",
                };
                let entry = NotificationEntry {
                    id,
                    message: rec.get("message").and_then(Value::as_str).map(strip_ansi).unwrap_or_default(),
                    notify_type: ntype.to_owned(),
                    timestamp: now_ms(),
                };
                self.notifications.push_back(entry.clone());
                while self.notifications.len() > 20 {
                    self.notifications.pop_front();
                }
                events.push(PendingEvent {
                    event_type: "notify",
                    payload: serde_json::to_value(entry).unwrap_or(Value::Null),
                });
                false
            }
            "setStatus" => {
                let key = rec.get("statusKey").and_then(Value::as_str).unwrap_or("default");
                if let Some(txt) = rec.get("statusText").and_then(Value::as_str).map(strip_ansi).filter(|s| !s.is_empty()) {
                    self.statuses.insert(key.to_owned(), txt);
                } else {
                    self.statuses.remove(key);
                }
                events.push(PendingEvent {
                    event_type: "status_bar",
                    payload: json!({ "statuses": self.statuses }),
                });
                false
            }
            "setWidget" => {
                let key = rec.get("widgetKey").and_then(Value::as_str).unwrap_or("default");
                let lines: Vec<String> = rec
                    .get("widgetLines")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .map(|x| strip_ansi(x.as_str().unwrap_or(&x.to_string())))
                            .collect()
                    })
                    .unwrap_or_default();
                if !lines.is_empty() {
                    let placement = if rec.get("widgetPlacement").and_then(Value::as_str) == Some("belowEditor") {
                        "belowEditor"
                    } else {
                        "aboveEditor"
                    };
                    self.widgets.insert(
                        key.to_owned(),
                        WidgetEntry {
                            key: key.to_owned(),
                            lines,
                            placement: placement.to_owned(),
                        },
                    );
                } else {
                    self.widgets.remove(key);
                }
                let list: Vec<WidgetEntry> = self.widgets.values().cloned().collect();
                events.push(PendingEvent {
                    event_type: "widget",
                    payload: json!({ "widgets": list }),
                });
                false
            }
            "setTitle" => {
                if let Some(t) = rec.get("title").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    if self.session_name.is_none() {
                        self.title_fallback = t.to_owned();
                        return true;
                    }
                }
                false
            }
            "set_editor_text" => {
                if let Some(text) = rec.get("text").and_then(Value::as_str) {
                    events.push(PendingEvent {
                        event_type: "editor_text",
                        payload: json!({ "text": text }),
                    });
                }
                false
            }
            _ => false,
        }
    }
}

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
