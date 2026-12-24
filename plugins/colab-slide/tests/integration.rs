//! End-to-end MCP stdio integration test for `colab-slide` using a mock Python worker.

use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const MOCK_WORKER_PY: &str = r#"import json, os, sys, threading
out = os.fdopen(os.dup(sys.stdout.fileno()), "wb", buffering=0)
sys.stdout = sys.stderr
lock = threading.Lock()
def send(obj):
    with lock:
        out.write((json.dumps(obj) + "\n").encode())
        out.flush()
profiles = []
for raw in sys.stdin.buffer:
    req = json.loads(raw.decode())
    rid, m, p = req.get("id"), req.get("method"), req.get("params") or {}
    if m == "shutdown":
        send({"id": rid, "ok": True, "result": {"ok": True}})
        break
    if m == "get_overview":
        send({"id": rid, "ok": True, "result": {
            "usage": {"ok": True, "balance": 42.5, "rateHourly": 1.2, "assignmentsCount": 1, "estimatedHours": 35.4, "sampledAt": 1000},
            "ccuHistory": [{"timestamp": 1000, "balance": 42.5, "rateHourly": 1.2, "assignmentsCount": 1}],
            "sessions": [{"name": "s1", "endpoint": "ep1", "variant": "GPU", "accelerator": "L4", "hardwareLabel": "L4", "machineShape": "STANDARD", "shapeLabel": "Standard", "status": "idle", "isOrphan": False, "webUrl": "https://colab.research.google.com"}],
            "orphans": [], "queues": [], "jobs": [], "pendingCleanupJobs": [], "profiles": profiles,
            "settings": {"authProvider": "oauth2", "publicApi": None, "probeIntervalSec": 60, "preferSshProbe": True, "defaultKeepAliveMode": "kernel", "defaultKeepAliveIntervalMin": 10, "defaultKeepAliveMaxHours": 4, "lowCcuWarnThreshold": 10, "lowCcuAutoStopEnabled": False, "lowCcuAutoStopThreshold": 2},
            "diagnostics": None, "alerts": [], "serverTime": 1000
        }})
    elif m == "profile_upsert":
        prof = dict(p["profile"]); prof.setdefault("id", "p1")
        profiles[:] = [prof]
        send({"event": "profile_updated", "data": {"profiles": profiles}})
        send({"id": rid, "ok": True, "result": {"ok": True, "profile": prof}})
    elif m == "profile_list":
        send({"id": rid, "ok": True, "result": {"ok": True, "profiles": profiles}})
    elif m == "execute":
        send({"event": "exec_event", "data": {"sessionName": p["name"], "runId": p["runId"], "origin": "sidebar", "event": "started", "label": "cell", "timestamp": 1000}})
        send({"event": "exec_event", "data": {"sessionName": p["name"], "runId": p["runId"], "origin": "sidebar", "event": "output", "output": {"type": "stream", "name": "stdout", "text": "hello\n" + ("X" * 200000 if p.get("code") == "big" else "")}, "timestamp": 1001}})
        send({"event": "exec_event", "data": {"sessionName": p["name"], "runId": p["runId"], "origin": "sidebar", "event": "finished", "result": {"ok": True, "exitCode": 0, "durationMs": 1}, "timestamp": 1002}})
        send({"id": rid, "ok": True, "result": {"ok": True, "sessionName": p["name"], "runId": p["runId"], "origin": "sidebar", "exitCode": 0, "durationMs": 1, "stdout": "hello\n", "stderr": "", "errors": [], "outputs": [{"type": "stream", "name": "stdout", "text": "hello\n"}], "savedImages": []}})
    elif m == "notebook_save":
        send({"id": rid, "ok": True, "result": {"ok": False, "conflict": True, "diskHash": "h2", "diskMtimeMs": 2000, "diskNotebook": {"nbformat": 4, "nbformatMinor": 5, "metadata": {}, "cells": []}}})
    elif m == "touch_viewer":
        send({"id": rid, "ok": True, "result": {"ok": True}})
    elif m == "get_history":
        send({"id": rid, "ok": True, "result": {"ok": True, "events": []}})
    elif m == "stop_session":
        send({"event": "session_removed", "data": {"name": p["name"]}})
        send({"id": rid, "ok": True, "result": {"ok": True, "name": p["name"]}})
    else:
        send({"id": rid, "ok": True, "result": {"ok": True}})
"#;

