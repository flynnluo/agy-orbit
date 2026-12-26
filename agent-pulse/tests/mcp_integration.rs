use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const BIN: &str = env!("CARGO_BIN_EXE_agent-pulse");

fn temp_root(tag: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("agent-pulse-it-{tag}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn send_mcp_requests(data_dir: &PathBuf, home_dir: &PathBuf, reqs: &[Value]) -> Vec<Value> {
    let mut child = Command::new(BIN)
        .args([
            "mcp",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--home-dir",
            home_dir.to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let stdin = child.stdin.as_mut().unwrap();
        for r in reqs {
            writeln!(stdin, "{r}").unwrap();
        }
        stdin.flush().unwrap();
    }

    let expected = reqs.iter().filter(|r| r.get("id").is_some()).count();
    let stdout = child.stdout.take().unwrap();
    let mut responses = Vec::new();
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if !line.trim().is_empty() {
            responses.push(serde_json::from_str(&line).unwrap());
            if responses.len() >= expected {
                break;
            }
        }
    }
    drop(child.stdin.take());
    let status = child.wait().unwrap();
    assert!(status.success(), "mcp server exited with {status}");
    responses
}

fn by_id(resps: &[Value], id: i64) -> &Value {
    resps
        .iter()
        .find(|r| r.get("id").and_then(Value::as_i64) == Some(id))
        .unwrap_or_else(|| panic!("missing response for id={id} in {resps:?}"))
}

#[test]
fn cli_sync_statusline_maintain_and_mcp_round_trip() {
    let root = temp_root("e2e");
    let home = root.join("home");
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();

    // Fixture: Pi JSONL session
    let pi_dir = home.join(".pi/agent/sessions");
    fs::create_dir_all(&pi_dir).unwrap();
    let pi_file = pi_dir.join("s1.jsonl");
    let today_iso = {
        // Use UTC timestamp guaranteed to be within "all" and close to now for "today"
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let d = secs / 86_400;
        let sod = secs % 86_400;
        // Rough Hinnant inverse just for today's fixture string
        let z = d as i64 + 719_468;
        let era = z.div_euclid(146_097);
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe as i64 + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = y + i64::from(month <= 2);
        format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", sod / 3600, (sod % 3600) / 60, sod % 60)
    };
    fs::write(
        &pi_file,
        format!(
            "{}\n{}\n{}\n",
            json!({"type":"session","id":"pi-sess-1"}),
            json!({"type":"model_change","provider":"anthropic","modelId":"claude-sonnet-4-6"}),
            json!({
                "type":"message",
                "id":"m1",
                "timestamp": today_iso,
                "message":{
                    "role":"assistant",
                    "durationMs": 3200,
                    "usage":{"input":1000,"output":400,"cacheRead":2000,"cacheWrite":100,"reasoning":80,"cost":{"total":0.015}}
                }
            })
        ),
    )
    .unwrap();

    // Fixture: Codex JSONL session (input includes cached, output includes reasoning; duplicate total skipped)
    let codex_dir = home.join(".codex/sessions");
    fs::create_dir_all(&codex_dir).unwrap();
    let codex_file = codex_dir.join("c1.jsonl");
    let total_usage = json!({"input_tokens":500,"cached_input_tokens":200,"output_tokens":300,"reasoning_output_tokens":100});
    fs::write(
        &codex_file,
        format!(
            "{}\n{}\n{}\n{}\n",
            json!({"type":"session_meta","payload":{"id":"codex-s1","model":"gpt-5-codex","model_provider":"openai"}}),
            json!({"type":"event_msg","timestamp":today_iso,"payload":{"type":"user_message"}}),
            json!({"type":"event_msg","timestamp":today_iso,"payload":{"type":"token_count","info":{"total_token_usage":total_usage,"last_token_usage":total_usage}}}),
            json!({"type":"event_msg","timestamp":today_iso,"payload":{"type":"token_count","info":{"total_token_usage":total_usage,"last_token_usage":total_usage}}}),
        ),
    )
    .unwrap();

    // 1. CLI sync
    let sync_out = Command::new(BIN)
        .args(["sync", "--data-dir", data.to_str().unwrap(), "--home-dir", home.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(sync_out.status.success(), "stderr: {}", String::from_utf8_lossy(&sync_out.stderr));
    let sync_json: Value = serde_json::from_slice(&sync_out.stdout).unwrap();
    assert_eq!(sync_json["inserted"], 2, "sync_json={sync_json}");
    assert_eq!(sync_json["sourcesScanned"], 2);

    // 2. CLI statusline
    let sl_out = Command::new(BIN)
        .args(["statusline", "--data-dir", data.to_str().unwrap(), "--home-dir", home.to_str().unwrap(), "--tz-offset-min", "0"])
        .output()
        .unwrap();
    assert!(sl_out.status.success());
    let sl_txt = String::from_utf8_lossy(&sl_out.stdout);
    assert!(sl_txt.contains("Today $"), "unexpected statusline: {sl_txt}");
    assert!(sl_txt.contains("(2 reqs)"), "unexpected statusline: {sl_txt}");

    // 3. CLI maintain
    let maint_out = Command::new(BIN)
        .args(["maintain", "--data-dir", data.to_str().unwrap(), "--home-dir", home.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(maint_out.status.success());
    let maint_json: Value = serde_json::from_slice(&maint_out.stdout).unwrap();
    assert_eq!(maint_json["vacuumed"], true);

    // 4. MCP stdio round-trip
    let resps = send_mcp_requests(
        &data,
        &home,
        &[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"ui://agent-pulse/app.html"}}),
            json!({"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":"ui://missing"}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"open_dashboard","arguments":{"range":"all","triggerSync":false}}}),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"ui_query","arguments":{"action":"set_prefs","setPrefs":{"chartMetric":"cost"}}}}),
            json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"ui_query","arguments":{"action":"bogus"}}}),
        ],
    );

    assert_eq!(by_id(&resps, 1)["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(by_id(&resps, 1)["result"]["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));

    let tools = by_id(&resps, 2)["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["name"], "open_dashboard");
    assert_eq!(tools[1]["name"], "ui_query");
    assert_eq!(tools[1]["_meta"]["ui"]["visibility"][0], "app");

    let html = by_id(&resps, 3)["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(html.contains("<!doctype html>") && html.contains("Agent Pulse"));

    assert_eq!(by_id(&resps, 4)["error"]["code"], -32002);

    let open_sc = &by_id(&resps, 5)["result"]["structuredContent"];
    assert_eq!(open_sc["kpi"]["totalRequests"], 2);
    assert_eq!(open_sc["kpi"]["freshIn"], 1300); // 1000 (pi) + (500-200) (codex)
    assert_eq!(open_sc["kpi"]["cacheHit"], 2200); // 2000 (pi) + 200 (codex)
    assert_eq!(open_sc["kpi"]["outThought"], 180); // 80 (pi) + 100 (codex)
    assert_eq!(open_sc["kpi"]["outVisible"], 520); // 320 (pi) + 200 (codex)
    let open_logs = open_sc["logs"].as_array().unwrap();
    let sess_ids: Vec<&str> = open_logs
        .iter()
        .map(|r| r["sessionId"].as_str().unwrap())
        .collect();
    assert!(sess_ids.contains(&"pi-sess-1") && sess_ids.contains(&"codex-s1"));
    let model_counts = open_sc["availableModelCounts"].as_array().unwrap();
    assert_eq!(model_counts.len(), 2);
    assert!(model_counts.iter().all(|m| m["reqCount"].as_u64() == Some(1)));

    assert_eq!(by_id(&resps, 6)["result"]["structuredContent"]["prefs"]["chartMetric"], "cost");
    assert_eq!(by_id(&resps, 8)["error"]["code"], -32602);

    let rev = open_sc["dataRev"].as_i64().unwrap();
    let resps2 = send_mcp_requests(
        &data,
        &home,
        &[
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"ui_query","arguments":{"action":"query","range":"all","ifChangedSince":rev}}}),
            json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"ui_query","arguments":{"action":"query","range":"all"}}}),
        ],
    );
    assert_eq!(by_id(&resps2, 7)["result"]["structuredContent"]["unchanged"], true);
    assert_eq!(by_id(&resps2, 11)["result"]["content"][0]["text"], "ok");
    assert_eq!(by_id(&resps2, 11)["result"]["structuredContent"]["kpi"]["totalRequests"], 2);

    // 5. Cached open_dashboard({}) skips sync on already-synced DB; triggerSync: true picks up new records
    let mut pi_append = fs::OpenOptions::new().append(true).open(&pi_file).unwrap();
    writeln!(
        pi_append,
        "{}",
        json!({
            "type":"message",
            "id":"m2",
            "timestamp": today_iso,
            "message":{
                "role":"assistant",
                "durationMs": 2000,
                "usage":{"input":200,"output":100,"cacheRead":0,"cacheWrite":0,"reasoning":0,"cost":{"total":0.002}}
            }
        })
    )
    .unwrap();
    drop(pi_append);

    let resps3 = send_mcp_requests(
        &data,
        &home,
        &[
            json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"open_dashboard","arguments":{"range":"all"}}}),
            json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"open_dashboard","arguments":{"range":"all","triggerSync":true}}}),
        ],
    );
    assert_eq!(by_id(&resps3, 9)["result"]["structuredContent"]["kpi"]["totalRequests"], 2);
    assert_eq!(by_id(&resps3, 10)["result"]["structuredContent"]["kpi"]["totalRequests"], 3);

    // 5b. sessionFilter, SQL sortBy/sortDir, and invalid sortBy rejection
    let resps4 = send_mcp_requests(
        &data,
        &home,
        &[
            json!({"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"ui_query","arguments":{"action":"query","range":"all","sessionFilter":"pi-sess-1","sortBy":"cost","sortDir":"asc"}}}),
            json!({"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"ui_query","arguments":{"action":"query","range":"all","sessionFilter":"pi-sess-1","sortBy":"cost","sortDir":"desc"}}}),
            json!({"jsonrpc":"2.0","id":14,"method":"tools/call","params":{"name":"ui_query","arguments":{"action":"query","range":"all","sortBy":"bogus"}}}),
        ],
    );
    let sess_asc = &by_id(&resps4, 12)["result"]["structuredContent"];
    assert_eq!(sess_asc["kpi"]["totalRequests"], 2);
    let asc_logs = sess_asc["logs"].as_array().unwrap();
    assert_eq!(asc_logs.len(), 2);
    assert!(asc_logs.iter().all(|r| r["sessionId"] == "pi-sess-1"));
    assert!(asc_logs[0]["costMicroUsd"].as_i64().unwrap() < asc_logs[1]["costMicroUsd"].as_i64().unwrap());

    let sess_desc = &by_id(&resps4, 13)["result"]["structuredContent"];
    let desc_logs = sess_desc["logs"].as_array().unwrap();
    assert!(desc_logs[0]["costMicroUsd"].as_i64().unwrap() > desc_logs[1]["costMicroUsd"].as_i64().unwrap());
    assert_eq!(by_id(&resps4, 14)["error"]["code"], -32602);

    // 6. Codex incremental append preserves session_id/model/provider and deduplicates last total_token_usage
    let mut codex_append = fs::OpenOptions::new().append(true).open(&codex_file).unwrap();
    let tot2 = json!({"input_tokens":800,"cached_input_tokens":200,"output_tokens":450,"reasoning_output_tokens":100});
    let last2 = json!({"input_tokens":300,"cached_input_tokens":0,"output_tokens":150,"reasoning_output_tokens":0});
    writeln!(
        codex_append,
        "{}\n{}",
        json!({"type":"event_msg","timestamp":today_iso,"payload":{"type":"token_count","info":{"total_token_usage":total_usage,"last_token_usage":total_usage}}}),
        json!({"type":"event_msg","timestamp":today_iso,"payload":{"type":"token_count","info":{"total_token_usage":tot2,"last_token_usage":last2}}}),
    )
    .unwrap();
    drop(codex_append);
    let sync2 = Command::new(BIN)
        .args(["sync", "--data-dir", data.to_str().unwrap(), "--home-dir", home.to_str().unwrap()])
        .output()
        .unwrap();
    let sync2_json: Value = serde_json::from_slice(&sync2.stdout).unwrap();
    assert_eq!(sync2_json["inserted"], 1, "expected exactly 1 new codex row after dedup: {sync2_json}");

    let _ = fs::remove_dir_all(&root);
}
