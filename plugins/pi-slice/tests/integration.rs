use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const BIN: &str = env!("CARGO_BIN_EXE_pi-slice");

fn temp_root(tag: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("pi-slice-it-{tag}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_mock_pi(dir: &Path) -> PathBuf {
    let script = dir.join("mock_pi.py");
    let body = r#"#!/usr/bin/env python3
import json, os, sys, time

args = sys.argv[1:]
log_path = os.environ.get("MOCK_PI_ARGS_LOG")
if log_path:
    with open(log_path, "a", encoding="utf-8") as f:
        f.write(json.dumps(args) + "\n")

state = {
    "sessionId": "mock-sess-1",
    "sessionFile": None,
    "sessionName": None,
    "model": {"provider": "anthropic", "id": "claude-sonnet-4"},
    "thinkingLevel": "medium",
    "isStreaming": False,
    "isCompacting": False,
}

for i, a in enumerate(args):
    if a == "--session-id" and i + 1 < len(args):
        state["sessionId"] = args[i + 1]
    elif a == "--model" and i + 1 < len(args) and "/" in args[i + 1]:
        p, m = args[i + 1].split("/", 1)
        state["model"] = {"provider": p, "id": m}
    elif a == "--thinking" and i + 1 < len(args):
        state["thinkingLevel"] = args[i + 1]
    elif a == "--name" and i + 1 < len(args):
        state["sessionName"] = args[i + 1]

MODELS = [
    {
        "provider": "anthropic",
        "id": "claude-sonnet-4",
        "name": "Claude Sonnet 4",
        "reasoning": True,
        "input": ["text", "image"],
        "contextWindow": 200000,
        "maxTokens": 64000,
        "thinkingLevelMap": {"off": True, "low": True, "medium": True, "high": True},
    },
    {
        "provider": "openai",
        "id": "gpt-5",
        "name": "GPT-5",
        "reasoning": True,
        "input": ["text"],
        "contextWindow": 128000,
        "maxTokens": 16000,
        "thinkingLevelMap": {"low": True, "high": True},
    },
]

def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def respond(cid, data=None, ok=True, error=None):
    msg = {"type": "response", "id": cid, "success": ok}
    if ok:
        msg["data"] = data if data is not None else {}
    else:
        msg["error"] = error or "err"
    emit(msg)

for raw in sys.stdin:
    raw = raw.strip()
    if not raw:
        continue
    req = json.loads(raw)
    t = req.get("type")
    cid = req.get("id")
    if t == "get_state":
        respond(cid, state)
    elif t == "get_available_models":
        respond(cid, {"models": MODELS})
    elif t == "get_available_thinking_levels":
        respond(cid, {"levels": ["off", "low", "medium", "high"]})
    elif t == "get_session_stats":
        respond(cid, {
            "contextUsage": {"tokens": 1200, "contextWindow": 200000},
            "tokens": {"input": 1000, "output": 200, "cacheRead": 500, "cacheWrite": 0, "total": 1700},
            "cost": 0.012,
        })
    elif t == "set_model":
        state["model"] = {"provider": req["provider"], "id": req["modelId"]}
        respond(cid, {"model": state["model"]})
    elif t == "set_thinking_level":
        state["thinkingLevel"] = req["level"]
        emit({"type": "thinking_level_changed", "level": req["level"]})
        respond(cid, {"thinkingLevel": req["level"]})
    elif t == "set_session_name":
        state["sessionName"] = req["name"]
        emit({"type": "session_info_changed", "name": req["name"]})
        respond(cid, {"name": req["name"]})
    elif t == "bash":
        emit({"type": "bash_execution_update", "id": cid, "delta": "hi\n"})
        respond(cid, {"output": "hi\n", "exitCode": 0, "cancelled": False})
    elif t == "extension_ui_response":
        if req.get("id") == "dlg-1":
            emit({"type": "agent_settled", "aborted": False})
    elif t == "prompt":
        msg_text = req.get("message", "")
        respond(cid, {"disposition": "started"})
        emit({"type": "agent_start"})
        emit({"type": "turn_start"})
        emit({"type": "message_end", "message": {"role": "user", "content": msg_text}})
        if "ASK_DIALOG" in msg_text:
            emit({"type": "extension_ui_request", "id": "dlg-1", "method": "confirm", "title": "Proceed?", "message": "Confirm action"})
        else:
            emit({"type": "message_start", "message": {"role": "assistant", "provider": state["model"]["provider"], "model": state["model"]["id"], "thinkingLevel": state["thinkingLevel"]}})
            emit({"type": "message_update", "assistantMessageEvent": {"contentIndex": 0, "type": "text_start"}})
            emit({"type": "message_update", "assistantMessageEvent": {"contentIndex": 0, "type": "text_delta", "delta": "Hel"}})
            time.sleep(0.05)
            emit({"type": "message_update", "assistantMessageEvent": {"contentIndex": 0, "type": "text_delta", "delta": "lo "}})
            emit({"type": "tool_execution_start", "toolCallId": "tc-1", "toolName": "write", "args": {"path": "hello.txt", "content": "ok"}})
            emit({"type": "tool_execution_end", "toolCallId": "tc-1", "toolName": "write", "isError": False, "durationMs": 20, "result": {"content": [{"type": "text", "text": "wrote hello.txt"}]}})
            emit({"type": "message_update", "assistantMessageEvent": {"contentIndex": 0, "type": "text_delta", "delta": "world!"}})
            emit({"type": "message_end", "message": {
                "role": "assistant",
                "provider": state["model"]["provider"],
                "model": state["model"]["id"],
                "thinkingLevel": state["thinkingLevel"],
                "content": [{"type": "text", "text": "Hello world!"}],
                "usage": {"input": 100, "output": 50, "cacheRead": 20, "cacheWrite": 0, "totalTokens": 170, "cost": {"total": 0.002}},
            }})
            emit({"type": "agent_settled", "aborted": False})
    elif t == "abort":
        respond(cid, {})
        emit({"type": "agent_settled", "aborted": True})
    elif t == "new_session":
        respond(cid, {"cancelled": False})
    else:
        respond(cid, {})
"#;
    fs::write(&script, body).unwrap();
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    script
}

struct McpClient {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: i64,
}

impl McpClient {
    fn spawn(pi_bin: &Path, cwd: &Path, args_log: &Path, sess_dir: &Path) -> Self {
        let mut child = Command::new(BIN)
            .args(["mcp"])
            .env("PI_BIN", pi_bin)
            .env("PI_MCP_DEFAULT_CWD", cwd)
            .env("PI_SESSIONS_DIR", sess_dir)
            .env("MOCK_PI_ARGS_LOG", args_log)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self { child, stdin, stdout, next_id: 1 }
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(self.stdin, "{req}").unwrap();
        self.stdin.flush().unwrap();
        loop {
            let mut line = String::new();
            let n = self.stdout.read_line(&mut line).unwrap();
            assert!(n > 0, "unexpected EOF waiting for response id={id}");
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let val: Value = serde_json::from_str(trimmed).unwrap();
            if val.get("id").and_then(Value::as_i64) == Some(id) {
                return val;
            }
        }
    }

    fn tool(&mut self, name: &str, args: Value) -> Value {
        self.call("tools/call", json!({ "name": name, "arguments": args }))
    }

    fn close(mut self) {
        drop(self.stdin);
        let status = self.child.wait().unwrap();
        assert!(status.success(), "server exited with {status}");
    }
}

#[test]
fn end_to_end_mock_pi_rpc_and_mcp_contract() {
    let root = temp_root("e2e");
    let work = root.join("work");
    let sess_dir = root.join("sessions");
    let args_log = root.join("pi_args.log");
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&sess_dir).unwrap();
    let mock_pi = write_mock_pi(&root);

    let mut client = McpClient::spawn(&mock_pi, &work, &args_log, &sess_dir);

    // 1. Initialize, tools/list, resources/read
    let init = client.call("initialize", json!({ "protocolVersion": "2025-11-25" }));
    assert_eq!(init["result"]["serverInfo"]["name"], "pi-slice");
    assert_eq!(init["result"]["serverInfo"]["version"], "0.0.0");

    let list = client.call("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 13);
    let pi_start_meta = &tools.iter().find(|t| t["name"] == "pi_start").unwrap()["_meta"];
    assert_eq!(pi_start_meta["com.google.antigravity/ui"]["entrypoints"][0]["type"], "aux_pane");
    assert_eq!(pi_start_meta["com.google.antigravity/ui"]["entrypoints"][0]["hideFloatingComposer"], true);
    let pi_slice_meta = &tools.iter().find(|t| t["name"] == "pi_slice").unwrap()["_meta"];
    assert_eq!(pi_slice_meta["com.google.antigravity/ui"]["entrypoints"][0]["type"], "global");
    for ui_tool in ["ui_poll_events", "ui_sessions", "ui_action"] {
        let vis = &tools.iter().find(|t| t["name"] == ui_tool).unwrap()["_meta"]["ui"]["visibility"];
        assert_eq!(vis, &json!(["app"]));
    }

    let html_res = client.call("resources/read", json!({ "uri": "ui://pi-slice/app.html" }));
    let html = html_res["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(html.contains("<!doctype html>"));
    assert!(html.contains("name=\"color-scheme\" content=\"light dark\""));
    assert!(html.contains("Pi Slice"));

    // 2. Model list
    let models_res = client.tool("pi_list_models", json!({}));
    let models = models_res["result"]["structuredContent"]["models"].as_array().unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0]["fullId"], "anthropic/claude-sonnet-4");

    // 3. Start session & await full streamed turn
    let start_res = client.tool(
        "pi_start",
        json!({ "cwd": work.to_str().unwrap(), "prompt": "Write hello", "mode": "write", "name": "Demo" }),
    );
    assert!(start_res["result"].get("isError").is_none(), "start_res={start_res}");
    let sk = start_res["result"]["structuredContent"]["sessionKey"].as_str().unwrap().to_owned();
    let run_id = start_res["result"]["structuredContent"]["runId"].as_str().unwrap().to_owned();

    let wait_res = client.tool("pi_wait", json!({ "session_id": sk, "run_id": run_id, "timeout_seconds": 10 }));
    let wr = &wait_res["result"]["structuredContent"];
    assert_eq!(wr["status"], "settled");
    assert_eq!(wr["text"], "Hello world!");
    assert_eq!(wr["toolCount"], 1);
    assert_eq!(wr["touchedFiles"].as_array().unwrap().len(), 1);
    assert!(wr["touchedFiles"][0]["path"].as_str().unwrap().ends_with("hello.txt"));

    // 4. ui_poll_events receives coalesced events
    let poll_res = client.tool("ui_poll_events", json!({ "cursor": 0, "waitMs": 0 }));
    let events = poll_res["result"]["structuredContent"]["events"].as_array().unwrap();
    assert!(events.iter().any(|e| e["type"] == "item_delta"));
    assert!(events.iter().any(|e| e["type"] == "run_settled"));

    // 5. ui_action: set_model, set_thinking, set_name, bash
    let sm = client.tool("ui_action", json!({ "action": "set_model", "sessionKey": sk, "model": "gpt-5" }));
    assert_eq!(sm["result"]["structuredContent"]["model"], "openai/gpt-5");
    let st = client.tool("ui_action", json!({ "action": "set_thinking", "sessionKey": sk, "level": "high" }));
    assert_eq!(st["result"]["structuredContent"]["thinkingLevel"], "high");
    let sn = client.tool("ui_action", json!({ "action": "set_name", "sessionKey": sk, "name": "Renamed" }));
    assert_eq!(sn["result"]["structuredContent"]["title"], "Renamed");
    let br = client.tool("ui_action", json!({ "action": "bash", "sessionKey": sk, "command": "echo hi" }));
    assert_eq!(br["result"]["structuredContent"]["item"]["tool"]["status"], "done");
    assert!(br["result"]["structuredContent"]["item"]["tool"]["outputText"].as_str().unwrap().contains("hi"));

    // 6. Status, get_session, list_sessions
    let status_res = client.tool("pi_status", json!({ "session_ids": [sk] }));
    assert_eq!(status_res["result"]["structuredContent"]["warmCount"], 1);
    let get_res = client.tool("pi_get_session", json!({ "session_id": sk, "latest_only": true }));
    assert_eq!(get_res["result"]["structuredContent"]["latestText"], "Hello world!");
    let ls_res = client.tool("pi_list_sessions", json!({}));
    assert_eq!(ls_res["result"]["structuredContent"]["active"].as_array().unwrap().len(), 1);

    // 7. Close first session
    let close_res = client.tool("pi_close", json!({ "session_id": sk }));
    assert_eq!(close_res["result"]["structuredContent"]["closed"], true);

    // 8. Readonly mode blocks bash and passes --no-mcp / --tools read,grep,find,ls, and handles dialog response
    let ro_start = client.tool(
        "pi_start",
        json!({ "cwd": work.to_str().unwrap(), "prompt": "ASK_DIALOG", "mode": "readonly" }),
    );
    let ro_sk = ro_start["result"]["structuredContent"]["sessionKey"].as_str().unwrap().to_owned();
    let ro_run = ro_start["result"]["structuredContent"]["runId"].as_str().unwrap().to_owned();

    // Poll until ui_request arrives
    let mut got_dlg = false;
    let mut cur = 0u64;
    for _ in 0..10 {
        let p = client.tool("ui_poll_events", json!({ "cursor": cur, "waitMs": 500, "sessionKey": ro_sk }));
        let sc = &p["result"]["structuredContent"];
        cur = sc["cursor"].as_u64().unwrap();
        if sc["events"].as_array().unwrap().iter().any(|e| e["type"] == "ui_request") {
            got_dlg = true;
            break;
        }
    }
    assert!(got_dlg, "expected ui_request dialog event");
    let resp_dlg = client.tool("ui_action", json!({ "action": "respond_ui", "sessionKey": ro_sk, "dialogId": "dlg-1", "confirmed": true }));
    assert_eq!(resp_dlg["result"]["structuredContent"]["responded"], true);
    let ro_wait = client.tool("pi_wait", json!({ "session_id": ro_sk, "run_id": ro_run, "timeout_seconds": 10 }));
    assert_eq!(ro_wait["result"]["structuredContent"]["status"], "settled");

    let bash_ro = client.tool("ui_action", json!({ "action": "bash", "sessionKey": ro_sk, "command": "ls" }));
    assert_eq!(bash_ro["result"]["isError"], true);
    assert!(bash_ro["result"]["content"][0]["text"].as_str().unwrap().contains("readonly"));

    client.close();

    let logged_args = fs::read_to_string(&args_log).unwrap();
    assert!(logged_args.contains("--no-mcp"));
    assert!(logged_args.contains("read,grep,find,ls"));

    let _ = fs::remove_dir_all(&root);
}
