//! Live `pi --mode rpc` subprocess bridge using lock-ordered std threads + Condvars.

use crate::git::{capture_git_snapshot, diff_git_snapshots};
use crate::models::{
    apply_pi_env, format_model_name, get_cached_models, list_models_offline, normalize_rpc_model,
    resolve_default_cwd, resolve_model_match, resolve_pi_bin, split_model_and_thinking,
    update_models_cache, ModelMatch,
};
use crate::protocol::{
    assert_bash_allowed, build_pi_start_args, sanitize_image_attachments, BASH_TIMEOUT_MS,
    CMD_TIMEOUT_MS, MAX_RECENT_RUNS, MAX_STDERR_BYTES, STATUS_GIT_THROTTLE_MS,
};
use crate::rpc_events::{handle_session_event, PendingEvent, RunState, SessionInner};
use crate::sessions::load_historical_session;
use crate::shared::{
    diff_usage, extract_latest_assistant_text, gen_id, kill_pid, now_ms, round_1, strip_ansi,
    truncate_text, MAX_TOOL_OUTPUT_CHARS, SIGKILL_CODE, SIGTERM_CODE,
};
use crate::types::{
    ActiveRunSummary, ChatItem, GitSummary, ImageAttachment, InterventionRecord, MessageOrigin,
    ModelInfo, QueueState, RunResult, SessionDetail, SessionMode, SessionSource, SessionStats,
    SessionStatus, SessionStatusSnapshot, SessionSummary, ThinkingLevel, ToolItem,
};
use orbit_mcp::CancelToken;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};


mod commands;
mod dialogs;
mod lifecycle;
mod process;


pub type EmitFn = Arc<dyn Fn(&str, &str, Value) + Send + Sync>;

pub struct CreateSessionOpts {
    pub session_key: Option<String>,
    pub session_id: Option<String>,
    pub session_file: Option<String>,
    pub name: Option<String>,
    pub cwd: Option<String>,
    pub mode: Option<SessionMode>,
    pub warnings: Vec<String>,
    pub model: Option<String>,
    pub thinking: Option<String>,
    pub source: SessionSource,
    pub emit: EmitFn,
}

pub struct PiRpcSession {
    pub session_key: String,
    requested_model: Option<String>,
    requested_thinking: Option<String>,
    requested_session_file: Option<String>,
    explicit_cwd: bool,
    emit: EmitFn,

    cmd_seq: AtomicU64,
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
    child_pid: Mutex<Option<u32>>,
    pending_cmds: Mutex<HashMap<String, mpsc::Sender<Result<Value, String>>>>,
    stderr_buf: Mutex<String>,
    pub inner: Mutex<SessionInner>,
    exit_signal: (Mutex<bool>, Condvar),
    run_notify: (Mutex<u64>, Arc<Condvar>),
}

