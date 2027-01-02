//! Model-visible (7) and app-only (4) tool handlers backed by Rust `RuntimeEngine`.

use crate::formatters::{format_run_text, format_status_text};
use crate::mcp::ui_actions::handle_ui_action;
use crate::mcp::{create_job_from_map, create_queue_from_map, GatewayState};
use crate::mcp_stdio::{opt_bool_or, opt_f64_or, tool_fail, tool_ok, trim_opt, RequestContext};
use crate::types::{expand_home, normalize_candidates, normalize_env_map, APP_DISPLAY_NAME};
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

fn normalize_candidates_from_args(args: &Map<String, Value>) -> Vec<Value> {
    let explicit = normalize_candidates(args.get("candidates"));
    if !explicit.is_empty() {
        return explicit;
    }
    let high_mem = opt_bool_or(args, "high_mem", false);
    if let Some(gpu) = trim_opt(args, "gpu") {
        let mut c = json!({ "gpu": gpu.to_uppercase() });
        if high_mem {
            c["highMem"] = json!(true);
        }
        return vec![c];
    }
    if let Some(tpu) = trim_opt(args, "tpu") {
        let mut c = json!({ "tpu": tpu.to_lowercase() });
        if high_mem {
            c["highMem"] = json!(true);
        }
        return vec![c];
    }
    Vec::new()
}

fn open_entrypoint(gw: &GatewayState, args: &Map<String, Value>) -> Result<Value, String> {
    let cands = normalize_candidates(args.get("candidates"));
    let profile = trim_opt(args, "profile");
    if !cands.is_empty() || profile.is_some() {
        let mut p = Map::new();
        if let Some(n) = trim_opt(args, "name") {
            p.insert("name".to_owned(), json!(n));
        }
        if let Some(prof) = profile {
            p.insert("profile".to_owned(), json!(prof));
        }
        if !cands.is_empty() {
            p.insert("candidates".to_owned(), Value::Array(cands));
        }
        if let Some(m) = trim_opt(args, "mode").filter(|s| s == "queue" || s == "fallback") {
            p.insert("mode".to_owned(), json!(m));
        }
        if let Some(v) = args.get("poll_interval_sec").and_then(Value::as_f64) {
            p.insert("pollIntervalSec".to_owned(), json!(v));
        }
        if let Some(v) = args.get("max_wait_min").and_then(Value::as_f64) {
            p.insert("maxWaitMin".to_owned(), json!(v));
        }
        let q = create_queue_from_map(&gw.engine, &p);
        let mut ov = gw.engine.get_overview(false);
        let qid = q.get("queueId").and_then(Value::as_str).unwrap_or("?");
        let qmode = q.get("mode").and_then(Value::as_str).unwrap_or("fallback");
        let qname = q.get("name").and_then(Value::as_str).unwrap_or("session");
        let labels = q
            .get("candidates")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|c| c.get("label").and_then(Value::as_str)).collect::<Vec<_>>().join(" -> "))
            .unwrap_or_default();
        if let Some(obj) = ov.as_object_mut() {
            obj.insert("focusSessionName".to_owned(), json!(qname));
            obj.insert("queueId".to_owned(), json!(qid));
        }
        return Ok(tool_ok(
            format!("Started Colab allocation queue {qid} ({qmode}) for '{qname}': {labels}."),
            Some(ov),
        ));
    }

    let ov = gw.engine.get_overview(false);
    let bal = if ov.get("usage").and_then(|u| u.get("ok")).and_then(Value::as_bool) == Some(true) {
        ov.get("usage")
            .and_then(|u| u.get("balance"))
            .and_then(Value::as_f64)
            .map(|b| format!("{b:.2} CCU"))
            .unwrap_or_else(|| "unavailable".to_owned())
    } else {
        "unavailable".to_owned()
    };
    let active = ov.get("sessions").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    let orphans = ov.get("orphans").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    let queues = ov
        .get("queues")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter(|q| matches!(q.get("status").and_then(Value::as_str), Some("running" | "paused_412"))).count())
        .unwrap_or(0);
    Ok(tool_ok(
        format!("{APP_DISPLAY_NAME} ready | balance={bal} | active={active} | orphans={orphans} | queues={queues}"),
        Some(ov),
    ))
}

