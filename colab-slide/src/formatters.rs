//! Text formatters for model-visible Colab Slide tool responses.

use crate::types::now_ms;
use serde_json::Value;

pub fn format_run_text(r: &Value) -> String {
    let ok = r.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let session = r.get("sessionName").and_then(Value::as_str).unwrap_or("-");
    let run_id = r.get("runId").and_then(Value::as_str).unwrap_or("-");
    let exit_code = r.get("exitCode").and_then(Value::as_i64).unwrap_or(-1);
    let dur_s = r.get("durationMs").and_then(Value::as_f64).unwrap_or(0.0) / 1000.0;

    let mut lines = vec![format!(
        "Colab execution {} | session={session} | runId={run_id} | exit={exit_code} | {dur_s:.1}s",
        if ok { "OK" } else { "FAILED" }
    )];

    if let Some(stdout) = r.get("stdout").and_then(Value::as_str) {
        if !stdout.trim().is_empty() {
            lines.push(String::new());
            lines.push(stdout.trim_end().to_owned());
        }
    }
    if let Some(stderr) = r.get("stderr").and_then(Value::as_str) {
        if !stderr.trim().is_empty() {
            lines.push(String::new());
            lines.push("[stderr]".to_owned());
            lines.push(stderr.trim_end().to_owned());
        }
    }
    let errors = r.get("errors").and_then(Value::as_array);
    let has_errors = errors.is_some_and(|e| !e.is_empty());
    if let Some(errs) = errors {
        if !errs.is_empty() {
            lines.push(String::new());
            lines.push("[errors]".to_owned());
            for e in errs {
                let tb = e
                    .get("traceback")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("")
                    })
                    .filter(|s| !s.is_empty());
                if let Some(tb_str) = tb {
                    lines.push(tb_str.trim_end().to_owned());
                } else {
                    let ename = e.get("ename").and_then(Value::as_str).unwrap_or("Error");
                    let evalue = e.get("evalue").and_then(Value::as_str).unwrap_or("");
                    lines.push(format!("{ename}: {evalue}").trim_end().to_owned());
                }
            }
        }
    }
    if let Some(imgs) = r.get("savedImages").and_then(Value::as_array) {
        let joined: Vec<&str> = imgs.iter().filter_map(Value::as_str).collect();
        if !joined.is_empty() {
            lines.push(String::new());
            lines.push(format!("Saved images: {}", joined.join(", ")));
        }
    }
    if let Some(nb) = r.get("outputNotebook").and_then(Value::as_str) {
        if !nb.is_empty() {
            lines.push(format!("Output notebook: {nb}"));
        }
    }
    if !has_errors {
        if let Some(err) = r.get("error").and_then(Value::as_str) {
            if !err.is_empty() {
                lines.push(String::new());
                lines.push(format!("Error: {err}"));
            }
        }
    }
    lines.join("\n")
}

