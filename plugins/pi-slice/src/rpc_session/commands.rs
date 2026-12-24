//! Session command methods: prompt, steer, follow-up, model, thinking, compact, bash.

use super::*;

impl PiRpcSession {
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

}