impl PiRpcSession {
    pub fn new(opts: CreateSessionOpts) -> Arc<Self> {
        let session_key = opts.session_key.unwrap_or_else(gen_id);
        let session_id = opts.session_id.unwrap_or_else(|| session_key.clone());
        let name = opts.name.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let explicit_cwd = opts.cwd.as_deref().is_some_and(|s| !s.trim().is_empty());
        let cwd = opts
            .cwd
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(resolve_default_cwd);
        let inner = SessionInner::new(
            session_key.clone(),
            session_id,
            name,
            cwd,
            opts.mode,
            opts.warnings,
            opts.source,
        );
        Arc::new(Self {
            session_key,
            requested_model: opts.model.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()),
            requested_thinking: opts.thinking.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()),
            requested_session_file: opts.session_file.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()),
            explicit_cwd,
            emit: opts.emit,
            cmd_seq: AtomicU64::new(0),
            stdin: Mutex::new(None),
            child: Mutex::new(None),
            child_pid: Mutex::new(None),
            pending_cmds: Mutex::new(HashMap::new()),
            stderr_buf: Mutex::new(String::new()),
            inner: Mutex::new(inner),
            exit_signal: (Mutex::new(false), Condvar::new()),
            run_notify: (Mutex::new(0), Arc::new(Condvar::new())),
        })
    }

    fn flush_events(&self, events: Vec<PendingEvent>, emit_summary: bool) {
        for ev in events {
            (self.emit)(ev.event_type, &self.session_key, ev.payload);
        }
        if emit_summary {
            self.emit_summary();
        }
    }

    pub fn emit_summary(&self) {
        let summary = self.get_summary();
        (self.emit)(
            "session_updated",
            &self.session_key,
            serde_json::to_value(summary).unwrap_or(Value::Null),
        );
    }

    fn notify_runs(&self) {
        if let Ok(mut g) = self.run_notify.0.lock() {
            *g = g.wrapping_add(1);
            self.run_notify.1.notify_all();
        }
    }

    fn build_summary(inner: &SessionInner) -> SessionSummary {
        let interventions_count = inner
            .active_run
            .as_ref()
            .filter(|r| !r.interventions.is_empty())
            .map_or(inner.last_run_interventions.len(), |r| r.interventions.len());
        let ctx_win = inner.context_window_override.filter(|w| *w > 0).or_else(|| {
            inner
                .available_models
                .iter()
                .find(|m| Some(&m.full_id) == inner.model.as_ref())
                .and_then(|m| m.context_window)
        });
        SessionSummary {
            session_key: inner.session_key.clone(),
            session_id: inner.session_id.clone(),
            session_file: inner.session_file.clone(),
            session_name: inner.session_name.clone(),
            title: inner.title(),
            cwd: inner.cwd.clone(),
            mode: inner.mode,
            model: inner.model.clone(),
            thinking_level: inner.thinking_level.clone(),
            status: inner.status,
            source: inner.source,
            created_at: inner.created_at,
            last_activity_at: inner.last_activity_at,
            message_count: inner.message_count,
            pending_ui_count: inner.pending_dialogs.len(),
            auto_cancelled_dialogs: inner.auto_cancelled_dialogs,
            warnings: (!inner.startup_warnings.is_empty()).then(|| inner.startup_warnings.clone()),
            context_tokens: inner.context_tokens,
            context_window: ctx_win,
            dropped_items_count: inner.dropped_items_count,
            is_bash_running: inner.is_bash_running.then_some(true),
            touched_files_count: inner.touched_files.len(),
            interventions_count,
            queue: inner.queue.clone(),
            stats: inner.stats.clone(),
            active_run: inner.active_run.as_ref().map(|r| ActiveRunSummary {
                run_id: r.run_id.clone(),
                origin: r.origin,
                started_at: r.started_at,
                prompt_preview: r.prompt_preview.clone(),
                interventions_count: r.interventions.len(),
            }),
            last_error: inner.last_error.clone(),
        }
    }

    pub fn get_summary(&self) -> SessionSummary {
        let inner = self.inner.lock().unwrap();
        Self::build_summary(&inner)
    }

    pub fn get_detail(&self) -> SessionDetail {
        let inner = self.inner.lock().unwrap();
        let mut files: Vec<_> = inner.touched_files.values().cloned().collect();
        files.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        let interventions = inner
            .active_run
            .as_ref()
            .filter(|r| !r.interventions.is_empty())
            .map_or_else(|| inner.last_run_interventions.clone(), |r| r.interventions.clone());
        SessionDetail {
            summary: Self::build_summary(&inner),
            items: inner.items.clone(),
            pending_dialogs: inner.pending_dialogs.values().cloned().collect(),
            notifications: inner.notifications.iter().cloned().collect(),
            statuses: inner.statuses.clone(),
            widgets: inner.widgets.values().cloned().collect(),
            touched_files: files,
            interventions,
            available_models: inner.available_models.clone(),
            available_thinking_levels: inner.available_thinking_levels.clone(),
        }
    }

    pub fn is_alive(&self) -> bool {
        let has_stdin = self.stdin.lock().is_ok_and(|g| g.is_some());
        let inner = self.inner.lock().unwrap();
        has_stdin && !inner.closing && inner.status != SessionStatus::Closed
    }

    pub fn is_busy(&self) -> bool {
        self.inner.lock().unwrap().is_busy()
    }

    pub fn last_activity_at(&self) -> i64 {
        self.inner.lock().unwrap().last_activity_at
    }

    pub fn session_id(&self) -> String {
        self.inner.lock().unwrap().session_id.clone()
    }

    pub fn session_file(&self) -> Option<String> {
        self.inner.lock().unwrap().session_file.clone()
    }

    pub fn mode(&self) -> Option<SessionMode> {
        self.inner.lock().unwrap().mode
    }

    pub fn cwd(&self) -> String {
        self.inner.lock().unwrap().cwd.clone()
    }

    pub fn add_warning(&self, w: &str) {
        let clean = w.trim();
        if clean.is_empty() {
            return;
        }
        let mut inner = self.inner.lock().unwrap();
        if !inner.startup_warnings.iter().any(|x| x == clean) {
            inner.startup_warnings.push(clean.to_owned());
        }
    }

}
