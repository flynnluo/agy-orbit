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


mod handler;
pub use handler::handle_session_event;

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

    pub(crate) fn consume_user_origin(&mut self, text: &str) -> MessageOrigin {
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