fn handle_session(
    gw: &Arc<GatewayState>,
    args: &Map<String, Value>,
    ctx: &RequestContext,
) -> Result<Value, String> {
    let eng = &gw.engine;
    let action = trim_opt(args, "action").unwrap_or_default();
    match action.as_str() {
        "new" => {
            let profile = trim_opt(args, "profile");
            let mut candidates = normalize_candidates_from_args(args);
            if profile.is_none() && candidates.is_empty() {
                candidates.push(json!({ "cpu": true }));
            }
            let mut p = Map::new();
            if let Some(n) = trim_opt(args, "name").or_else(|| trim_opt(args, "session_name")) {
                p.insert("name".to_owned(), json!(n));
            }
            if let Some(prof) = profile {
                p.insert("profile".to_owned(), json!(prof));
            }
            if !candidates.is_empty() {
                p.insert("candidates".to_owned(), Value::Array(candidates));
            }
            if let Some(m) = trim_opt(args, "mode").filter(|s| s == "queue" || s == "fallback") {
                p.insert("mode".to_owned(), json!(m));
            }
            if let Some(v) = args.get("poll_interval_sec").and_then(Value::as_f64) {
                p.insert("pollIntervalSec".to_owned(), json!(v));
            }
            if let Some(v) = args.get("max_wait_min").and_then(Value::as_f64) {
                p.insert("maxWaitMin".to_owned(), json!(v));
            }
            let q = create_queue_from_map(eng, &p);
            let qid = q.get("queueId").and_then(Value::as_str).unwrap_or("?").to_owned();
            if opt_bool_or(args, "wait", false) {
                let dq = eng.queues.wait_for_terminal(&qid, Duration::from_secs(600), Some(&ctx.cancel))?;
                let mut ov = eng.get_overview(false);
                let status = dq.get("status").and_then(Value::as_str).unwrap_or("?");
                let alloc = dq.get("allocatedSession");
                let text = if status == "succeeded" && alloc.is_some_and(Value::is_object) {
                    let s = alloc.unwrap();
                    let hw = s.get("hardwareLabel").and_then(Value::as_str).unwrap_or("?");
                    let shape = s.get("shapeLabel").and_then(Value::as_str).unwrap_or("?");
                    let sname = s.get("name").and_then(Value::as_str).unwrap_or("?");
                    if let Some(obj) = ov.as_object_mut() {
                        obj.insert("focusSessionName".to_owned(), json!(sname));
                    }
                    format!("Allocated {hw} ({shape}) as '{sname}'.")
                } else {
                    let err = dq.get("error").and_then(Value::as_str).unwrap_or("");
                    format!("Queue {qid} ended with status={status}: {err}")
                };
                if let Some(obj) = ov.as_object_mut() {
                    obj.insert("queue".to_owned(), dq);
                }
                return Ok(tool_ok(text, Some(ov)));
            }
            let mut ov = eng.get_overview(false);
            let qname = q.get("name").and_then(Value::as_str).unwrap_or("session");
            let qmode = q.get("mode").and_then(Value::as_str).unwrap_or("fallback");
            let labels = q
                .get("candidates")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|c| c.get("label").and_then(Value::as_str)).collect::<Vec<_>>().join(" -> "))
                .unwrap_or_default();
            if let Some(obj) = ov.as_object_mut() {
                obj.insert("queueId".to_owned(), json!(qid));
                obj.insert("focusSessionName".to_owned(), json!(qname));
            }
            Ok(tool_ok(
                format!("Queued Colab allocation {qid} ({qmode}) for '{qname}': {labels}."),
                Some(ov),
            ))
        }
        "stop" => {
            if opt_bool_or(args, "all", false) {
                let res = eng.stop_all("agent_stop_all");
                let stopped: Vec<&str> = res.get("stopped").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                let errors: Vec<&str> = res.get("errors").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                let text = if res.get("ok").and_then(Value::as_bool) == Some(true) {
                    format!("Stopped {} runtime(s): {}.", stopped.len(), if stopped.is_empty() { "none".to_owned() } else { stopped.join(", ") })
                } else {
                    format!("Partial stop: stopped=[{}] errors=[{}].", stopped.join(", "), errors.join("; "))
                };
                return Ok(tool_ok(text, Some(res)));
            }
            let session_name = trim_opt(args, "session_name");
            let endpoint = trim_opt(args, "endpoint");
            if session_name.is_none() && endpoint.is_none() {
                return Ok(tool_fail("Provide session_name, endpoint, or all: true."));
            }
            let res = eng.stop_session(session_name.as_deref(), endpoint.as_deref(), "agent_stop");
            if res.get("ok").and_then(Value::as_bool) != Some(true) {
                return Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or("Failed to stop session.")));
            }
            let target = session_name.or(endpoint).unwrap_or_default();
            let text = if res.get("alreadyGone").and_then(Value::as_bool) == Some(true) {
                format!("Session '{target}' was already stopped.")
            } else {
                format!("Stopped '{target}'.")
            };
            Ok(tool_ok(text, Some(res)))
        }
        "interrupt" | "restart" => {
            let session_name = gw.resolve_session(trim_opt(args, "session_name").as_deref())?;
            let is_restart = action == "restart";
            let res = if is_restart {
                eng.backend.restart_kernel(&session_name)
            } else {
                eng.backend.interrupt(&session_name)
            };
            let label = if is_restart { "restart_kernel" } else { "interrupt" };
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(tool_ok(format!("{label} succeeded on '{session_name}'."), Some(res)))
            } else {
                Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or(&format!("{label} failed."))))
            }
        }
        "keepalive" => {
            let session_name = gw.resolve_session(trim_opt(args, "session_name").as_deref())?;
            let enabled = opt_bool_or(args, "enabled", false);
            let mode = trim_opt(args, "mode").filter(|m| m == "kernel" || m == "ssh");
            let ka = eng.keep_alive.configure(
                &session_name,
                enabled,
                mode.as_deref(),
                args.get("interval_min").and_then(Value::as_f64).map(|v| v.round() as i64),
                args.get("max_hours").and_then(Value::as_f64),
                args.get("stop_on_expire").and_then(Value::as_bool),
            );
            Ok(tool_ok(
                format!("Keep-alive updated for '{session_name}' (enabled={enabled})."),
                Some(json!({ "ok": true, "keepAlive": ka })),
            ))
        }
        "adopt" => {
            let explicit_ep = trim_opt(args, "endpoint");
            let ep = if let Some(e) = explicit_ep {
                e
            } else {
                let _ = eng.refresh_control_plane();
                let ov = eng.get_overview(false);
                let orphans = ov.get("orphans").and_then(Value::as_array).cloned().unwrap_or_default();
                match orphans.len() {
                    0 => return Ok(tool_fail("No unassigned browser runtimes detected to adopt.")),
                    1 => orphans[0]
                        .get("endpoint")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    _ => {
                        let list = orphans
                            .iter()
                            .filter_map(|o| o.get("endpoint").and_then(Value::as_str))
                            .collect::<Vec<_>>()
                            .join(", ");
                        return Ok(tool_fail(format!(
                            "Multiple unassigned runtimes found ({list}); pass endpoint explicitly."
                        )));
                    }
                }
            };
            let name = trim_opt(args, "name");
            let prof = eng.resolve_profile(trim_opt(args, "profile").as_deref());
            let res = eng.adopt_orphan_with_profile(&ep, name.as_deref(), prof.as_ref());
            if res.get("ok").and_then(Value::as_bool) != Some(true) {
                return Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or("Adopt failed.")));
            }
            let sname = res
                .get("session")
                .and_then(|s| s.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("session")
                .to_owned();
            let hw = res
                .get("session")
                .and_then(|s| s.get("hardwareLabel"))
                .and_then(Value::as_str)
                .unwrap_or("VM");
            let mut ov = eng.get_overview(false);
            if let Some(obj) = ov.as_object_mut() {
                obj.insert("focusSessionName".to_owned(), json!(sname));
                obj.insert("session".to_owned(), res.get("session").cloned().unwrap_or(Value::Null));
            }
            Ok(tool_ok(format!("Adopted {hw} runtime ({ep}) as '{sname}'."), Some(ov)))
        }
        "watch_web" => {
            if opt_bool_or(args, "cancel", false) {
                let w = eng.stop_web_watch();
                return Ok(tool_ok("Stopped Colab Web watch.", Some(json!({ "ok": true, "webWatch": w }))));
            }
            let name = trim_opt(args, "name");
            let profile = trim_opt(args, "profile");
            let timeout_sec = args.get("timeout_sec").and_then(Value::as_f64).map(|v| v.max(15.0) as u64);
            let w = eng.start_web_watch(name.as_deref(), profile.as_deref(), timeout_sec);
            let url = w.get("webUrl").and_then(Value::as_str).unwrap_or("https://colab.research.google.com/").to_owned();
            if opt_bool_or(args, "wait", false) {
                let wait_dur = Duration::from_secs(timeout_sec.unwrap_or(180).saturating_add(5));
                let final_w = eng.wait_web_watch(wait_dur, Some(&ctx.cancel))?;
                let status = final_w.get("status").and_then(Value::as_str).unwrap_or("?").to_owned();
                let mut ov = eng.get_overview(false);
                if status == "adopted" {
                    let adopted_meta = final_w.get("adoptedSession").filter(|v| v.is_object()).map(|sess| {
                        (
                            sess.get("name").and_then(Value::as_str).unwrap_or("session").to_owned(),
                            sess.get("hardwareLabel").and_then(Value::as_str).unwrap_or("VM").to_owned(),
                        )
                    });
                    if let Some((sname, hw)) = adopted_meta {
                        if let Some(obj) = ov.as_object_mut() {
                            obj.insert("focusSessionName".to_owned(), json!(sname));
                            obj.insert("webWatch".to_owned(), final_w);
                        }
                        return Ok(tool_ok(format!("Auto-adopted {hw} as '{sname}' from Colab Web."), Some(ov)));
                    }
                }
                if let Some(obj) = ov.as_object_mut() {
                    obj.insert("webWatch".to_owned(), final_w);
                }
                return Ok(tool_ok(format!("Web watch ended with status={status}."), Some(ov)));
            }
            Ok(tool_ok(
                format!("Watching Colab Web for new runtime ({url})."),
                Some(json!({ "ok": true, "webWatch": w })),
            ))
        }
        "rename" => {
            let old_name = gw.resolve_session(trim_opt(args, "session_name").or_else(|| trim_opt(args, "name")).as_deref())?;
            let Some(new_name) = trim_opt(args, "new_name") else {
                return Ok(tool_fail("new_name is required for action=rename."));
            };
            let res = eng.rename_session(&old_name, &new_name);
            if res.get("ok").and_then(Value::as_bool) != Some(true) {
                return Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or("Rename failed.")));
            }
            let actual = res.get("newName").and_then(Value::as_str).unwrap_or(&new_name);
            Ok(tool_ok(format!("Renamed session '{old_name}' -> '{actual}'."), Some(res)))
        }
        _ => Ok(tool_fail("action must be new, stop, interrupt, restart, keepalive, adopt, watch_web, or rename.")),
    }
}

