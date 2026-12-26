//! App-only `ui_action` handlers executing directly against the Rust `RuntimeEngine`.

use crate::mcp::{create_job_from_map, create_queue_from_map, GatewayState};
use crate::mcp_stdio::{opt_bool_or, tool_fail, tool_ok, trim_opt, RequestContext};
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::thread;

pub fn handle_ui_action(
    gw: &Arc<GatewayState>,
    args: &Map<String, Value>,
    ctx: &RequestContext,
) -> Result<Value, String> {
    let action = trim_opt(args, "action").ok_or("Missing action for ui_action")?;
    let eng = &gw.engine;
    match action.as_str() {
        "execute" => {
            let session_name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let code = args.get("code").and_then(Value::as_str).ok_or("code is required")?.to_owned();
            let run_id = gw.next_run_id("run");
            let gw_bg = Arc::clone(gw);
            let sn = session_name.clone();
            let rid = run_id.clone();
            let cancel = gw.bg_cancel.clone();
            let _ = thread::Builder::new().name(format!("cs-ui-exec-{rid}")).spawn(move || {
                let res = gw_bg.engine.execute_run(&sn, Some(&rid), Some(&code), None, None, None, None, "sidebar", None, true, true, Some(&cancel));
                gw_bg.bus.record_run_result(res);
            });
            Ok(tool_ok("started", Some(json!({ "runId": run_id, "sessionName": session_name }))))
        }
        "interrupt" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            Ok(tool_ok("ok", Some(eng.backend.interrupt(&name))))
        }
        "restart_kernel" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            Ok(tool_ok("ok", Some(eng.backend.restart_kernel(&name))))
        }
        "stop" => {
            let name = trim_opt(args, "sessionName");
            let ep = trim_opt(args, "endpoint");
            let res = eng.stop_session(name.as_deref(), ep.as_deref(), "ui_stop");
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(tool_ok("ok", Some(res)))
            } else {
                Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or("Stop failed.")))
            }
        }
        "stop_all" => Ok(tool_ok("ok", Some(eng.stop_all("ui_stop_all")))),
        "adopt_orphan" => {
            let ep = trim_opt(args, "endpoint").ok_or("endpoint is required")?;
            let name = trim_opt(args, "name");
            let prof = eng.resolve_profile(trim_opt(args, "profile").as_deref());
            let res = eng.adopt_orphan_with_profile(&ep, name.as_deref(), prof.as_ref());
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(tool_ok("ok", Some(res)))
            } else {
                Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or("Adopt failed.")))
            }
        }
        "web_watch_start" => {
            let name = trim_opt(args, "name");
            let profile = trim_opt(args, "profile");
            let timeout_sec = args.get("timeoutSec").and_then(Value::as_f64).map(|v| v.max(15.0) as u64);
            let w = eng.start_web_watch(name.as_deref(), profile.as_deref(), timeout_sec);
            Ok(tool_ok("ok", Some(json!({ "ok": true, "webWatch": w }))))
        }
        "web_watch_stop" => {
            let w = eng.stop_web_watch();
            Ok(tool_ok("ok", Some(json!({ "ok": true, "webWatch": w }))))
        }
        "rename_session" => {
            let old_name = trim_opt(args, "oldName").ok_or("oldName is required")?;
            let new_name = trim_opt(args, "newName").ok_or("newName is required")?;
            let res = eng.rename_session(&old_name, &new_name);
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(tool_ok("ok", Some(res)))
            } else {
                Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or("Rename failed.")))
            }
        }
        "clear_console" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            gw.bus.clear_console(&name);
            Ok(tool_ok("ok", Some(json!({ "ok": true }))))
        }
        "queue_create" => {
            let q = create_queue_from_map(eng, args);
            Ok(tool_ok("ok", Some(json!({ "ok": true, "queue": q }))))
        }
        "queue_resume" => {
            let qid = trim_opt(args, "queueId").ok_or("queueId is required")?;
            let q = eng.queues.resume(&qid);
            Ok(tool_ok("ok", Some(json!({ "ok": q.is_some(), "queue": q }))))
        }
        "queue_cancel" => {
            let qid = trim_opt(args, "queueId").ok_or("queueId is required")?;
            Ok(tool_ok("ok", Some(json!({ "ok": eng.queues.cancel(&qid, None) }))))
        }
        "keepalive_update" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let ka = eng.keep_alive.configure(
                &name,
                opt_bool_or(args, "enabled", false),
                trim_opt(args, "mode").as_deref(),
                args.get("intervalMin").and_then(Value::as_f64).map(|v| v.round() as i64),
                args.get("maxHours").and_then(Value::as_f64),
                args.get("stopOnExpire").and_then(Value::as_bool),
            );
            Ok(tool_ok("ok", Some(json!({ "ok": true, "keepAlive": ka }))))
        }
        "probe_now" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            Ok(tool_ok("ok", Some(eng.probe_session(&name))))
        }
        "job_create" => {
            let job = create_job_from_map(eng, args)?;
            Ok(tool_ok("ok", Some(json!({ "ok": true, "job": job }))))
        }
        "job_cancel" => {
            let jid = trim_opt(args, "jobId").ok_or("jobId is required")?;
            Ok(tool_ok("ok", Some(json!({ "ok": eng.jobs.cancel(&jid) }))))
        }
        "job_dismiss_cleanup" => {
            let jid = trim_opt(args, "jobId").ok_or("jobId is required")?;
            Ok(tool_ok("ok", Some(json!({ "ok": eng.jobs.dismiss_cleanup(&jid) }))))
        }
        "files_op" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let file_action = trim_opt(args, "fileAction").ok_or("fileAction is required")?;
            let res = eng.files_op(&file_action, &name, args);
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(tool_ok("ok", Some(res)))
            } else {
                Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or("File op failed.")))
            }
        }
        "get_url" => {
            let name = trim_opt(args, "sessionName");
            let ep = trim_opt(args, "endpoint");
            Ok(tool_ok("ok", Some(eng.backend.get_web_url(name.as_deref(), ep.as_deref()))))
        }
        "settings_update" => {
            let empty = Map::new();
            let patch = args.get("patch").and_then(Value::as_object).unwrap_or(&empty);
            let res = eng.update_settings(patch);
            Ok(tool_ok("ok", Some(json!({ "settings": res }))))
        }
        "diagnostics_refresh" => {
            let check = args.get("checkTokenInfo").and_then(Value::as_bool).unwrap_or(true);
            Ok(tool_ok("ok", Some(eng.refresh_diagnostics(check))))
        }
        "profile_upsert" => {
            let prof_obj = args
                .get("profile")
                .and_then(Value::as_object)
                .ok_or("profile is required")?;
            let prof = eng.upsert_profile(prof_obj)?;
            Ok(tool_ok("ok", Some(json!({ "ok": true, "profile": prof }))))
        }
        "profile_delete" => {
            let id = trim_opt(args, "id").ok_or("id is required")?;
            Ok(tool_ok("ok", Some(json!({ "ok": eng.delete_profile(&id) }))))
        }
        "notebook_open" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let location = trim_opt(args, "location").unwrap_or_else(|| "scratch".to_owned());
            let path = trim_opt(args, "path");
            let res = eng.notebook_open(&name, &location, path.as_deref());
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(tool_ok("ok", Some(res)))
            } else {
                Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or("Failed to open notebook.")))
            }
        }
        "notebook_save" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let location = trim_opt(args, "location").ok_or("location is required")?;
            let path = trim_opt(args, "path").ok_or("path is required")?;
            let notebook = args.get("notebook").ok_or("notebook is required")?;
            let expected_hash = trim_opt(args, "expectedHash");
            let force = opt_bool_or(args, "force", false);
            let res = eng.notebook_save(&name, &location, &path, notebook, expected_hash.as_deref(), force);
            if res.get("ok").and_then(Value::as_bool) == Some(true)
                || res.get("conflict").and_then(Value::as_bool) == Some(true)
            {
                Ok(tool_ok("ok", Some(res)))
            } else {
                Ok(tool_fail(res.get("error").and_then(Value::as_str).unwrap_or("Failed to save notebook.")))
            }
        }
        "notebook_run_cell" => {
            let name = trim_opt(args, "sessionName").ok_or("sessionName is required")?;
            let cell_id = trim_opt(args, "cellId").ok_or("cellId is required")?;
            let code = args.get("code").and_then(Value::as_str).ok_or("code is required")?.to_owned();
            let run_id = gw.next_run_id("cell");
            let res = eng.execute_run(&name, Some(&run_id), Some(&code), None, Some(&cell_id), None, None, "sidebar", None, true, true, Some(&ctx.cancel));
            gw.bus.record_run_result(res.clone());
            let is_ok = res.get("ok").and_then(Value::as_bool).unwrap_or(false);
            Ok(tool_ok(
                if is_ok { "ok" } else { "error" },
                Some(json!({
                    "ok": is_ok,
                    "runId": res.get("runId").cloned().unwrap_or(Value::Null),
                    "cellId": cell_id,
                    "executionCount": res.get("executionCount").cloned().unwrap_or(Value::Null),
                    "exitCode": res.get("exitCode").cloned().unwrap_or(json!(0)),
                    "durationMs": res.get("durationMs").cloned().unwrap_or(json!(0)),
                    "outputs": res.get("outputs").cloned().unwrap_or_else(|| json!([])),
                    "error": res.get("error").cloned().unwrap_or(Value::Null),
                })),
            ))
        }
        other => Err(format!("Unknown ui_action: {other}")),
    }
}
