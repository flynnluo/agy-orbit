//! Stdout RPC event dispatch, run settlement, exit handling, and shutdown.

use super::*;

impl PiRpcSession {
    pub(super) fn handle_stdout_line(self: &Arc<Self>, line: &str) {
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

    pub(super) fn settle_run(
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


    pub(super) fn wait_and_handle_exit(&self) {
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
