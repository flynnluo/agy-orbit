//! End-to-end MCP stdio integration test for `colab-slide` (Rust RuntimeEngine + slim mock shim).

use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const MOCK_SHIM_PY: &str = r#"import json, os, sys, threading
out = os.fdopen(os.dup(sys.stdout.fileno()), "wb", buffering=0)
sys.stdout = sys.stderr
lock = threading.Lock()
def send(obj):
    with lock:
        out.write((json.dumps(obj) + "\n").encode())
        out.flush()
for raw in sys.stdin.buffer:
    req = json.loads(raw.decode())
    rid, m, p = req.get("id"), req.get("method"), req.get("params") or {}
    if m == "shutdown":
        send({"id": rid, "ok": True, "result": {"ok": True}})
        break
    if m == "get_usage":
        send({"id": rid, "ok": True, "result": {"ok": True, "balance": 42.5, "rateHourly": 1.2, "assignmentsCount": 1, "estimatedHours": 35.4, "sampledAt": 1000}})
    elif m == "sync_sessions":
        send({"id": rid, "ok": True, "result": {"ok": True, "sessions": [{"name": "s1", "endpoint": "ep1", "variant": "GPU", "accelerator": "L4", "machineShape": "STANDARD", "shapeLabel": "Standard", "hardwareLabel": "L4", "status": "idle", "isOrphan": False, "webUrl": "https://colab.research.google.com"}], "orphans": [], "pruned": []}})
    elif m == "execute":
        send({"event": "exec_event", "data": {"sessionName": p["name"], "runId": p["runId"], "origin": "sidebar", "event": "started", "label": "cell", "timestamp": 1000}})
        send({"event": "exec_event", "data": {"sessionName": p["name"], "runId": p["runId"], "origin": "sidebar", "event": "output", "output": {"type": "stream", "name": "stdout", "text": "hello\n" + ("X" * 200000 if p.get("code") == "big" else "")}, "timestamp": 1001}})
        send({"event": "exec_event", "data": {"sessionName": p["name"], "runId": p["runId"], "origin": "sidebar", "event": "finished", "result": {"ok": True, "exitCode": 0, "durationMs": 1}, "timestamp": 1002}})
        send({"id": rid, "ok": True, "result": {"ok": True, "sessionName": p["name"], "runId": p["runId"], "origin": "sidebar", "exitCode": 0, "durationMs": 1, "stdout": "hello\n", "stderr": "", "errors": [], "outputs": [{"type": "stream", "name": "stdout", "text": "hello\n"}], "savedImages": []}})
    elif m == "get_history":
        send({"id": rid, "ok": True, "result": {"ok": True, "events": []}})
    elif m == "stop_session":
        send({"id": rid, "ok": True, "result": {"ok": True, "name": p.get("name"), "endpoint": "ep1"}})
    elif m == "rename_session":
        send({"id": rid, "ok": True, "result": {"ok": True, "oldName": p.get("oldName"), "session": {"name": p.get("newName"), "endpoint": "ep1", "variant": "GPU", "accelerator": "L4", "machineShape": "STANDARD", "shapeLabel": "Standard", "hardwareLabel": "L4", "status": "idle", "isOrphan": False, "webUrl": "https://colab.research.google.com"}}})
    elif m == "adopt_orphan":
        send({"id": rid, "ok": True, "result": {"ok": True, "session": {"name": p.get("name") or "web-l4-1", "endpoint": p.get("endpoint"), "variant": "GPU", "accelerator": "L4", "machineShape": "STANDARD", "shapeLabel": "Standard", "hardwareLabel": "L4", "status": "idle", "isOrphan": False, "webUrl": "https://colab.research.google.com"}}})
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
    fn spawn(worker_script: &std::path::Path, slide_home: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_colab-slide"))
            .arg("mcp")
            .env("COLAB_SLIDE_WORKER_SCRIPT", worker_script)
            .env("COLAB_SLIDE_HOME", slide_home)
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
fn mcp_gateway_runs_native_engine_and_bridges_slim_mock_shim() {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("cs-rs-mock-{}-{nanos}", std::process::id()));
    let slide_home = dir.join("home");
    fs::create_dir_all(&slide_home).unwrap();
    let worker_path = dir.join("mock_shim.py");
    fs::write(&worker_path, MOCK_SHIM_PY).unwrap();
    let nb_path = dir.join("test.ipynb");
    fs::write(&nb_path, r#"{"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[]}"#).unwrap();

    let mut client = McpClient::spawn(&worker_path, &slide_home);

    // 1. Protocol negotiation
    let init = client.call("initialize", json!({ "protocolVersion": "2025-06-18" }));
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert_eq!(init["serverInfo"]["name"], "colab-slide");
    assert_eq!(init["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));

    let init_fb = client.call("initialize", json!({ "protocolVersion": "1999-01-01" }));
    assert_eq!(init_fb["protocolVersion"], "2025-03-26");

    // 2. Tools list (7 model-visible colab_* + 4 app-only ui_* = 11)
    let list = client.call("tools/list", json!({}));
    let tools = list["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 11, "expected 11 tools, got {}", tools.len());
    let names: HashSet<&str> = tools
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    for expected in [
        "colab_slide", "colab_status", "colab_session", "colab_exec",
        "colab_job", "colab_files", "colab_profile",
        "ui_poll_events", "ui_overview", "ui_session_detail", "ui_action",
    ] {
        assert!(names.contains(expected), "missing tool {expected}");
    }
    let slide_tool = tools.iter().find(|t| t["name"] == "colab_slide").unwrap();
    let eps = slide_tool["_meta"]["com.google.antigravity/ui"]["entrypoints"].as_array().unwrap();
    assert_eq!(eps.len(), 2);

    // 3. UI resource & quality gates
    let res_list = client.call("resources/list", json!({}));
    assert_eq!(res_list["resources"][0]["uri"], "ui://colab-slide/app.html");
    let res_read = client.call("resources/read", json!({ "uri": "ui://colab-slide/app.html" }));
    let html = res_read["contents"][0]["text"].as_str().unwrap();
    assert!(html.len() <= 384 * 1024, "dist/app.html exceeds 384 KiB: {}", html.len());
    assert!(html.contains("Colab Slide"));
    assert!(html.contains("color-scheme"));
    assert!(!html.contains("orbit-ambient"));
    assert!(!html.to_ascii_lowercase().contains("zod"));

    // 4. Native lazy cold-start returns cached overview without touching Python shim
    let slide = client.call("tools/call", json!({ "name": "colab_slide", "arguments": {} }));
    assert_eq!(slide["structuredContent"]["usage"]["ok"], false);

    // 5. Explicit refresh pulls usage & sessions from slim Python shim and returns cursor/epoch
    let ov_ref = client.call("tools/call", json!({ "name": "ui_overview", "arguments": { "refresh": true } }));
    assert_eq!(ov_ref["structuredContent"]["usage"]["balance"], 42.5);
    assert_eq!(ov_ref["structuredContent"]["sessions"][0]["name"], "s1");
    let epoch = ov_ref["structuredContent"]["eventEpoch"].as_str().unwrap().to_owned();
    assert!(!epoch.is_empty());

    // 5a. Non-blocking refresh returns cached overview immediately with refreshing=true
    let ov_nb = client.call(
        "tools/call",
        json!({ "name": "ui_overview", "arguments": { "refresh": true, "nonBlocking": true } }),
    );
    assert_eq!(ov_nb["structuredContent"]["refreshing"], true);
    assert_eq!(ov_nb["structuredContent"]["eventEpoch"], epoch);

    // 5b. Epoch mismatch on ui_poll_events triggers reset
    let poll_mismatch = client.call(
        "tools/call",
        json!({ "name": "ui_poll_events", "arguments": { "cursor": 0, "waitMs": 0, "epoch": "stale-epoch" } }),
    );
    assert_eq!(poll_mismatch["structuredContent"]["reset"], true);
    assert_eq!(poll_mismatch["structuredContent"]["epoch"], epoch);

    // 5b. colab_status includes session webUrl directly (replaces colab_url)
    let st = client.call("tools/call", json!({ "name": "colab_status", "arguments": { "refresh": false } }));
    assert!(st["content"][0]["text"].as_str().unwrap().contains("url=https://colab.research.google.com"));

    // 6. Native Rust profile save persists & emits profile_updated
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
    assert!(slide_home.join("profiles.json").is_file());

    let poll = client.call(
        "tools/call",
        json!({ "name": "ui_poll_events", "arguments": { "cursor": 0, "waitMs": 500 } }),
    );
    let events = poll["structuredContent"]["events"].as_array().unwrap();
    assert!(events.iter().any(|e| e["type"] == "profile_updated"));

    // 7. Native Rust SHA-256 optimistic lock conflict detection
    let nb_conflict = client.call(
        "tools/call",
        json!({
            "name": "ui_action",
            "arguments": {
                "action": "notebook_save",
                "sessionName": "s1",
                "location": "local",
                "path": nb_path.to_string_lossy(),
                "notebook": { "nbformat": 4, "nbformatMinor": 5, "metadata": {}, "cells": [] },
                "expectedHash": "stale-hash"
            }
        }),
    );
    assert_eq!(nb_conflict["structuredContent"]["conflict"], true);

    // 8. Run cell (normal + >200 KiB multi-chunk JSONL frame)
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

    // 9. Console history populated, then stop clears EventBus cache
    let detail_before = client.call(
        "tools/call",
        json!({ "name": "ui_session_detail", "arguments": { "sessionName": "s1" } }),
    );
    assert!(detail_before["structuredContent"]["items"].as_array().unwrap().len() >= 2);

    let _ = client.call(
        "tools/call",
        json!({ "name": "colab_session", "arguments": { "action": "stop", "session_name": "s1" } }),
    );
    let detail_after = client.call(
        "tools/call",
        json!({ "name": "ui_session_detail", "arguments": { "sessionName": "s1" } }),
    );
    assert_eq!(detail_after["structuredContent"]["items"].as_array().unwrap().len(), 0);

    // 10. colab_session schema & actions expose adopt, watch_web, and rename
    let sess_tool = tools.iter().find(|t| t["name"] == "colab_session").unwrap();
    let actions = sess_tool["inputSchema"]["properties"]["action"]["enum"].as_array().unwrap();
    for expected in ["adopt", "watch_web", "rename"] {
        assert!(actions.iter().any(|v| v == expected), "missing colab_session action {expected}");
    }
    let watch_start = client.call(
        "tools/call",
        json!({ "name": "colab_session", "arguments": { "action": "watch_web", "timeout_sec": 30 } }),
    );
    assert_eq!(watch_start["structuredContent"]["webWatch"]["status"], "watching");
    let watch_stop = client.call(
        "tools/call",
        json!({ "name": "colab_session", "arguments": { "action": "watch_web", "cancel": true } }),
    );
    assert_eq!(watch_stop["structuredContent"]["webWatch"]["status"], "cancelled");

    let adopted = client.call(
        "tools/call",
        json!({ "name": "colab_session", "arguments": { "action": "adopt", "endpoint": "ep-web-9", "name": "web-l4-test" } }),
    );
    assert_eq!(adopted["structuredContent"]["focusSessionName"], "web-l4-test");
    let renamed = client.call(
        "tools/call",
        json!({ "name": "colab_session", "arguments": { "action": "rename", "session_name": "web-l4-test", "new_name": "eval-l4" } }),
    );
    assert_eq!(renamed["structuredContent"]["newName"], "eval-l4");

    client.close();
    let _ = fs::remove_dir_all(&dir);
}