pub fn format_queue_candidates_summary(q: &Value) -> String {
    let Some(cands) = q.get("candidates").and_then(Value::as_array) else {
        return String::new();
    };
    cands
        .iter()
        .map(|c| {
            let label = c.get("label").and_then(Value::as_str).unwrap_or("?");
            let status = c.get("status").and_then(Value::as_str).unwrap_or("pending");
            let mut meta = Vec::new();
            let attempts = c.get("attempts").and_then(Value::as_u64).unwrap_or(0);
            if attempts > 0 {
                meta.push(format!("#{attempts}"));
            }
            if let Some(http) = c.get("httpStatus").and_then(Value::as_u64) {
                if http > 0 {
                    meta.push(format!("HTTP {http}"));
                }
            }
            if let Some(ms) = c.get("durationMs").and_then(Value::as_f64) {
                meta.push(format!("{:.1}s", ms / 1000.0));
            }
            if meta.is_empty() {
                format!("{label}={status}")
            } else {
                format!("{label}={status}({})", meta.join(","))
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn format_session_line(s: &Value) -> String {
    let is_orphan = s.get("isOrphan").and_then(Value::as_bool).unwrap_or(false);
    let endpoint = s.get("endpoint").and_then(Value::as_str).unwrap_or("");
    let name = s.get("name").and_then(Value::as_str).unwrap_or("");
    let hw = s.get("hardwareLabel").and_then(Value::as_str).unwrap_or("CPU");
    let shape = s.get("shapeLabel").and_then(Value::as_str).unwrap_or("Standard");
    let status = s.get("status").and_then(Value::as_str).unwrap_or("idle");

    let mut parts = vec![
        if is_orphan {
            format!("[?] {endpoint}")
        } else {
            name.to_owned()
        },
        format!("{hw} ({shape})"),
        format!("status={status}"),
    ];
    if let Some(running) = s.get("running").and_then(Value::as_str) {
        if !running.is_empty() {
            parts.push(format!("running={running}"));
        }
    }
    if let Some(ka) = s.get("keepAlive") {
        if ka.get("enabled").and_then(Value::as_bool) == Some(true) {
            let mode = ka.get("mode").and_then(Value::as_str).unwrap_or("kernel");
            let iv = ka.get("intervalMin").and_then(Value::as_u64).unwrap_or(10);
            parts.push(format!("keepalive={mode}/{iv}m"));
        }
    }
    if let Some(probe) = s.get("probe") {
        if probe.get("ok").and_then(Value::as_bool) == Some(true) {
            if let Some(metrics) = probe.get("metrics") {
                if let Some(gpu) = metrics.get("gpu").filter(|v| v.is_object()) {
                    let gname = gpu.get("name").and_then(Value::as_str).unwrap_or("GPU");
                    let used = gpu.get("vramUsedMb").and_then(Value::as_f64).unwrap_or(0.0).round();
                    let total = gpu.get("vramTotalMb").and_then(Value::as_f64).unwrap_or(0.0).round();
                    let util = gpu.get("utilPct").and_then(Value::as_f64).unwrap_or(0.0);
                    parts.push(format!("gpu={gname} {used:.0}/{total:.0}MB {util:.0}%"));
                }
                if let Some(ram) = metrics.get("ram").filter(|v| v.is_object()) {
                    let used = ram.get("usedMb").and_then(Value::as_f64).unwrap_or(0.0) / 1024.0;
                    let total = ram.get("totalMb").and_then(Value::as_f64).unwrap_or(0.0) / 1024.0;
                    parts.push(format!("ram={used:.1}/{total:.1}GB"));
                }
            }
        }
    }
    if let Some(url) = s.get("webUrl").and_then(Value::as_str).filter(|u| !u.is_empty()) {
        parts.push(format!("url={url}"));
    }
    format!("- {}", parts.join(" | "))
}

pub fn format_status_text(ov: &Value, filter_name: Option<&str>) -> String {
    let sessions = ov.get("sessions").and_then(Value::as_array);
    let empty: Vec<Value> = Vec::new();
    let all_sessions = sessions.unwrap_or(&empty);
    let shown: Vec<&Value> = match filter_name {
        Some(f) => all_sessions
            .iter()
            .filter(|s| s.get("name").and_then(Value::as_str) == Some(f))
            .collect(),
        None => all_sessions.iter().collect(),
    };

    let mut lines = Vec::new();
    let usage = ov.get("usage");
    if usage.and_then(|u| u.get("ok")).and_then(Value::as_bool) == Some(true) {
        let u = usage.unwrap();
        let bal = u.get("balance").and_then(Value::as_f64).unwrap_or(0.0);
        let rate = u.get("rateHourly").and_then(Value::as_f64).unwrap_or(0.0);
        let est = match u.get("estimatedHours").and_then(Value::as_f64) {
            Some(h) => format!("{h:.1}h"),
            None => "∞".to_owned(),
        };
        let count = u.get("assignmentsCount").and_then(Value::as_u64).unwrap_or(0);
        lines.push(format!(
            "CCU balance: {bal:.2} | Rate: {rate:.2}/hr | Est remaining: {est} | Active assignments: {count}"
        ));
        let gpus: Vec<&str> = u
            .get("eligibleGpus")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let tpus: Vec<&str> = u
            .get("eligibleTpus")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if !gpus.is_empty() || !tpus.is_empty() {
            lines.push(format!(
                "Eligible: GPUs=[{}] | TPUs=[{}]",
                gpus.join(", "),
                tpus.join(", ")
            ));
        }
    } else {
        let err = usage
            .and_then(|u| u.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        lines.push(format!("CCU usage unavailable: {err}"));
    }

    lines.push(String::new());
    lines.push(format!("Sessions ({}):", shown.len()));
    for s in shown {
        lines.push(format_session_line(s));
    }

    if filter_name.is_none() {
        if let Some(orphans) = ov.get("orphans").and_then(Value::as_array) {
            if !orphans.is_empty() {
                lines.push(String::new());
                lines.push(format!("Orphan server assignments ({}):", orphans.len()));
                for o in orphans {
                    lines.push(format_session_line(o));
                }
            }
        }
    }

    let queues = ov.get("queues").and_then(Value::as_array).unwrap_or(&empty);
    let active_q: Vec<&Value> = queues
        .iter()
        .filter(|q| {
            matches!(
                q.get("status").and_then(Value::as_str),
                Some("queued" | "running" | "paused_412")
            )
        })
        .collect();
    if !active_q.is_empty() {
        let now = now_ms() as f64;
        lines.push(String::new());
        lines.push(format!("Active queues ({}):", active_q.len()));
        for q in active_q {
            let qid = q.get("queueId").and_then(Value::as_str).unwrap_or("?");
            let name = q.get("name").and_then(Value::as_str).unwrap_or("?");
            let mode = q.get("mode").and_then(Value::as_str).unwrap_or("fallback");
            let status = q.get("status").and_then(Value::as_str).unwrap_or("running");
            let round = q.get("round").and_then(Value::as_u64).unwrap_or(1);
            let next_in = q
                .get("nextAttemptAt")
                .and_then(Value::as_f64)
                .map(|ts| format!(" | next={}s", ((ts - now) / 1000.0).round().max(0.0) as u64))
                .unwrap_or_default();
            lines.push(format!(
                "- {qid} | name={name} | mode={mode} | status={status} | r{round}{next_in} | {}",
                format_queue_candidates_summary(q)
            ));
        }
    }

    let recent_q: Vec<&Value> = queues
        .iter()
        .filter(|q| {
            matches!(
                q.get("status").and_then(Value::as_str),
                Some("succeeded" | "failed" | "cancelled")
            )
        })
        .take(3)
        .collect();
    if !recent_q.is_empty() {
        lines.push(String::new());
        lines.push(format!("Recent finished queues ({}):", recent_q.len()));
        for q in recent_q {
            let qid = q.get("queueId").and_then(Value::as_str).unwrap_or("?");
            let name = q.get("name").and_then(Value::as_str).unwrap_or("?");
            let status = q.get("status").and_then(Value::as_str).unwrap_or("?");
            let round = q.get("round").and_then(Value::as_u64).unwrap_or(1);
            let unwind = if q.get("cancellingInFlight").and_then(Value::as_bool) == Some(true) {
                " | unwinding=true"
            } else {
                ""
            };
            lines.push(format!(
                "- {qid} | name={name} | status={status} | r{round}{unwind} | {}",
                format_queue_candidates_summary(q)
            ));
        }
    }

    if filter_name.is_none() {
        if let Some(profiles) = ov.get("profiles").and_then(Value::as_array) {
            if !profiles.is_empty() {
                let names: Vec<&str> = profiles
                    .iter()
                    .filter_map(|p| p.get("name").and_then(Value::as_str))
                    .collect();
                lines.push(String::new());
                lines.push(format!("Profiles ({}): {}", names.len(), names.join(", ")));
            }
        }
    }

    if let Some(cleanup) = ov.get("pendingCleanupJobs").and_then(Value::as_array) {
        if !cleanup.is_empty() {
            let items: Vec<String> = cleanup
                .iter()
                .map(|j| {
                    format!(
                        "{}({})",
                        j.get("jobId").and_then(Value::as_str).unwrap_or("?"),
                        j.get("endpoint").and_then(Value::as_str).unwrap_or("?")
                    )
                })
                .collect();
            lines.push(String::new());
            lines.push(format!("Pending cleanup VMs: {}", items.join(", ")));
        }
    }

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_status_overview_cleanly() {
        let ov = json!({
            "usage": { "ok": true, "balance": 42.5, "rateHourly": 1.25, "estimatedHours": 34.0, "assignmentsCount": 1, "eligibleGpus": ["L4", "T4"] },
            "sessions": [{ "name": "s1", "endpoint": "ep1", "hardwareLabel": "L4", "shapeLabel": "Standard", "status": "idle", "isOrphan": false }],
            "orphans": [{ "name": "", "endpoint": "ep9", "hardwareLabel": "T4", "shapeLabel": "Standard", "status": "idle", "isOrphan": true }],
            "queues": [{ "queueId": "q1", "name": "job", "mode": "fallback", "status": "running", "round": 1, "candidates": [{ "label": "A100", "status": "trying", "attempts": 1 }] }],
            "profiles": [{ "name": "fast-l4" }],
            "pendingCleanupJobs": [{ "jobId": "j1", "endpoint": "ep2" }]
        });
        let text = format_status_text(&ov, None);
        assert!(text.contains("CCU balance: 42.50"));
        assert!(text.contains("Eligible: GPUs=[L4, T4]"));
        assert!(text.contains("- s1 | L4 (Standard) | status=idle"));
        assert!(text.contains("[?] ep9"));
        assert!(text.contains("A100=trying(#1)"));
        assert!(text.contains("Profiles (1): fast-l4"));
        assert!(text.contains("Pending cleanup VMs: j1(ep2)"));
    }

    #[test]
    fn formats_run_text_with_stdout_and_error() {
        let r = json!({
            "ok": false,
            "sessionName": "s1",
            "runId": "r1",
            "exitCode": 1,
            "durationMs": 2500,
            "stdout": "hello\n",
            "stderr": "warn\n",
            "errors": [{ "ename": "ValueError", "evalue": "bad", "traceback": [] }],
            "savedImages": ["/tmp/a.png"]
        });
        let text = format_run_text(&r);
        assert!(text.contains("FAILED | session=s1 | runId=r1 | exit=1 | 2.5s"));
        assert!(text.contains("hello"));
        assert!(text.contains("[stderr]"));
        assert!(text.contains("ValueError: bad"));
        assert!(text.contains("Saved images: /tmp/a.png"));
    }
}