struct McpClient {
    child: Child,
    stdin: Option<ChildStdin>,
    reader: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpClient {
    fn spawn(worker_script: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_colab-slide"))
            .arg("mcp")
            .env("COLAB_SLIDE_WORKER_SCRIPT", worker_script)
            .env("COLAB_PYTHON_BIN", "python3")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn colab-slide");
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        Self {
            child,
            stdin: Some(stdin),
            reader: BufReader::new(stdout),
            next_id: 1,
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{req}").expect("write request");
        stdin.flush().expect("flush request");

        let mut line = String::new();
        loop {
            line.clear();
            let n = self.reader.read_line(&mut line).expect("read response");
            assert!(n > 0, "unexpected EOF waiting for response to {method} (id={id})");
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let msg: Value = serde_json::from_str(trimmed).expect("valid jsonrpc response");
            if msg.get("id").and_then(Value::as_u64) == Some(id) {
                if let Some(err) = msg.get("error") {
                    panic!("JSON-RPC error for {method}: {err}");
                }
                return msg.get("result").cloned().unwrap_or(Value::Null);
            }
        }
    }

    fn close(mut self) {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait colab-slide exit");
        assert!(status.success(), "colab-slide exited with {status}");
    }
}

#[test]
fn mcp_gateway_negotiates_lists_tools_serves_ui_and_bridges_mock_worker() {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("cs-rs-mock-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let worker_path = dir.join("mock_worker.py");
    fs::write(&worker_path, MOCK_WORKER_PY).unwrap();

    let mut client = McpClient::spawn(&worker_path);

    // 1. Protocol negotiation
    let init = client.call("initialize", json!({ "protocolVersion": "2025-06-18" }));
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert_eq!(init["serverInfo"]["name"], "colab-slide");
    assert_eq!(init["serverInfo"]["version"], "0.0.0");

    let init_fb = client.call("initialize", json!({ "protocolVersion": "1999-01-01" }));
    assert_eq!(init_fb["protocolVersion"], "2025-03-26");

    // 2. Tools list (14 colab_* + 4 ui_* = 18)
    let list = client.call("tools/list", json!({}));
    let tools = list["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 18, "expected 18 tools, got {}", tools.len());
    let names: HashSet<&str> = tools
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    for expected in [
        "colab_slide",
        "colab_start",
        "colab_status",
        "colab_new",
        "colab_stop",
        "colab_exec",
        "colab_wait",
        "colab_interrupt",
        "colab_keepalive",
        "colab_run_job",
        "colab_files",
        "colab_export_log",
        "colab_url",
        "colab_profile",
        "ui_poll_events",
        "ui_overview",
        "ui_session_detail",
        "ui_action",
    ] {
        assert!(names.contains(expected), "missing tool {expected}");
    }
    assert!(!names.contains("colab_monitor"));
    assert!(!names.contains("app_notebook_open"));

    // 3. UI resource & quality gates
    let res_list = client.call("resources/list", json!({}));
    assert_eq!(res_list["resources"][0]["uri"], "ui://colab-slide/app.html");
    let res_read = client.call("resources/read", json!({ "uri": "ui://colab-slide/app.html" }));
    let html = res_read["contents"][0]["text"].as_str().unwrap();
    assert!(html.len() <= 180 * 1024, "dist/app.html exceeds 180 KiB: {}", html.len());
    assert!(html.contains("Colab Slide"));
    assert!(html.contains("data-accent=\"colab\""));
    assert!(html.contains("color-scheme"));
    assert!(!html.to_ascii_lowercase().contains("zod"));

    // 4. Entrypoint returns cached overview
    let slide = client.call("tools/call", json!({ "name": "colab_slide", "arguments": {} }));
    assert_eq!(slide["structuredContent"]["usage"]["balance"], 42.5);

    // 5. Profile save emits profile_updated captured by ui_poll_events
    let prof = client.call(
        "tools/call",
        json!({
            "name": "colab_profile",
            "arguments": {
                "action": "save",
                "profile": { "name": "fast-l4", "mode": "fallback", "candidates": [{ "gpu": "L4" }] }
            }
        }),
    );
    assert_ne!(prof.get("isError").and_then(Value::as_bool), Some(true));

    let poll = client.call(
        "tools/call",
        json!({ "name": "ui_poll_events", "arguments": { "cursor": 0, "waitMs": 500 } }),
    );
    let events = poll["structuredContent"]["events"].as_array().unwrap();
    assert!(events.iter().any(|e| e["type"] == "profile_updated"));

    // 6. Notebook SHA-256 conflict payload passes through intact
    let nb_conflict = client.call(
        "tools/call",
        json!({
            "name": "ui_action",
            "arguments": {
                "action": "notebook_save",
                "sessionName": "s1",
                "location": "local",
                "path": "/tmp/x.ipynb",
                "notebook": { "nbformat": 4, "nbformatMinor": 5, "metadata": {}, "cells": [] },
                "expectedHash": "h1"
            }
        }),
    );
    assert_eq!(nb_conflict["structuredContent"]["conflict"], true);

    // 7. Run cell (normal + >200 KiB multi-chunk JSONL frame)
    let cell_res = client.call(
        "tools/call",
        json!({
            "name": "ui_action",
            "arguments": { "action": "notebook_run_cell", "sessionName": "s1", "cellId": "c1", "code": "print('hello')" }
        }),
    );
    assert_eq!(cell_res["structuredContent"]["ok"], true);
    assert_eq!(cell_res["structuredContent"]["outputs"][0]["text"], "hello\n");

    let big_res = client.call(
        "tools/call",
        json!({
            "name": "ui_action",
            "arguments": { "action": "notebook_run_cell", "sessionName": "s1", "cellId": "c2", "code": "big" }
        }),
    );
    assert_eq!(big_res["structuredContent"]["ok"], true);

    // 8. Console history populated, then session_removed evicts EventBus cache
    let detail_before = client.call(
        "tools/call",
        json!({ "name": "ui_session_detail", "arguments": { "sessionName": "s1" } }),
    );
    assert!(detail_before["structuredContent"]["items"].as_array().unwrap().len() >= 2);

    let _ = client.call(
        "tools/call",
        json!({ "name": "ui_action", "arguments": { "action": "stop", "sessionName": "s1" } }),
    );
    let detail_after = client.call(
        "tools/call",
        json!({ "name": "ui_session_detail", "arguments": { "sessionName": "s1" } }),
    );
    assert_eq!(detail_after["structuredContent"]["items"].as_array().unwrap().len(), 0);

    client.close();
    let _ = fs::remove_dir_all(&dir);
}
