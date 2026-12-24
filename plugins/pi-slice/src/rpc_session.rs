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

    fn build_message_cmd(cmd_type: &str, message: &str, images: Option<&[ImageAttachment]>) -> Value {
        let mut cmd = json!({ "type": cmd_type, "message": message });
        if let Some(imgs) = images {
            if !imgs.is_empty() {
                let arr: Vec<Value> = imgs
                    .iter()
                    .map(|img| json!({ "type": "image", "data": img.data, "mimeType": img.mime_type }))
                    .collect();
                cmd.as_object_mut().unwrap().insert("images".to_owned(), Value::Array(arr));
            }
        }
        cmd
    }

    pub fn send_prompt(
        &self,
        message: &str,
        origin: MessageOrigin,
        streaming_behavior: Option<&str>,
        images: Option<&[ImageAttachment]>,
    ) -> Result<(Option<String>, String, String), String> {
        let trimmed = message.trim();
        let safe_imgs = sanitize_image_attachments(images)?;
        if trimmed.is_empty() && safe_imgs.is_none() {
            return Err("Prompt message cannot be empty".to_owned());
        }

        // Briefly wait if a previous run is currently finalizing git diff.
        for _ in 0..40 {
            let settling = self.inner.lock().unwrap().active_run.as_ref().is_some_and(|r| r.settling);
            if !settling {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }

        let (busy, bash_running, active_run_id) = {
            let mut inner = self.inner.lock().unwrap();
            inner.touch();
            (
                inner.stream.is_streaming || inner.active_run.is_some(),
                inner.is_bash_running,
                inner.active_run.as_ref().map(|r| r.run_id.clone()),
            )
        };
        if bash_running {
            return Err("A shell command is currently running; wait or abort it first.".to_owned());
        }
        if busy && streaming_behavior.is_none() {
            return Err("Session is currently running; use steer or follow_up instead".to_owned());
        }
        if busy {
            if streaming_behavior == Some("steer") {
                let d = self.steer(trimmed, origin, safe_imgs.as_deref())?;
                return Ok((active_run_id, d, "steer".to_owned()));
            }
            if streaming_behavior == Some("followUp") {
                let d = self.follow_up(trimmed, origin, safe_imgs.as_deref())?;
                return Ok((active_run_id, d, "follow_up".to_owned()));
            }
        }

        let cwd = self.cwd();
        let git_before = capture_git_snapshot(&cwd, None);
        let run_id = gen_id().chars().take(12).collect::<String>();
        let preview_key = if trimmed.is_empty() { "[image]" } else { trimmed };
        let preview_80: String = trimmed.chars().take(80).collect();

        {
            let mut inner = self.inner.lock().unwrap();
            let run = RunState {
                run_id: run_id.clone(),
                origin,
                started_at: now_ms(),
                prompt_preview: preview_key.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect(),
                interventions: Vec::new(),
                auto_cancelled_dialogs: 0,
                touched_files: std::collections::BTreeMap::new(),
                git_before: git_before.clone(),
                git_summary: None,
                assistant_texts: HashMap::new(),
                assistant_order: Vec::new(),
                output_tokens: 0.0,
                decode_ms: 0,
                e2e_ms: 0,
                first_ttft_ms: None,
                tool_count: 0,
                tool_errors: 0,
                usage_start: inner.stats.usage_totals(),
                settling: false,
                settled: false,
                result: None,
            };
            inner.active_run = Some(run);
            inner.run_order.push_back(run_id.clone());
            while inner.run_order.len() > MAX_RECENT_RUNS {
                if let Some(old) = inner.run_order.pop_front() {
                    if old != run_id {
                        inner.runs_by_id.remove(&old);
                    }
                }
            }
            inner.pending_user_origins.push_back((origin, preview_80.clone()));
            inner.stream.is_streaming = true;
            inner.stream.current_turn_request_at = Some(now_ms());
            inner.last_error = None;
            inner.recompute_status();
        }
        self.emit_summary();

        let cmd = Self::build_message_cmd("prompt", trimmed, safe_imgs.as_deref());
        match self.send_command(cmd, CMD_TIMEOUT_MS, None) {
            Ok(data) => {
                let disposition = data
                    .get("disposition")
                    .and_then(Value::as_str)
                    .unwrap_or("started")
                    .to_owned();
                if disposition == "handled" {
                    self.inner.lock().unwrap().stream.is_streaming = false;
                    let gs = git_before.as_ref().map(|b| diff_git_snapshots(Some(b), &cwd));
                    self.settle_run(&run_id, "settled", None, gs);
                }
                Ok((Some(run_id), disposition, "prompt".to_owned()))
            }
            Err(err) => {
                {
                    let mut inner = self.inner.lock().unwrap();
                    inner.pending_user_origins.retain(|(o, p)| !(*o == origin && p == &preview_80));
                    inner.stream.is_streaming = false;
                    inner.last_error = Some(err.clone());
                }
                self.settle_run(&run_id, "error", Some(err.clone()), None);
                Err(err)
            }
        }
    }

    pub fn steer(&self, message: &str, origin: MessageOrigin, images: Option<&[ImageAttachment]>) -> Result<String, String> {
        let trimmed = message.trim();
        let safe_imgs = sanitize_image_attachments(images)?;
        if trimmed.is_empty() && safe_imgs.is_none() {
            return Err("Steer message cannot be empty".to_owned());
        }
        let events = {
            let mut inner = self.inner.lock().unwrap();
            inner.touch();
            inner.pending_user_origins.push_back((origin, trimmed.chars().take(80).collect()));
            let mut evs = Vec::new();
            inner.record_intervention("steer", origin, if trimmed.is_empty() { "[image]" } else { trimmed }, &mut evs);
            evs
        };
        let has_ev = !events.is_empty();
        self.flush_events(events, has_ev);
        let data = self.send_command(Self::build_message_cmd("steer", trimmed, safe_imgs.as_deref()), CMD_TIMEOUT_MS, None)?;
        Ok(data.get("disposition").and_then(Value::as_str).unwrap_or("queued").to_owned())
    }

    pub fn follow_up(&self, message: &str, origin: MessageOrigin, images: Option<&[ImageAttachment]>) -> Result<String, String> {
        let trimmed = message.trim();
        let safe_imgs = sanitize_image_attachments(images)?;
        if trimmed.is_empty() && safe_imgs.is_none() {
            return Err("Follow-up message cannot be empty".to_owned());
        }
        let events = {
            let mut inner = self.inner.lock().unwrap();
            inner.touch();
            inner.pending_user_origins.push_back((origin, trimmed.chars().take(80).collect()));
            let mut evs = Vec::new();
            inner.record_intervention("follow_up", origin, if trimmed.is_empty() { "[image]" } else { trimmed }, &mut evs);
            evs
        };
        let has_ev = !events.is_empty();
        self.flush_events(events, has_ev);
        let data = self.send_command(Self::build_message_cmd("follow_up", trimmed, safe_imgs.as_deref()), CMD_TIMEOUT_MS, None)?;
        Ok(data.get("disposition").and_then(Value::as_str).unwrap_or("queued").to_owned())
    }

    pub fn clear_queue(&self, origin: MessageOrigin) -> Result<QueueState, String> {
        let events = {
            let mut inner = self.inner.lock().unwrap();
            inner.touch();
            let mut evs = Vec::new();
            inner.record_intervention("clear_queue", origin, "cleared queued steering/follow-up messages", &mut evs);
            evs
        };
        let data = self.send_command(json!({"type": "clear_queue"}), 10_000, None)?;
        let cleared = QueueState {
            steering: data
                .get("steering")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).collect())
                .unwrap_or_default(),
            follow_up: data
                .get("followUp")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).collect())
                .unwrap_or_default(),
        };
        {
            let mut inner = self.inner.lock().unwrap();
            inner.queue = QueueState::default();
        }
        self.flush_events(events, false);
        (self.emit)("queue_update", &self.session_key, serde_json::to_value(QueueState::default()).unwrap());
        self.emit_summary();
        Ok(cleared)
    }

    pub fn abort(&self, origin: MessageOrigin, clear_queue_first: bool) -> Result<(), String> {
        if clear_queue_first {
            let _ = self.clear_queue(origin);
        }
        let events = {
            let mut inner = self.inner.lock().unwrap();
            inner.touch();
            let mut evs = Vec::new();
            inner.record_intervention("abort", origin, if clear_queue_first { "abort + clear_queue" } else { "abort" }, &mut evs);
            evs
        };
        let has_ev = !events.is_empty();
        self.flush_events(events, has_ev);
        let _ = self.send_command(json!({"type": "abort"}), 15_000, None)?;
        Ok(())
    }

    pub fn set_model(&self, model_spec: &str, origin: MessageOrigin) -> Result<SessionSummary, String> {
        let (clean_opt, thinking_suffix) = split_model_and_thinking(Some(model_spec));
        let clean = clean_opt.ok_or_else(|| "Model spec cannot be empty".to_owned())?;
        let avail = self.inner.lock().unwrap().available_models.clone();
        let (provider, model_id, warning) = match resolve_model_match(&clean, &avail) {
            ModelMatch::Exact { provider, model_id } | ModelMatch::Id { provider, model_id } => {
                (provider, model_id, None)
            }
            ModelMatch::Substring { provider, model_id } => (
                provider.clone(),
                model_id.clone(),
                Some(format!(
                    "Model \"{clean}\" matched \"{provider}/{model_id}\" via substring; prefer an exact model id or provider/id."
                )),
            ),
            ModelMatch::Ambiguous(cands) => {
                return Err(format!("Ambiguous model \"{clean}\". Matches: {}", cands.join(", ")));
            }
            ModelMatch::None => return Err(format!("Unknown model: {clean}")),
        };
        if let Some(w) = warning {
            self.add_warning(&w);
        }
        self.send_command(
            json!({"type": "set_model", "provider": provider, "modelId": model_id}),
            CMD_TIMEOUT_MS,
            None,
        )?;
        let full = format!("{provider}/{model_id}");
        let events = {
            let mut inner = self.inner.lock().unwrap();
            inner.touch();
            inner.model = Some(full.clone());
            let mut evs = Vec::new();
            inner.record_intervention("set_model", origin, &full, &mut evs);
            evs
        };
        self.flush_events(events, false);
        if let Some(lvl) = thinking_suffix {
            return self.set_thinking(lvl.as_str(), origin);
        }
        if let Ok(st) = self.send_command(json!({"type": "get_state"}), 5_000, None) {
            self.apply_state_data(&st);
        }
        self.refresh_available_thinking_levels();
        self.refresh_session_stats();
        self.emit_summary();
        Ok(self.get_summary())
    }

    pub fn set_thinking(&self, level: &str, origin: MessageOrigin) -> Result<SessionSummary, String> {
        let parsed = ThinkingLevel::parse(level).ok_or_else(|| format!("Invalid thinking level: {level}"))?;
        let clean = parsed.as_str();
        self.send_command(json!({"type": "set_thinking_level", "level": clean}), CMD_TIMEOUT_MS, None)?;
        let effective = self
            .send_command(json!({"type": "get_state"}), 5_000, None)
            .ok()
            .and_then(|s| s.get("thinkingLevel").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| clean.to_owned());
        let events = {
            let mut inner = self.inner.lock().unwrap();
            inner.touch();
            inner.thinking_level = Some(effective.clone());
            let mut evs = Vec::new();
            inner.record_intervention("set_thinking", origin, &effective, &mut evs);
            evs
        };
        self.flush_events(events, true);
        Ok(self.get_summary())
    }

    pub fn set_session_name(&self, name: &str) -> Result<SessionSummary, String> {
        let clean: String = name.trim().chars().take(120).collect();
        if clean.is_empty() {
            return Err("Session name cannot be empty.".to_owned());
        }
        self.send_command(json!({"type": "set_session_name", "name": clean}), 10_000, None)?;
        {
            let mut inner = self.inner.lock().unwrap();
            inner.touch();
            inner.session_name = Some(clean);
        }
        self.emit_summary();
        Ok(self.get_summary())
    }

    pub fn compact(&self, custom_instructions: Option<&str>) -> Result<SessionDetail, String> {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.is_busy() {
                return Err("Wait for the current turn to finish before compacting.".to_owned());
            }
            inner.touch();
            inner.stream.is_compacting = true;
            inner.recompute_status();
        }
        self.emit_summary();
        let mut cmd = json!({"type": "compact"});
        if let Some(inst) = custom_instructions.map(str::trim).filter(|s| !s.is_empty()) {
            cmd.as_object_mut().unwrap().insert("customInstructions".to_owned(), Value::String(inst.to_owned()));
        }
        let res = self.send_command(cmd, 60_000, None);
        if res.is_ok() {
            self.refresh_session_stats();
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.stream.is_compacting = false;
            inner.recompute_status();
        }
        self.emit_summary();
        res?;
        Ok(self.get_detail())
    }

    pub fn new_session(&self) -> Result<SessionDetail, String> {
        {
            let inner = self.inner.lock().unwrap();
            if inner.is_busy() {
                return Err("Wait for the current run to finish before starting a new session.".to_owned());
            }
        }
        let data = self.send_command(json!({"type": "new_session"}), CMD_TIMEOUT_MS, None)?;
        if data.get("cancelled").and_then(Value::as_bool) == Some(true) {
            return Err("New session was cancelled by a pi extension.".to_owned());
        }
        {
            let mut inner = self.inner.lock().unwrap();
            inner.touch();
            inner.items.clear();
            inner.item_by_id.clear();
            inner.dropped_items_count = 0;
            inner.stats = SessionStats::default();
            inner.message_count = 0;
            inner.context_tokens = 0;
            inner.context_window_override = None;
            inner.touched_files.clear();
            inner.last_run_interventions.clear();
            inner.last_run = None;
            inner.last_error = None;
            inner.session_name = None;
            inner.title_fallback.clear();
            inner.queue = QueueState::default();
            inner.stream.total_decode_ms = 0;
            inner.stream.total_decode_output_tokens = 0.0;
        }
        if let Ok(st) = self.send_command(json!({"type": "get_state"}), 10_000, None) {
            self.apply_state_data(&st);
        }
        self.refresh_session_stats();
        self.inner.lock().unwrap().recompute_status();
        let detail = self.get_detail();
        (self.emit)(
            "session_reset",
            &self.session_key,
            serde_json::to_value(&detail).unwrap_or(Value::Null),
        );
        self.emit_summary();
        Ok(detail)
    }

    pub fn run_bash(&self, command: &str, exclude_from_context: bool) -> Result<ChatItem, String> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return Err("Command cannot be empty.".to_owned());
        }
        let (item_id, cmd_id, item, events) = {
            let mut inner = self.inner.lock().unwrap();
            assert_bash_allowed(inner.mode)?;
            if inner.is_busy() {
                return Err("Wait for the current run to finish before executing !cmd.".to_owned());
            }
            inner.touch();
            inner.stream.streaming_seq += 1;
            let tc_id = format!("bash-{}", inner.stream.streaming_seq);
            let item_id = format!("tool-{tc_id}");
            let cmd_id = format!("cmd-{}", self.cmd_seq.load(Ordering::Relaxed) + 1);
            let started_at = now_ms();
            let args = if exclude_from_context {
                json!({"command": trimmed, "excludeFromContext": true})
            } else {
                json!({"command": trimmed})
            };
            let item = ChatItem {
                id: item_id.clone(),
                kind: "tool".to_owned(),
                timestamp: started_at,
                origin: None,
                streaming: None,
                text: None,
                images: None,
                blocks: None,
                tool: Some(ToolItem {
                    tool_call_id: tc_id,
                    tool_name: if exclude_from_context { "bash (no-ctx)" } else { "bash" }.to_owned(),
                    args: Some(args),
                    status: "running".to_owned(),
                    output_text: String::new(),
                    truncated: None,
                    duration_ms: None,
                    started_at,
                    ended_at: None,
                }),
                model: None,
                thinking_level: None,
                stop_reason: None,
                usage: None,
                error_message: None,
                meta: Some(json!({"origin": "user_bash", "excludeFromContext": exclude_from_context})),
            };
            inner.is_bash_running = true;
            inner.stream.active_bash_cmd_id = Some(cmd_id.clone());
            inner.stream.active_bash_item_id = Some(item_id.clone());
            inner.stream.active_bash_raw_output.clear();
            let mut evs = Vec::new();
            inner.upsert_item(item.clone(), &mut evs);
            inner.recompute_status();
            (item_id, cmd_id, item, evs)
        };
        self.flush_events(events, true);

        let mut cmd = json!({ "type": "bash", "command": trimmed });
        if exclude_from_context {
            cmd.as_object_mut().unwrap().insert("excludeFromContext".to_owned(), Value::Bool(true));
        }
        let result = self.send_command(cmd, BASH_TIMEOUT_MS, Some(cmd_id));

        let (final_item, err_out) = {
            let mut inner = self.inner.lock().unwrap();
            let raw_fallback = strip_ansi(&inner.stream.active_bash_raw_output);
            inner.is_bash_running = false;
            inner.stream.active_bash_cmd_id = None;
            inner.stream.active_bash_item_id = None;
            inner.stream.active_bash_raw_output.clear();
            inner.recompute_status();

            let ended_at = now_ms();
            let started_at = item.tool.as_ref().map_or(ended_at, |t| t.started_at);
            let mut updated = item;
            let tool = updated.tool.as_mut().unwrap();
            tool.ended_at = Some(ended_at);
            tool.duration_ms = Some(ended_at - started_at);

            let err_out = match result {
                Ok(data) => {
                    let output = data
                        .get("output")
                        .and_then(Value::as_str)
                        .map(strip_ansi)
                        .unwrap_or(raw_fallback);
                    let exit_code = data.get("exitCode").and_then(Value::as_i64);
                    let cancelled = data.get("cancelled").and_then(Value::as_bool).unwrap_or(false);
                    let (text, trunc) = truncate_text(&output, MAX_TOOL_OUTPUT_CHARS);
                    let mut suffix = Vec::new();
                    if cancelled {
                        suffix.push("cancelled".to_owned());
                    } else if let Some(ec) = exit_code.filter(|&c| c != 0) {
                        suffix.push(format!("exit {ec}"));
                    }
                    if let Some(full) = data.get("fullOutputPath").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        suffix.push(format!("full output: {full}"));
                    }
                    tool.status = if cancelled || exit_code.is_some_and(|c| c != 0) {
                        "error"
                    } else {
                        "done"
                    }
                    .to_owned();
                    tool.output_text = if suffix.is_empty() {
                        text
                    } else {
                        let sep = if text.is_empty() { "" } else { "\n" };
                        format!("{text}{sep}[{}]", suffix.join(" · "))
                    };
                    tool.truncated = Some(data.get("truncated").and_then(Value::as_bool).unwrap_or(false) || trunc);
                    None
                }
                Err(msg) => {
                    tool.status = "error".to_owned();
                    tool.output_text = if raw_fallback.is_empty() {
                        format!("[error: {msg}]")
                    } else {
                        format!("{raw_fallback}\n[error: {msg}]")
                    };
                    Some(msg)
                }
            };

            if let Some(&pos) = inner.item_by_id.get(&item_id) {
                inner.items[pos] = updated.clone();
            }
            (updated, err_out)
        };

        (self.emit)("tool_update", &self.session_key, serde_json::to_value(&final_item).unwrap_or(Value::Null));
        self.emit_summary();
        if let Some(err) = err_out {
            Err(err)
        } else {
            Ok(final_item)
        }
    }

    pub fn abort_bash(&self) -> Result<(), String> {
        self.inner.lock().unwrap().touch();
        let _ = self.send_command(json!({"type": "abort_bash"}), 10_000, None)?;
        Ok(())
    }

    pub fn respond_ui_dialog(
        &self,
        dialog_id: &str,
        value: Option<&str>,
        confirmed: Option<bool>,
        cancelled: bool,
    ) -> Result<(), String> {
        let response = {
            let mut inner = self.inner.lock().unwrap();
            let Some(dlg) = inner.pending_dialogs.remove(dialog_id) else {
                return Err(format!("No pending dialog with id: {dialog_id}"));
            };
            inner.touch();
            inner.recompute_status();
            let mut resp = json!({ "type": "extension_ui_response", "id": dialog_id });
            let map = resp.as_object_mut().unwrap();
            if cancelled {
                map.insert("cancelled".to_owned(), Value::Bool(true));
            } else if dlg.method == "confirm" {
                map.insert("confirmed".to_owned(), Value::Bool(confirmed.unwrap_or(false)));
            } else {
                map.insert("value".to_owned(), Value::String(value.unwrap_or("").to_owned()));
            }
            resp
        };
        self.write_record(&response)?;
        (self.emit)(
            "ui_resolved",
            &self.session_key,
            json!({ "id": dialog_id, "cancelled": cancelled }),
        );
        self.emit_summary();
        Ok(())
    }

    pub fn auto_cancel_stale_dialogs(&self, max_age_ms: i64) -> usize {
        let now = now_ms();
        let (stale, events) = {
            let mut inner = self.inner.lock().unwrap();
            let stale_ids: Vec<(String, String, String)> = inner
                .pending_dialogs
                .iter()
                .filter(|(_, d)| now - d.created_at >= max_age_ms)
                .map(|(id, d)| (id.clone(), d.method.clone(), d.title.clone()))
                .collect();
            if stale_ids.is_empty() {
                return 0;
            }
            let mut evs = Vec::new();
            for (id, method, title) in &stale_ids {
                inner.pending_dialogs.remove(id);
                inner.auto_cancelled_dialogs += 1;
                evs.push(PendingEvent {
                    event_type: "ui_resolved",
                    payload: json!({ "id": id, "cancelled": true, "reason": "no_active_sidebar" }),
                });
                if let Some(run) = inner.active_run.as_mut() {
                    run.auto_cancelled_dialogs += 1;
                    run.interventions.push(InterventionRecord {
                        kind: "dialog_auto_cancelled".to_owned(),
                        timestamp: now,
                        detail: format!("{method}: {title} (auto-cancelled: no active sidebar)")
                            .chars()
                            .take(300)
                            .collect(),
                    });
                    evs.push(PendingEvent {
                        event_type: "interventions_updated",
                        payload: json!({ "interventions": run.interventions.clone() }),
                    });
                }
            }
            inner.recompute_status();
            (stale_ids, evs)
        };
        for (id, _, _) in &stale {
            let _ = self.write_record(&json!({ "type": "extension_ui_response", "id": id, "cancelled": true }));
        }
        let count = stale.len();
        self.flush_events(events, count > 0);
        count
    }

    pub fn wait_for_run(
        &self,
        run_id: Option<&str>,
        timeout_ms: u64,
        cancel: Option<&CancelToken>,
    ) -> Result<RunResult, String> {
        let target_id = {
            let inner = self.inner.lock().unwrap();
            if let Some(rid) = run_id {
                if let Some(r) = inner.active_run.as_ref().filter(|r| r.run_id == rid) {
                    if let Some(res) = &r.result {
                        return Ok(res.clone());
                    }
                    r.run_id.clone()
                } else if let Some(r) = inner.runs_by_id.get(rid) {
                    if let Some(res) = &r.result {
                        return Ok(res.clone());
                    }
                    r.run_id.clone()
                } else {
                    return Err(format!("Run not found: {rid}"));
                }
            } else if let Some(r) = &inner.active_run {
                r.run_id.clone()
            } else if let Some(r) = &inner.last_run {
                if let Some(res) = &r.result {
                    return Ok(res.clone());
                }
                return Err("No active or recent run for this session".to_owned());
            } else {
                return Err("No active or recent run for this session".to_owned());
            }
        };

        let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(1000));
        loop {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                return Err("pi_wait cancelled".to_owned());
            }
            {
                let inner = self.inner.lock().unwrap();
                if let Some(r) = inner.runs_by_id.get(&target_id) {
                    if let Some(res) = &r.result {
                        return Ok(res.clone());
                    }
                } else if !inner.active_run.as_ref().is_some_and(|r| r.run_id == target_id) {
                    return Err(format!("Run disappeared: {target_id}"));
                }
            }
            if Instant::now() >= deadline {
                let (git_before, cwd, partial) = {
                    let inner = self.inner.lock().unwrap();
                    let run = inner
                        .active_run
                        .as_ref()
                        .filter(|r| r.run_id == target_id)
                        .or_else(|| inner.runs_by_id.get(&target_id))
                        .ok_or_else(|| format!("Run not found: {target_id}"))?;
                    let text = run
                        .assistant_order
                        .iter()
                        .filter_map(|id| run.assistant_texts.get(id))
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("\n\n")
                        .trim()
                        .to_owned();
                    let mut touched: Vec<_> = run.touched_files.values().cloned().collect();
                    touched.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
                    (
                        run.git_before.clone(),
                        inner.cwd.clone(),
                        RunResult {
                            session_id: inner.session_id.clone(),
                            run_id: run.run_id.clone(),
                            cwd: inner.cwd.clone(),
                            mode: inner.mode,
                            status: "timeout".to_owned(),
                            text,
                            model: inner.model.clone(),
                            thinking_level: inner.thinking_level.clone(),
                            duration_ms: now_ms() - run.started_at,
                            decode_tps: None,
                            e2e_tps: None,
                            ttft_ms: None,
                            tool_count: run.tool_count,
                            tool_errors: run.tool_errors,
                            usage: diff_usage(&inner.stats.usage_totals(), &run.usage_start),
                            touched_files: touched,
                            git_summary: None,
                            interventions: run.interventions.clone(),
                            auto_cancelled_dialogs: run.auto_cancelled_dialogs,
                            warnings: (!inner.startup_warnings.is_empty()).then(|| inner.startup_warnings.clone()),
                            error_message: None,
                        },
                    )
                };
                let mut out = partial;
                if let Some(b) = git_before.as_ref() {
                    let gs = diff_git_snapshots(Some(b), &cwd);
                    if let Some(w) = gs.warning.clone() {
                        out.warnings.get_or_insert_with(Vec::new).push(w);
                    }
                    out.git_summary = Some(gs);
                }
                return Ok(out);
            }
            let _guard = cancel.map(|c| c.register_condvar(&self.run_notify.1));
            let guard = self.run_notify.0.lock().unwrap();
            if cancel.is_some_and(CancelToken::is_cancelled) {
                return Err("Cancelled".to_owned());
            }
            let remain = deadline.saturating_duration_since(Instant::now());
            let _ = self.run_notify.1.wait_timeout(guard, remain);
        }
    }

    pub fn get_status_snapshot(&self) -> SessionStatusSnapshot {
        let (active_git, last_git, cached, cwd, run_id_opt) = {
            let inner = self.inner.lock().unwrap();
            let active_git = inner.active_run.as_ref().and_then(|r| r.git_before.clone());
            let run_id_opt = inner.active_run.as_ref().map(|r| r.run_id.clone());
            let last_git = inner.last_run.as_ref().and_then(|r| r.git_summary.clone());
            let cached = inner.status_git_cache.clone();
            (active_git, last_git, cached, inner.cwd.clone(), run_id_opt)
        };

        let git_summary = if let (Some(before), Some(rid)) = (active_git, run_id_opt.clone()) {
            let now = now_ms();
            if let Some((crid, at, sum)) = cached {
                if crid == rid && now - at < STATUS_GIT_THROTTLE_MS {
                    sum
                } else {
                    let fresh = Some(diff_git_snapshots(Some(&before), &cwd));
                    self.inner.lock().unwrap().status_git_cache = Some((rid, now, fresh.clone()));
                    fresh
                }
            } else {
                let fresh = Some(diff_git_snapshots(Some(&before), &cwd));
                self.inner.lock().unwrap().status_git_cache = Some((rid, now, fresh.clone()));
                fresh
            }
        } else {
            last_git
        };

        let inner = self.inner.lock().unwrap();
        let ref_run = inner.active_run.as_ref().or(inner.last_run.as_ref());
        let latest_raw = ref_run
            .and_then(|r| r.assistant_order.last().and_then(|id| r.assistant_texts.get(id)).cloned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| extract_latest_assistant_text(&inner.items));
        let latest_preview = (!latest_raw.is_empty()).then(|| {
            latest_raw
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(400)
                .collect()
        });
        let mut warnings = inner.startup_warnings.clone();
        if let Some(w) = git_summary.as_ref().and_then(|g| g.warning.as_ref()) {
            if !warnings.contains(w) {
                warnings.push(w.clone());
            }
        }
        let mut touched: Vec<_> = ref_run
            .map_or(&inner.touched_files, |r| &r.touched_files)
            .values()
            .cloned()
            .collect();
        touched.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));

        SessionStatusSnapshot {
            session_key: inner.session_key.clone(),
            session_id: inner.session_id.clone(),
            title: inner.title(),
            cwd: inner.cwd.clone(),
            mode: inner.mode,
            model: inner.model.clone(),
            thinking_level: inner.thinking_level.clone(),
            status: inner.status,
            active_run_id: inner.active_run.as_ref().map(|r| r.run_id.clone()),
            elapsed_ms: inner.active_run.as_ref().map(|r| now_ms() - r.started_at),
            tool_count: ref_run.map_or(inner.stats.tool_count, |r| r.tool_count),
            tool_errors: ref_run.map_or(inner.stats.tool_errors, |r| r.tool_errors),
            latest_text_preview: latest_preview,
            pending_ui_count: inner.pending_dialogs.len(),
            auto_cancelled_dialogs: inner.auto_cancelled_dialogs,
            touched_files: touched,
            git_summary,
            warnings: (!warnings.is_empty()).then_some(warnings),
            last_error: inner.last_error.clone(),
            last_activity_at: inner.last_activity_at,
        }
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
