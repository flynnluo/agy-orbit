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

    fn write_record(&self, obj: &Value) -> Result<(), String> {
        let mut guard = self.stdin.lock().map_err(|_| "stdin lock poisoned".to_owned())?;
        let Some(stdin) = guard.as_mut() else {
            return Err("pi RPC stdin is closed".to_owned());
        };
        let line = serde_json::to_string(obj).map_err(|e| format!("serialize failed: {e}"))?;
        stdin
            .write_all(line.as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("Failed writing to pi RPC stdin: {e}"))
    }

    fn send_command(&self, mut cmd: Value, timeout_ms: u64, explicit_id: Option<String>) -> Result<Value, String> {
        let id = match explicit_id {
            Some(eid) => {
                self.cmd_seq.fetch_add(1, Ordering::Relaxed);
                eid
            }
            None => {
                let n = self.cmd_seq.fetch_add(1, Ordering::Relaxed) + 1;
                format!("cmd-{n}")
            }
        };
        let cmd_type = cmd
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("command")
            .to_owned();
        if let Some(obj) = cmd.as_object_mut() {
            obj.insert("id".to_owned(), Value::String(id.clone()));
        }
        let (tx, rx) = mpsc::channel();
        self.pending_cmds.lock().unwrap().insert(id.clone(), tx);
        if let Err(err) = self.write_record(&cmd) {
            self.pending_cmds.lock().unwrap().remove(&id);
            return Err(err);
        }
        match rx.recv_timeout(Duration::from_millis(timeout_ms)) {
            Ok(res) => res,
            Err(_) => {
                self.pending_cmds.lock().unwrap().remove(&id);
                Err(format!("RPC command timed out: {cmd_type}"))
            }
        }
    }

    pub fn start(self: &Arc<Self>) -> Result<(), String> {
        let (cwd_init, sid_init, name_init, mode_init) = {
            let inner = self.inner.lock().unwrap();
            (inner.cwd.clone(), inner.session_id.clone(), inner.session_name.clone(), inner.mode)
        };
        if !Path::new(&cwd_init).exists() {
            return Err(format!("Working directory does not exist: {cwd_init}"));
        }
        if let Some(hist_file) = &self.requested_session_file {
            let hist = load_historical_session(hist_file, 250)
                .map_err(|e| format!("Failed to read session file: {e}"))?;
            let mut inner = self.inner.lock().unwrap();
            inner.items = hist.items;
            inner.rebuild_item_index();
            inner.stats = hist.stats;
            inner.message_count = hist.meta.message_count;
            inner.session_file = Some(hist.meta.file_path);
            inner.session_id = hist.meta.session_id;
            if inner.session_name.is_none() && hist.meta.session_name.is_some() {
                inner.session_name = hist.meta.session_name;
            }
            if inner.title_fallback.is_empty() {
                inner.title_fallback = hist.meta.title;
            }
            if !self.explicit_cwd && !hist.meta.cwd.is_empty() && Path::new(&hist.meta.cwd).exists() {
                inner.cwd = hist.meta.cwd;
            }
            inner.model = hist.meta.model;
            inner.thinking_level = hist.meta.thinking_level;
            if hist.context_tokens > 0 {
                inner.context_tokens = hist.context_tokens;
            }
        }

        let effective_cwd = self.cwd();
        let args = build_pi_start_args(
            self.requested_session_file.as_deref(),
            Some(&sid_init),
            self.requested_model.as_deref(),
            self.requested_thinking.as_deref(),
            name_init.as_deref(),
            mode_init,
            &effective_cwd,
        );
        let pi_bin = resolve_pi_bin();
        let mut cmd = Command::new(&pi_bin);
        cmd.args(&args)
            .current_dir(&effective_cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        apply_pi_env(&mut cmd, &pi_bin);

        let mut child = cmd.spawn().map_err(|e| format!("Failed to spawn {pi_bin}: {e}"))?;
        let pid = child.id();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        *self.stdin.lock().unwrap() = stdin;
        *self.child_pid.lock().unwrap() = Some(pid);
        *self.child.lock().unwrap() = Some(child);

        if let Some(err_pipe) = stderr {
            let this = Arc::clone(self);
            thread::spawn(move || {
                let mut reader = err_pipe;
                let mut buf = [0u8; 4096];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let chunk = String::from_utf8_lossy(&buf[..n]);
                            if let Ok(mut sb) = this.stderr_buf.lock() {
                                sb.push_str(&chunk);
                                if sb.len() > MAX_STDERR_BYTES {
                                    let cut = sb.len() - MAX_STDERR_BYTES;
                                    let mut safe_cut = cut;
                                    while !sb.is_char_boundary(safe_cut) && safe_cut < sb.len() {
                                        safe_cut += 1;
                                    }
                                    sb.drain(..safe_cut);
                                }
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            });
        }

        if let Some(out_pipe) = stdout {
            let this = Arc::clone(self);
            thread::spawn(move || {
                for line in BufReader::new(out_pipe).lines().map_while(Result::ok) {
                    this.handle_stdout_line(&line);
                }
                this.wait_and_handle_exit();
            });
        } else {
            let this = Arc::clone(self);
            thread::spawn(move || this.wait_and_handle_exit());
        }

        let state_res = self.send_command(json!({"type": "get_state"}), 15_000, None);
        match state_res {
            Ok(data) => self.apply_state_data(&data),
            Err(err) => {
                {
                    let mut inner = self.inner.lock().unwrap();
                    inner.status = SessionStatus::Error;
                    inner.last_error = Some(err.clone());
                }
                self.emit_summary();
                let sb = self.stderr_buf.lock().unwrap().trim().to_owned();
                let _ = self.shutdown();
                return Err(format!(
                    "pi RPC failed to initialize: {err}{}",
                    if sb.is_empty() { String::new() } else { format!("\n{sb}") }
                ));
            }
        }

        if let Some(cached) = get_cached_models() {
            self.inner.lock().unwrap().available_models = cached;
        } else {
            let _ = self.query_available_models();
        }
        self.refresh_available_thinking_levels();
        self.refresh_session_stats();

        let need_fallback = self.inner.lock().unwrap().available_models.is_empty();
        if need_fallback {
            let fallback = list_models_offline(false);
            let mut inner = self.inner.lock().unwrap();
            inner.available_models = fallback;
            Self::apply_thinking_fallback(&mut inner);
        }

        {
            let mut inner = self.inner.lock().unwrap();
            if inner.status == SessionStatus::Starting {
                inner.status = SessionStatus::Idle;
            }
            inner.touch();
        }
        self.emit_summary();
        Ok(())
    }

    fn apply_state_data(&self, data: &Value) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(m) = format_model_name(data.get("model")) {
            inner.model = Some(m);
        }
        if let Some(t) = data.get("thinkingLevel").and_then(Value::as_str) {
            inner.thinking_level = Some(t.to_owned());
        }
        if let Some(sid) = data.get("sessionId").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            inner.session_id = sid.to_owned();
        }
        if let Some(sf) = data.get("sessionFile").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            inner.session_file = Some(sf.to_owned());
        }
        if let Some(sn) = data.get("sessionName").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            inner.session_name = Some(sn.to_owned());
        }
        if let Some(b) = data.get("isStreaming").and_then(Value::as_bool) {
            inner.stream.is_streaming = b;
        }
        if let Some(b) = data.get("isCompacting").and_then(Value::as_bool) {
            inner.stream.is_compacting = b;
        }
    }

    fn apply_thinking_fallback(inner: &mut SessionInner) {
        if let Some(levels) = inner
            .available_models
            .iter()
            .find(|m| Some(&m.full_id) == inner.model.as_ref())
            .and_then(|m| m.available_thinking_levels.clone())
        {
            if !levels.is_empty() {
                inner.available_thinking_levels = levels;
            }
        }
    }

    pub fn query_available_models(&self) -> Result<Vec<ModelInfo>, String> {
        let res = self.send_command(json!({"type": "get_available_models"}), 10_000, None)?;
        let parsed: Vec<ModelInfo> = res
            .get("models")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(normalize_rpc_model).collect())
            .unwrap_or_default();
        if !parsed.is_empty() {
            update_models_cache(&parsed);
            let mut inner = self.inner.lock().unwrap();
            inner.available_models = parsed.clone();
            Self::apply_thinking_fallback(&mut inner);
        }
        Ok(parsed)
    }

    pub fn refresh_available_thinking_levels(&self) {
        if let Ok(res) = self.send_command(json!({"type": "get_available_thinking_levels"}), 5_000, None) {
            let valid: Vec<ThinkingLevel> = res
                .get("levels")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().and_then(ThinkingLevel::parse))
                        .collect()
                })
                .unwrap_or_default();
            if !valid.is_empty() {
                self.inner.lock().unwrap().available_thinking_levels = valid;
                return;
            }
        }
        let mut inner = self.inner.lock().unwrap();
        Self::apply_thinking_fallback(&mut inner);
    }

    pub fn refresh_session_stats(&self) {
        let Ok(data) = self.send_command(json!({"type": "get_session_stats"}), 5_000, None) else {
            return;
        };
        let mut inner = self.inner.lock().unwrap();
        if let Some(cu) = data.get("contextUsage").and_then(Value::as_object) {
            if let Some(t) = cu.get("tokens").and_then(Value::as_f64).filter(|v| *v >= 0.0) {
                inner.context_tokens = t.round() as u64;
            }
            if let Some(w) = cu.get("contextWindow").and_then(Value::as_f64).filter(|v| *v > 0.0) {
                inner.context_window_override = Some(w.round() as u64);
            }
        }
        if let Some(tok) = data.get("tokens").and_then(Value::as_object) {
            if let Some(n) = tok.get("input").and_then(Value::as_f64) {
                inner.stats.input = inner.stats.input.max(n);
            }
            if let Some(n) = tok.get("output").and_then(Value::as_f64) {
                inner.stats.output = inner.stats.output.max(n);
            }
            if let Some(n) = tok.get("cacheRead").and_then(Value::as_f64) {
                inner.stats.cache_read = inner.stats.cache_read.max(n);
            }
            if let Some(n) = tok.get("cacheWrite").and_then(Value::as_f64) {
                inner.stats.cache_write = inner.stats.cache_write.max(n);
            }
            if let Some(n) = tok.get("total").and_then(Value::as_f64) {
                inner.stats.total_tokens = inner.stats.total_tokens.max(n);
            }
        }
        if let Some(c) = data.get("cost").and_then(Value::as_f64) {
            inner.stats.cost_total = inner.stats.cost_total.max(c);
        }
    }

    fn handle_stdout_line(self: &Arc<Self>, line: &str) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        let Ok(rec) = serde_json::from_str::<Value>(trimmed) else {
            return;
        };
        let rec_type = rec.get("type").and_then(Value::as_str).unwrap_or("");
        if rec_type == "response" {
            if let Some(id) = rec.get("id").and_then(Value::as_str) {
                if let Some(tx) = self.pending_cmds.lock().unwrap().remove(id) {
                    if rec.get("success").and_then(Value::as_bool).unwrap_or(false) {
                        let data = rec.get("data").filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}));
                        let _ = tx.send(Ok(data));
                    } else {
                        let err = rec.get("error").and_then(Value::as_str).unwrap_or("RPC command failed").to_owned();
                        let _ = tx.send(Err(err));
                    }
                }
            }
            return;
        }

        if rec_type == "extension_ui_request" {
            let (events, emit_sum) = {
                let mut inner = self.inner.lock().unwrap();
                let mut evs = Vec::new();
                let sum = inner.handle_ui_request(&rec, &mut evs);
                (evs, sum)
            };
            self.flush_events(events, emit_sum);
            return;
        }

        let outcome = {
            let mut inner = self.inner.lock().unwrap();
            handle_session_event(&mut inner, &rec)
        };
        self.flush_events(outcome.events, outcome.emit_summary);

        if outcome.refresh_stats {
            let this = Arc::clone(self);
            thread::spawn(move || {
                this.refresh_session_stats();
                this.emit_summary();
            });
        }
        if let Some((run_id, git_before, cwd, status)) = outcome.finalize_run {
            let this = Arc::clone(self);
            thread::spawn(move || {
                let gs = git_before.as_ref().map(|b| diff_git_snapshots(Some(b), &cwd));
                this.settle_run(&run_id, &status, None, gs);
            });
        }
    }

    fn settle_run(
        &self,
        run_id: &str,
        status: &str,
        error_message: Option<String>,
        git_summary: Option<GitSummary>,
    ) {
        let settled_payload = {
            let mut inner = self.inner.lock().unwrap();
            let mut run = if inner.active_run.as_ref().is_some_and(|r| r.run_id == run_id) {
                inner.active_run.take().unwrap()
            } else if let Some(r) = inner.runs_by_id.remove(run_id) {
                r
            } else {
                return;
            };
            if run.settled {
                return;
            }
            run.settled = true;
            run.settling = false;
            run.git_summary = git_summary.clone();

            let duration_ms = now_ms() - run.started_at;
            inner.stats.last_duration_ms = Some(duration_ms);
            let decode_tps = (run.output_tokens > 0.0 && run.decode_ms > 0)
                .then(|| round_1(run.output_tokens / (run.decode_ms as f64 / 1000.0)));
            let e2e_tps = (run.output_tokens > 0.0 && run.e2e_ms > 0)
                .then(|| round_1(run.output_tokens / (run.e2e_ms as f64 / 1000.0)));
            if let Some(dtps) = decode_tps {
                inner.stats.last_output_tokens = Some(run.output_tokens);
                inner.stats.last_decode_ms = Some(run.decode_ms);
                inner.stats.last_e2e_ms = Some(run.e2e_ms);
                inner.stats.last_decode_tps = Some(dtps);
                inner.stats.last_e2e_tps = e2e_tps;
                if let Some(ttft) = run.first_ttft_ms {
                    inner.stats.last_ttft_ms = Some(ttft);
                }
            }

            let final_text = run
                .assistant_order
                .iter()
                .filter_map(|id| run.assistant_texts.get(id))
                .filter(|s| !s.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join("\n\n")
                .trim()
                .to_owned();

            let mut warnings = inner.startup_warnings.clone();
            if let Some(w) = git_summary.as_ref().and_then(|g| g.warning.clone()) {
                warnings.push(w);
            }
            let mut touched: Vec<_> = run.touched_files.values().cloned().collect();
            touched.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));

            let res = RunResult {
                session_id: inner.session_id.clone(),
                run_id: run.run_id.clone(),
                cwd: inner.cwd.clone(),
                mode: inner.mode,
                status: status.to_owned(),
                text: final_text,
                model: inner.model.clone(),
                thinking_level: inner.thinking_level.clone(),
                duration_ms,
                decode_tps,
                e2e_tps,
                ttft_ms: run.first_ttft_ms,
                tool_count: run.tool_count,
                tool_errors: run.tool_errors,
                usage: diff_usage(&inner.stats.usage_totals(), &run.usage_start),
                touched_files: touched,
                git_summary,
                interventions: run.interventions.clone(),
                auto_cancelled_dialogs: run.auto_cancelled_dialogs,
                warnings: (!warnings.is_empty()).then_some(warnings),
                error_message,
            };
            if run.origin == MessageOrigin::Agent {
                inner.last_run_interventions = run.interventions.clone();
            }
            run.result = Some(res.clone());
            inner.last_run = Some(run.clone());
            inner.runs_by_id.insert(run.run_id.clone(), run);
            if inner.status_git_cache.as_ref().is_some_and(|(id, _, _)| id == run_id) {
                inner.status_git_cache = None;
            }
            inner.recompute_status();
            serde_json::to_value(res).unwrap_or(Value::Null)
        };

        self.notify_runs();
        (self.emit)("run_settled", &self.session_key, settled_payload);
        self.emit_summary();
    }


    fn wait_and_handle_exit(&self) {
        let exit_code = {
            let mut cg = self.child.lock().unwrap();
            cg.as_mut().and_then(|c| c.wait().ok()).and_then(|s| s.code())
        };
        let (active_run_id, err_msg) = {
            let mut inner = self.inner.lock().unwrap();
            if inner.status == SessionStatus::Closed {
                None
            } else {
                let stderr_tail = self
                    .stderr_buf
                    .lock()
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .unwrap_or_default();
                let err = if !inner.closing && exit_code.is_some_and(|c| c != 0) {
                    Some(format!(
                        "pi RPC exited with code {}{}",
                        exit_code.unwrap_or(-1),
                        if stderr_tail.is_empty() {
                            String::new()
                        } else {
                            let tail: String = stderr_tail
                                .chars()
                                .rev()
                                .take(400)
                                .collect::<Vec<_>>()
                                .into_iter()
                                .rev()
                                .collect();
                            format!(": {tail}")
                        }
                    ))
                } else {
                    None
                };
                if let Some(e) = &err {
                    inner.last_error = Some(e.clone());
                }
                inner.stream.is_streaming = false;
                inner.stream.current_assistant_started_at = None;
                inner.stream.current_assistant_first_token_at = None;
                inner.stream.current_assistant_est_tokens = 0.0;
                inner.stream.current_turn_request_at = None;
                inner.stats.live_decode_tps = None;
                inner.stream.is_compacting = false;
                inner.is_bash_running = false;
                inner.stream.active_bash_cmd_id = None;
                inner.stream.active_bash_item_id = None;
                inner.stream.active_bash_raw_output.clear();
                inner.pending_dialogs.clear();
                inner.status = if inner.closing {
                    SessionStatus::Closed
                } else if err.is_some() {
                    SessionStatus::Error
                } else {
                    SessionStatus::Closed
                };
                let rid = inner
                    .active_run
                    .as_ref()
                    .filter(|r| !r.settling)
                    .map(|r| r.run_id.clone());
                Some((rid, err))
            }
        }
        .unwrap_or((None, None));

        *self.stdin.lock().unwrap() = None;
        let fail_msg = err_msg.clone().unwrap_or_else(|| "pi RPC process exited".to_owned());
        let pending: Vec<_> = self.pending_cmds.lock().unwrap().drain().collect();
        for (_, tx) in pending {
            let _ = tx.send(Err(fail_msg.clone()));
        }

        if let Some(rid) = active_run_id {
            let st = if err_msg.is_some() { "error" } else { "exited" };
            self.settle_run(&rid, st, err_msg, None);
        } else {
            self.emit_summary();
        }

        let (lock, cv) = &self.exit_signal;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    }

    fn wait_exit_timeout(&self, ms: u64) -> bool {
        let (lock, cv) = &self.exit_signal;
        let guard = lock.lock().unwrap();
        if *guard {
            return true;
        }
        let (g, _) = cv.wait_timeout(guard, Duration::from_millis(ms)).unwrap();
        *g
    }

    pub fn shutdown(&self) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.closing {
                drop(inner);
                let _ = self.wait_exit_timeout(2_000);
                return;
            }
            inner.closing = true;
        }
        // Close stdin first to let pi exit cleanly.
        drop(self.stdin.lock().unwrap().take());
        if self.child_pid.lock().unwrap().is_none() {
            self.inner.lock().unwrap().status = SessionStatus::Closed;
            self.emit_summary();
            return;
        }
        if !self.wait_exit_timeout(3_000) {
            if let Some(pid) = *self.child_pid.lock().unwrap() {
                kill_pid(pid, SIGTERM_CODE);
            }
            if !self.wait_exit_timeout(1_500) {
                if let Some(pid) = *self.child_pid.lock().unwrap() {
                    kill_pid(pid, SIGKILL_CODE);
                }
                let _ = self.wait_exit_timeout(1_000);
            }
        }
        self.inner.lock().unwrap().status = SessionStatus::Closed;
    }
}
