//! Extension UI dialogs, run completion waiters, and live status snapshots.

use super::*;

impl PiRpcSession {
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

}
