//! Process spawning, stdin framing, and state/model synchronization for `pi --mode rpc`.

use super::*;

impl PiRpcSession {
    pub(super) fn write_record(&self, obj: &Value) -> Result<(), String> {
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

    pub(super) fn send_command(&self, mut cmd: Value, timeout_ms: u64, explicit_id: Option<String>) -> Result<Value, String> {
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

    pub(super) fn apply_state_data(&self, data: &Value) {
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

    pub(super) fn apply_thinking_fallback(inner: &mut SessionInner) {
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

}