fn handle_job(
    gw: &Arc<GatewayState>,
    args: &Map<String, Value>,
    ctx: &RequestContext,
) -> Result<Value, String> {
    let eng = &gw.engine;
    match trim_opt(args, "action").unwrap_or_default().as_str() {
        "run" => {
            let mut p = Map::new();
            for (src, dst) in [
                ("profile", "profile"),
                ("script_path", "scriptPath"),
                ("queue_mode", "queueMode"),
                ("session_name", "sessionName"),
            ] {
                if let Some(v) = trim_opt(args, src) {
                    p.insert(dst.to_owned(), json!(v));
                }
            }
            for (src, dst) in [("args", "args"), ("uploads", "uploads"), ("outputs", "outputs")] {
                if let Some(arr) = args.get(src).and_then(Value::as_array) {
                    p.insert(dst.to_owned(), Value::Array(arr.clone()));
                }
            }
            let cands = normalize_candidates(args.get("candidates"));
            if !cands.is_empty() {
                p.insert("candidates".to_owned(), Value::Array(cands));
            }
            if let Some(v) = args.get("poll_interval_sec").and_then(Value::as_f64) {
                p.insert("pollIntervalSec".to_owned(), json!(v));
            }
            if let Some(v) = args.get("max_wait_min").and_then(Value::as_f64) {
                p.insert("maxWaitMin".to_owned(), json!(v));
            }
            if let Some(env_map) = normalize_env_map(args.get("env_vars")) {
                p.insert("envVars".to_owned(), Value::Object(env_map));
            }
            p.insert("keep".to_owned(), json!(opt_bool_or(args, "keep", false)));
            p.insert("keepOnError".to_owned(), json!(opt_bool_or(args, "keep_on_error", false)));

            let job = create_job_from_map(eng, &p)?;
            let jid = job.get("jobId").and_then(Value::as_str).unwrap_or("?").to_owned();
            if opt_bool_or(args, "wait", false) {
                let dj = eng.jobs.wait_for_terminal(&jid, Duration::from_secs(900), Some(&ctx.cancel))?;
                let status = dj.get("status").and_then(Value::as_str).unwrap_or("?");
                let ec = dj.get("exitCode").and_then(Value::as_i64).map(|n| n.to_string()).unwrap_or_else(|| "-".to_owned());
                let files: Vec<&str> = dj.get("downloadedFiles").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                let files_part = if files.is_empty() { String::new() } else { format!(" files={}", files.join(",")) };
                let err_part = dj.get("error").and_then(Value::as_str).map(|e| format!(" error={e}")).unwrap_or_default();
                return Ok(tool_ok(format!("Job {jid} finished: status={status} exit={ec}{files_part}{err_part}."), Some(json!({ "job": dj }))));
            }
            let mut ov = eng.get_overview(false);
            let sp = job.get("scriptPath").and_then(Value::as_str).unwrap_or("").to_owned();
            if let Some(obj) = ov.as_object_mut() {
                obj.insert("job".to_owned(), job);
            }
            Ok(tool_ok(format!("Started headless job {jid} ({sp})."), Some(ov)))
        }
        "wait" => {
            let timeout_ms = (opt_f64_or(args, "timeout_sec", 600.0) * 1000.0).max(5_000.0) as u64;
            if let Some(run_id) = trim_opt(args, "run_id") {
                let res = gw.bus.wait_for_run(&run_id, timeout_ms, &ctx.cancel)?;
                return Ok(tool_ok(format_run_text(&res), Some(res)));
            }
            if let Some(queue_id) = trim_opt(args, "queue_id") {
                let q = eng.queues.wait_for_terminal(&queue_id, Duration::from_millis(timeout_ms), Some(&ctx.cancel))?;
                let status = q.get("status").and_then(Value::as_str).unwrap_or("?");
                let sess_part = q.get("allocatedSession").and_then(|s| s.get("name")).and_then(Value::as_str).map(|n| format!(" session='{n}'")).unwrap_or_default();
                let err_part = q.get("error").and_then(Value::as_str).map(|e| format!(" error={e}")).unwrap_or_default();
                return Ok(tool_ok(format!("Queue {queue_id} status={status}{sess_part}{err_part}"), Some(json!({ "queue": q }))));
            }
            if let Some(job_id) = trim_opt(args, "job_id") {
                let j = eng.jobs.wait_for_terminal(&job_id, Duration::from_millis(timeout_ms), Some(&ctx.cancel))?;
                let status = j.get("status").and_then(Value::as_str).unwrap_or("?");
                let ec = j.get("exitCode").and_then(Value::as_i64).map(|n| n.to_string()).unwrap_or_else(|| "-".to_owned());
                let files: Vec<&str> = j.get("downloadedFiles").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                let files_part = if files.is_empty() { String::new() } else { format!(" files={}", files.join(",")) };
                let err_part = j.get("error").and_then(Value::as_str).map(|e| format!(" error={e}")).unwrap_or_default();
                return Ok(tool_ok(format!("Job {job_id} status={status} exit={ec}{files_part}{err_part}"), Some(json!({ "job": j }))));
            }
            Ok(tool_fail("Provide one of run_id, queue_id, or job_id."))
        }
        _ => Ok(tool_fail("action must be run or wait.")),
    }
}

pub fn call_tool(
    gw: &Arc<GatewayState>,
    name: &str,
    args: &Map<String, Value>,
    ctx: &RequestContext,
) -> Result<Value, String> {
    let eng = &gw.engine;
    match name {
        "colab_slide" => open_entrypoint(gw, args),
        "colab_status" => {
            if args.get("refresh").and_then(Value::as_bool) != Some(false) {
                let _ = eng.refresh_control_plane();
            }
            if opt_bool_or(args, "probe", false) {
                eng.probe_all_sessions();
            }
            let ov = eng.get_overview(false);
            let filter = trim_opt(args, "session_name");
            Ok(tool_ok(format_status_text(&ov, filter.as_deref()), Some(ov)))
        }
        "colab_session" => handle_session(gw, args, ctx),
        "colab_exec" => {
            let code = trim_opt(args, "code");
            let file_path = trim_opt(args, "file_path");
            if code.is_none() && file_path.is_none() {
                return Ok(tool_fail("Provide code or file_path."));
            }
            let session_name = gw.resolve_session(trim_opt(args, "session_name").as_deref())?;
            let run_id = gw.next_run_id("run");
            let timeout_sec = args.get("timeout_sec").and_then(Value::as_f64).filter(|v| v.is_finite());
            let output_nb = args.get("output_notebook").and_then(Value::as_bool) != Some(false);
            let fp_str = file_path.map(|fp| expand_home(&fp).to_string_lossy().into_owned());
            let argv = args.get("argv").and_then(Value::as_array).map(|a| {
                a.iter().map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string())).collect::<Vec<_>>()
            });
            let env_vars = normalize_env_map(args.get("env_vars"));

            if opt_bool_or(args, "wait", false) {
                let res = eng.execute_run(&session_name, Some(&run_id), code.as_deref(), fp_str.as_deref(), None, argv, env_vars, "agent", timeout_sec, output_nb, true, Some(&ctx.cancel));
                gw.bus.record_run_result(res.clone());
                return Ok(tool_ok(format_run_text(&res), Some(res)));
            }
            let gw_bg = Arc::clone(gw);
            let sn = session_name.clone();
            let rid = run_id.clone();
            thread::spawn(move || {
                let res = gw_bg.engine.execute_run(&sn, Some(&rid), code.as_deref(), fp_str.as_deref(), None, argv, env_vars, "agent", timeout_sec, output_nb, true, None);
                gw_bg.bus.record_run_result(res);
            });
            let mut ov = eng.get_overview(false);
            if let Some(obj) = ov.as_object_mut() {
                obj.insert("focusSessionName".to_owned(), json!(session_name));
                obj.insert("runId".to_owned(), json!(run_id));
                obj.insert("sessionName".to_owned(), json!(session_name));
            }
            Ok(tool_ok(
                format!("Submitted execution runId={run_id} on '{session_name}'. Call colab_job(action=\"wait\", run_id=\"{run_id}\") for final result."),
                Some(ov),
            ))
        }
        "colab_job" => handle_job(gw, args, ctx),
        "colab_files" => {
            let session_name = gw.resolve_session(trim_opt(args, "session_name").as_deref())?;
            let action = trim_opt(args, "action").unwrap_or_else(|| "ls".to_owned());
            if action == "export_log" {
                let output_path = trim_opt(args, "output_path").ok_or("output_path is required")?;
                let lines = args.get("lines").and_then(Value::as_f64).map(|v| v.max(1.0) as usize);
                let event_type = trim_opt(args, "event_type");
                let res = eng.export_log(&session_name, &output_path, lines, event_type.as_deref());
                if res.get("ok").and_then(Value::as_bool) != Some(true) {
                    return Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or("export_log failed.")));
                }
                let count = res.get("count").and_then(Value::as_u64).unwrap_or(0);
                let out_p = res.get("path").and_then(Value::as_str).unwrap_or(&output_path);
                return Ok(tool_ok(format!("Exported {count} events -> {out_p}"), Some(res)));
            }
            let local_path = trim_opt(args, "local_path");
            if (action == "upload" || action == "download") && local_path.is_none() {
                return Ok(tool_fail(format!("local_path is required for '{action}'.")));
            }
            if action == "rm" && trim_opt(args, "remote_path").or_else(|| trim_opt(args, "path")).is_none() {
                return Ok(tool_fail("remote_path is required for 'rm'."));
            }
            if action == "upload" {
                if let Some(ref lp) = local_path {
                    let expanded = expand_home(lp);
                    if !expanded.exists() {
                        return Ok(tool_fail(format!("Local file not found: {}", expanded.display())));
                    }
                }
            }
            let mut p = Map::new();
            if let Some(v) = trim_opt(args, "path") {
                p.insert("path".to_owned(), json!(v));
            }
            if let Some(v) = local_path {
                p.insert("localPath".to_owned(), json!(v));
            }
            if let Some(v) = trim_opt(args, "remote_path").or_else(|| trim_opt(args, "path")) {
                p.insert("remotePath".to_owned(), json!(v));
            }
            p.insert("tarGz".to_owned(), json!(opt_bool_or(args, "tar_gz", false)));
            let res = eng.files_op(&action, &session_name, &p);
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(tool_ok(format!("files {action} OK"), Some(res)))
            } else {
                Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or(&format!("files {action} failed."))))
            }
        }
        "colab_profile" => match trim_opt(args, "action").unwrap_or_default().as_str() {
            "list" => {
                let profiles = eng.list_profiles();
                let text = if profiles.is_empty() {
                    "No saved profiles.".to_owned()
                } else {
                    profiles
                        .iter()
                        .map(|p| {
                            format!(
                                "- {} ({})",
                                p.get("name").and_then(Value::as_str).unwrap_or("?"),
                                p.get("mode").and_then(Value::as_str).unwrap_or("fallback")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                Ok(tool_ok(text, Some(json!({ "ok": true, "profiles": profiles }))))
            }
            "save" => {
                let Some(prof_obj) = args.get("profile").and_then(Value::as_object) else {
                    return Ok(tool_fail("profile object is required."));
                };
                let prof = eng.upsert_profile(prof_obj)?;
                let pname = prof.get("name").and_then(Value::as_str).unwrap_or("?");
                Ok(tool_ok(format!("Saved profile '{pname}'."), Some(json!({ "ok": true, "profile": prof }))))
            }
            "delete" => {
                let Some(id) = trim_opt(args, "id") else {
                    return Ok(tool_fail("id or name is required."));
                };
                let ok = eng.delete_profile(&id);
                if ok {
                    Ok(tool_ok(format!("Deleted profile '{id}'."), Some(json!({ "ok": true }))))
                } else {
                    Ok(tool_fail(format!("Profile '{id}' not found.")))
                }
            }
            _ => Ok(tool_fail("action must be list, save, or delete.")),
        },
        "ui_poll_events" => {
            eng.touch_viewer();
            let cursor = opt_f64_or(args, "cursor", 0.0).max(0.0) as u64;
            let wait_ms = opt_f64_or(args, "waitMs", 10_000.0).max(0.0) as u64;
            let epoch = trim_opt(args, "epoch");
            Ok(tool_ok(
                "ok",
                Some(gw.bus.poll_with_epoch(cursor, epoch.as_deref(), wait_ms, &ctx.cancel)),
            ))
        }
        "ui_overview" => {
            let refresh = opt_bool_or(args, "refresh", false);
            let non_blocking = opt_bool_or(args, "nonBlocking", false);
            let ov = if refresh && non_blocking {
                eng.trigger_background_refresh();
                let mut cached = eng.get_overview(false);
                cached["refreshing"] = json!(true);
                cached
            } else {
                eng.get_overview(refresh)
            };
            Ok(tool_ok("ok", Some(ov)))
        }
        "ui_session_detail" => {
            let sname = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            if !gw.bus.has_console_history(&sname) {
                let events = eng
                    .backend
                    .get_history(&sname, 60)
                    .get("events")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                gw.bus.seed_session_history(&sname, &events);
            }
            let session = eng.get_session(&sname).unwrap_or(Value::Null);
            let items = gw.bus.get_console_items(&sname);
            Ok(tool_ok("ok", Some(json!({ "session": session, "items": items }))))
        }
        "ui_action" => handle_ui_action(gw, args, ctx),
        other => Err(format!("Unknown tool: {other}")),
    }
}
