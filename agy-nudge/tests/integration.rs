use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const BIN: &str = env!("CARGO_BIN_EXE_agy-nudge");

struct Fixture {
    tmp: PathBuf,
    adp: PathBuf,
    pd: PathBuf,
    log: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tmp = std::env::temp_dir().join(format!(
            "agy-nudge-it-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let adp = tmp.join("adp");
        let pd = tmp.join("pd");
        let log = adp.join(".system_generated/logs/transcript.jsonl");
        let root = tmp.join("plugin");
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::create_dir_all(&root).unwrap();
        Self {
            tmp,
            adp,
            pd,
            log,
            root,
        }
    }

    fn append_line(&self, obj: Value) {
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .unwrap();
        writeln!(f, "{obj}").unwrap();
    }

    fn run_hook(&self, payload: Value) -> Value {
        let mut child = Command::new(BIN)
            .env("PLUGIN_DATA", &self.pd)
            .env("PLUGIN_ROOT", &self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn payload(&self, cid: &str, inv: u64, steps: u64, user: &str, model: &str) -> Value {
        json!({
            "conversationId": cid,
            "artifactDirectoryPath": self.adp.display().to_string(),
            "transcriptPath": self.log.display().to_string(),
            "lastUserInput": user,
            "modelName": model,
            "invocationNum": inv,
            "initialNumSteps": steps,
        })
    }

    fn events(&self) -> Vec<Value> {
        let raw = fs::read_to_string(self.pd.join("events.jsonl")).unwrap_or_default();
        raw.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn write_settings(&self, obj: Value) {
        fs::write(self.root.join("settings.json"), obj.to_string()).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.tmp);
    }
}

#[test]
fn fail_open_on_malformed_inputs_and_legacy_settings_ignored() {
    for bad in [
        "",
        "{broken",
        "[]",
        "{}",
        r#"{"invocationNum":-1}"#,
        r#"{"a":1} trailing"#,
    ] {
        let mut child = Command::new(BIN)
            .env_remove("PLUGIN_DATA")
            .env_remove("PLUGIN_ROOT")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(bad.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "{}");
    }

    let fx = Fixture::new("legacy-settings");
    fx.write_settings(json!({
        "calls_threshold": 10,
        "format": "old template",
        "format_line": "old line",
        "actions": {"strict1": "old"},
        "strict_models": ["gemini"],
        "skip_empty": "no_ui_session"
    }));
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"hi"}));
    assert_eq!(fx.run_hook(fx.payload("leg", 0, 1, "hi", "gemini-4-neon-high")), json!({}));
    assert!(!fx.pd.join("errors.log").exists());

    // Invalid JSON still logs error and fails open.
    fs::write(fx.root.join("settings.json"), "{broken").unwrap();
    assert_eq!(fx.run_hook(fx.payload("leg2", 0, 1, "hi", "gemini-4-neon-high")), json!({}));
    assert!(fs::read_to_string(fx.pd.join("errors.log"))
        .unwrap()
        .contains("invalid settings.json"));
}

#[test]
fn quiet_fuse_1line_nudge_silent_breaker_and_recovery() {
    let fx = Fixture::new("breaker");
    // Default thresholds: 7 calls, 105s, min_calls=3, max_llm_nudges=4, consec_ignored_cap=2.
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"go"}));
    assert_eq!(fx.run_hook(fx.payload("b1", 0, 1, "go", "gemini-4-neon-high")), json!({}));

    let mut step = 1u64;
    let mut inv = 1u64;
    let push_silent = |step: &mut u64, inv: &mut u64, tool: &str| {
        fx.append_line(json!({"step_index":*step,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":tool}]}));
        *step += 1;
        let out = fx.run_hook(fx.payload("b1", *inv, *step, "go", "gemini-4-neon-high"));
        *inv += 1;
        out
    };

    // 1..6 silent calls stay quiet.
    for _ in 0..6 {
        assert_eq!(push_silent(&mut step, &mut inv, "read_file"), json!({}));
    }
    // 7th silent call -> LLM nudge #1 (context-aware 1-line with tool counts and turn-end exemption).
    let n1 = push_silent(&mut step, &mut inv, "run_command");
    let msg1 = n1["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    assert!(msg1.starts_with("[agy-nudge] 7 silent calls ("));
    assert!(msg1.contains("read_file(6)"));
    assert!(msg1.contains("run_command(1)"));
    assert!(msg1.contains("Progress Reporting"));
    assert!(msg1.contains("≤24字正体实质进展"));
    assert!(msg1.contains("若即将直接最终答复则忽略"));
    assert_eq!(msg1.lines().count(), 1);

    // Ignore nudge #1 for 7 more calls -> LLM nudge #2.
    for _ in 0..6 {
        assert_eq!(push_silent(&mut step, &mut inv, "read_file"), json!({}));
    }
    let n2 = push_silent(&mut step, &mut inv, "edit_file");
    assert!(n2["injectSteps"][0]["systemMessage"]["systemMessage"].is_string());
    assert_eq!(fx.events().last().unwrap()["comply"], "ignored");

    // Ignore nudge #2 for 7 more calls -> silent circuit breaker (`cap_breaker`, zero output!).
    for _ in 0..6 {
        assert_eq!(push_silent(&mut step, &mut inv, "read_file"), json!({}));
    }
    assert_eq!(push_silent(&mut step, &mut inv, "run_command"), json!({}));
    assert_eq!(fx.events().last().unwrap()["act"], "cap_breaker");

    // Subsequent silent call stays `cap_breaker` (silent_calls continues incrementing without resetting).
    assert_eq!(push_silent(&mut step, &mut inv, "read_file"), json!({}));
    assert_eq!(fx.events().last().unwrap()["act"], "cap_breaker");
    assert_eq!(fx.events().last().unwrap()["calls"], 8);

    // Visible content resets consec_ignored=0 and recovers nudging for remaining turn budget.
    fx.append_line(json!({"step_index":step,"source":"MODEL","type":"PLANNER_RESPONSE","content":"阶段进展汇报","tool_calls":[{"name":"read_file"}]}));
    step += 1;
    assert_eq!(fx.run_hook(fx.payload("b1", inv, step, "go", "gemini-4-neon-high")), json!({}));
    inv += 1;

    for _ in 0..6 {
        assert_eq!(push_silent(&mut step, &mut inv, "read_file"), json!({}));
    }
    let n3 = push_silent(&mut step, &mut inv, "edit_file");
    assert!(n3["injectSteps"][0]["systemMessage"]["systemMessage"].is_string());
    assert_eq!(fx.events().last().unwrap()["act"], "nudge_calls");
    assert_eq!(fx.events().last().unwrap()["n"], 3);
}

#[test]
fn queued_user_input_causes_zero_rebuilds_and_zero_premature_nudges() {
    let fx = Fixture::new("queued-ui");
    fx.write_settings(json!({"calls_threshold": 3}));
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"old"}));
    assert_eq!(fx.run_hook(fx.payload("q1", 0, 1, "old", "gemini-4-neon-high")), json!({}));

    // Simulated host lag: lastUserInput switches to "new" on inv=1.
    fx.append_line(json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    assert_eq!(fx.run_hook(fx.payload("q1", 1, 2, "new", "gemini-4-neon-high")), json!({}));
    assert!(fx.events().last().unwrap().get("rebuild").is_none());

    // Add 1 more silent call, then a mid-turn queued explicit USER_INPUT.
    fx.append_line(json!({"step_index":2,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    assert_eq!(fx.run_hook(fx.payload("q1", 2, 3, "new", "gemini-4-neon-high")), json!({}));
    fx.append_line(json!({"step_index":3,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"interrupt"}));
    fx.append_line(json!({"step_index":4,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    assert_eq!(fx.run_hook(fx.payload("q1", 3, 5, "interrupt", "gemini-4-neon-high")), json!({}));
    let last = fx.events().pop().unwrap();
    assert!(last.get("rebuild").is_none());
    assert_eq!(last["act"], "below");
    assert_eq!(last["calls"], 1);
}

#[test]
fn adaptive_tail_rebuild_over_128k_derives_accurate_calls() {
    let fx = Fixture::new("tail-rebuild");
    fx.write_settings(json!({"calls_threshold": 3}));
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"go"}));
    let pad = "a".repeat(35_000);
    // ~280 KiB of GENERIC lines (> 128 KiB initial window, < 512 KiB second window).
    for i in 1..=8u64 {
        fx.append_line(json!({"step_index":i,"source":"MODEL","type":"GENERIC","content":pad}));
    }
    fx.append_line(json!({"step_index":9,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    // Cold start at inv=9: old anchor_inv=0 bug would fire calls=9 >= 3; v0.2.0 derives calls=1!
    let out = fx.run_hook(fx.payload("rb", 9, 10, "go", "gemini-4-neon-high"));
    assert_eq!(out, json!({}));
    let ev = fx.events().pop().unwrap();
    assert_eq!(ev["rebuild"], "cold_start");
    assert_eq!(ev["calls"], 1);
    assert_eq!(ev["act"], "below");
}

#[test]
fn checkpoint_does_not_reset_turn_nudge_budget() {
    let fx = Fixture::new("checkpoint");
    fx.write_settings(json!({"calls_threshold": 2, "max_llm_nudges_per_turn": 1, "consec_ignored_cap": 2}));
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"go"}));
    fx.run_hook(fx.payload("cp", 0, 1, "go", "gemini-4-neon-high"));

    fx.append_line(json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("cp", 1, 2, "go", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":2,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    assert!(fx.run_hook(fx.payload("cp", 2, 3, "go", "gemini-4-neon-high")).get("injectSteps").is_some());

    // Mid-turn CHECKPOINT must NOT reset llm_nudges budget!
    fx.append_line(json!({"step_index":3,"source":"SYSTEM","type":"CHECKPOINT","content":"compacted"}));
    fx.append_line(json!({"step_index":4,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("cp", 3, 5, "go", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":5,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    assert_eq!(fx.run_hook(fx.payload("cp", 4, 6, "go", "gemini-4-neon-high")), json!({}));
    assert_eq!(fx.events().last().unwrap()["act"], "cap");
    assert_eq!(fx.events().last().unwrap()["n"], 1);
}

#[test]
fn meta_tools_skip_and_reset_tools_clear_silence() {
    let fx = Fixture::new("tools");
    fx.write_settings(json!({"calls_threshold": 3}));
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"go"}));
    fx.run_hook(fx.payload("tl", 0, 1, "go", "gemini-4-neon-high"));

    // 1 real work call.
    fx.append_line(json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("tl", 1, 2, "go", "gemini-4-neon-high"));
    assert_eq!(fx.events().last().unwrap()["calls"], 1);

    // Pure meta-tool calls (including exit_plan_mode) must NOT advance or reset silent_calls.
    for (idx, tool) in [
        "update_steps",
        "update_focus",
        "enter_plan_mode",
        "exit_plan_mode",
        "manage_task",
    ]
    .iter()
    .enumerate()
    {
        let step = 2 + idx as u64;
        fx.append_line(json!({"step_index":step,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":tool}]}));
        assert_eq!(fx.run_hook(fx.payload("tl", 2 + idx as u64, step + 1, "go", "gemini-4-helium-high")), json!({}));
        let ev = fx.events().pop().unwrap();
        assert_eq!(ev["calls"], 1);
        assert_eq!(ev["meta_skip"], 1);
    }

    // ask_question resets silence anchor cleanly.
    fx.append_line(json!({"step_index":7,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"ask_question"}]}));
    assert_eq!(fx.run_hook(fx.payload("tl", 7, 8, "go", "gemini-4-helium-high")), json!({}));
    assert_eq!(fx.events().last().unwrap()["calls"], 0);
}

#[test]
fn subagent_fingerprint_locks_but_session_start_does_not() {
    let fx = Fixture::new("subagent");
    fx.append_line(json!({"step_index":0,"source":"SYSTEM","type":"SYSTEM_MESSAGE","content":"[Message] sender=parent-uuid hello"}));
    assert_eq!(fx.run_hook(fx.payload("sub1", 0, 1, "non-empty prompt", "gemini-4-neon-high")), json!({}));
    assert!(fx.events().is_empty());

    // Subsequent call exits silently even with non-empty lastUserInput.
    fx.append_line(json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    assert_eq!(fx.run_hook(fx.payload("sub1", 1, 2, "non-empty prompt", "gemini-4-neon-high")), json!({}));
    assert!(fx.events().is_empty());

    // Main session whose step 0 is a SessionStart hook (no sender=) must NOT be treated as subagent.
    let fx2 = Fixture::new("session-start");
    fx2.append_line(json!({"step_index":0,"source":"SYSTEM","type":"SYSTEM_MESSAGE","content":"Welcome!"}));
    fx2.append_line(json!({"step_index":1,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"hi"}));
    assert_eq!(fx2.run_hook(fx2.payload("main1", 0, 2, "hi", "gemini-4-neon-high")), json!({}));
    assert_eq!(fx2.events().len(), 1);
    assert_eq!(fx2.events()[0]["act"], "turn_start");
}

#[test]
fn lazy_turn_end_compliance_and_hollow_telemetry() {
    let fx = Fixture::new("turn-end-hollow");
    fx.write_settings(json!({"calls_threshold": 2}));
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"t1"}));
    fx.run_hook(fx.payload("te", 0, 1, "t1", "gemini-4-neon-high"));

    fx.append_line(json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("te", 1, 2, "t1", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":2,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    assert!(fx.run_hook(fx.payload("te", 2, 3, "t1", "gemini-4-neon-high")).get("injectSteps").is_some());

    // Model ends turn 1 with a hollow reply (telemetry flags hollow=1, lazy turn-end marks comply="turn_end").
    fx.append_line(json!({"step_index":3,"source":"MODEL","type":"PLANNER_RESPONSE","content":"\\(\\color{#3B7691}{\\rule[-1.5pt]{2.5pt}{10pt}}\\) *正在等待 build 完成*"}));
    fx.append_line(json!({"step_index":4,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"t2"}));
    assert_eq!(fx.run_hook(fx.payload("te", 0, 5, "t2", "gemini-4-neon-high")), json!({}));
    let turn2 = fx.events().pop().unwrap();
    assert_eq!(turn2["act"], "turn_start");
    assert_eq!(turn2["comply"], "turn_end");
    assert_eq!(turn2["hollow"], 1);

    // Mid-turn hollow reply still resets anchor and records hollow=1.
    fx.append_line(json!({"step_index":5,"source":"MODEL","type":"PLANNER_RESPONSE","content":"正在等待测试输出"}));
    fx.run_hook(fx.payload("te", 1, 6, "t2", "gemini-4-neon-high"));
    let mid = fx.events().pop().unwrap();
    assert_eq!(mid["calls"], 0);
    assert_eq!(mid["hollow"], 1);
}

#[test]
fn cli_status_reports_v3_metrics() {
    let fx = Fixture::new("cli-v3");
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"go"}));
    fx.run_hook(fx.payload("s1", 0, 1, "go", "gemini-4-neon-high"));

    let st_text = Command::new(BIN)
        .args(["status"])
        .env("PLUGIN_DATA", &fx.pd)
        .env("PLUGIN_ROOT", &fx.root)
        .output()
        .unwrap();
    assert!(st_text.status.success());
    let txt = String::from_utf8(st_text.stdout).unwrap();
    assert!(txt.contains(&format!("[agy-nudge status v{} (schema v3)]", env!("CARGO_PKG_VERSION"))));
    assert!(txt.contains("\ncalls_threshold: 7\n"));
    assert!(txt.contains("\n[compliance]\n"));
    assert!(txt.contains("\n[silence]\n"));
    assert!(txt.contains("\nmodel_handoffs: 0\n"));

    let st_json = Command::new(BIN)
        .args(["status", "--json"])
        .env("PLUGIN_DATA", &fx.pd)
        .env("PLUGIN_ROOT", &fx.root)
        .output()
        .unwrap();
    let parsed: Value = serde_json::from_slice(&st_json.stdout).unwrap();
    assert_eq!(parsed["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(parsed["schema_version"], 3);
    assert_eq!(parsed["active_conversations"]["main"], 1);
}

#[test]
fn status_counts_legacy_and_prune_cleans_v2_while_keeping_v3() {
    let fx = Fixture::new("prune-v2");
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"go"}));
    fx.run_hook(fx.payload("v3conv", 0, 1, "go", "gemini-4-neon-high"));

    let ev_path = fx.pd.join("events.jsonl");
    let bak_path = fx.pd.join("events.jsonl.1");
    let mut existing = fs::read_to_string(&ev_path).unwrap();
    existing.push_str(
        r#"{"v":2,"ts":1.0,"cid":"old1","inv":0,"ms":0.1,"act":"turn_start","has_ui":1,"model":"m","calls":0,"sec":0.0,"n":0}"#,
    );
    existing.push('\n');
    existing.push_str(
        r#"{"v":2,"ts":2.0,"cid":"old2","inv":1,"ms":0.2,"act":"below","has_ui":1,"model":"m","calls":1,"sec":1.0,"n":0}"#,
    );
    existing.push('\n');
    fs::write(&ev_path, existing).unwrap();
    fs::write(
        &bak_path,
        "{\"v\":2,\"ts\":0.5,\"cid\":\"old0\",\"inv\":0,\"ms\":0.1,\"act\":\"turn_start\"}\n",
    )
    .unwrap();
    let old_state = fx.pd.join("state/old_v2.json");
    fs::write(&old_state, r#"{"v":2}"#).unwrap();

    let st_before = Command::new(BIN)
        .args(["status", "--json"])
        .env("PLUGIN_DATA", &fx.pd)
        .env("PLUGIN_ROOT", &fx.root)
        .output()
        .unwrap();
    let before: Value = serde_json::from_slice(&st_before.stdout).unwrap();
    assert_eq!(before["events"]["total"], 1);
    assert_eq!(before["events"]["legacy_events_skipped"], 3);

    let pr_out = Command::new(BIN)
        .args(["prune", "--json"])
        .env("PLUGIN_DATA", &fx.pd)
        .env("PLUGIN_ROOT", &fx.root)
        .output()
        .unwrap();
    assert!(pr_out.status.success());
    let pr: Value = serde_json::from_slice(&pr_out.stdout).unwrap();
    assert_eq!(pr["removed_state_files"], 1);
    assert_eq!(pr["dropped_legacy_events"], 3);
    assert_eq!(pr["kept_v3_events"], 1);
    assert!(pr["bytes_reclaimed"].as_u64().unwrap() > 0);
    assert!(!bak_path.exists());
    assert!(!old_state.exists());
    assert!(fx.pd.join("state/v3conv.json").exists());

    let st_after = Command::new(BIN)
        .args(["status", "--json"])
        .env("PLUGIN_DATA", &fx.pd)
        .env("PLUGIN_ROOT", &fx.root)
        .output()
        .unwrap();
    let after: Value = serde_json::from_slice(&st_after.stdout).unwrap();
    assert_eq!(after["events"]["total"], 1);
    assert_eq!(after["events"]["legacy_events_skipped"], 0);
}

#[test]
fn turn_budget_cap_stays_silent_for_compliant_model() {
    let fx = Fixture::new("turn-cap-silent");
    fx.write_settings(json!({
        "calls_threshold": 2,
        "max_llm_nudges_per_turn": 2,
        "consec_ignored_cap": 2
    }));
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"go"}));
    fx.run_hook(fx.payload("pc", 0, 1, "go", "gemini-4-neon-high"));

    // Nudge #1 + immediate compliance.
    fx.append_line(json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("pc", 1, 2, "go", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":2,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    assert!(fx.run_hook(fx.payload("pc", 2, 3, "go", "gemini-4-neon-high")).get("injectSteps").is_some());
    fx.append_line(json!({"step_index":3,"source":"MODEL","type":"PLANNER_RESPONSE","content":"先看配置","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("pc", 3, 4, "go", "gemini-4-neon-high"));
    assert_eq!(fx.events().last().unwrap()["comply"], "immediate");

    // Nudge #2 + immediate compliance (budget now exhausted, consec_ignored == 0).
    fx.append_line(json!({"step_index":4,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"edit_file"}]}));
    fx.run_hook(fx.payload("pc", 4, 5, "go", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":5,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"run_command"}]}));
    assert!(fx.run_hook(fx.payload("pc", 5, 6, "go", "gemini-4-neon-high")).get("injectSteps").is_some());
    fx.append_line(json!({"step_index":6,"source":"MODEL","type":"PLANNER_RESPONSE","content":"继续校验","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("pc", 6, 7, "go", "gemini-4-neon-high"));
    assert_eq!(fx.events().last().unwrap()["comply"], "immediate");

    // Subsequent silent stretch hits silent `cap` (zero output, zero mechanical bars).
    fx.append_line(json!({"step_index":7,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("pc", 7, 8, "go", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":8,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    assert_eq!(fx.run_hook(fx.payload("pc", 8, 9, "go", "gemini-4-neon-high")), json!({}));
    assert_eq!(fx.events().last().unwrap()["act"], "cap");
}

#[test]
fn model_handoff_preserves_silence_and_annotates_nudge() {
    let fx = Fixture::new("handoff");
    fx.write_settings(json!({"calls_threshold": 3}));
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"plan"}));
    fx.run_hook(fx.payload("hf", 0, 1, "plan", "gemini-4-neon-high"));

    // 2 silent reads during planning (parallel batch of 2 read_file counts as 2).
    fx.append_line(json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"},{"name":"read_file"}]}));
    fx.run_hook(fx.payload("hf", 1, 2, "plan", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":2,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"exit_plan_mode"}]}));
    assert_eq!(fx.run_hook(fx.payload("hf", 2, 3, "plan", "gemini-4-neon-high")), json!({}));
    assert_eq!(fx.events().last().unwrap()["calls"], 1);
    assert_eq!(fx.events().last().unwrap()["meta_skip"], 1);

    // Handoff to execution model on inv=3 sets handoff=true while preserving silent_calls.
    fx.append_line(json!({"step_index":3,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"edit_file"}]}));
    assert_eq!(fx.run_hook(fx.payload("hf", 3, 4, "plan", "gemini-helium-xhigh")), json!({}));
    let ev_ho = fx.events().pop().unwrap();
    assert_eq!(ev_ho["handoff"], true);
    assert_eq!(ev_ho["calls"], 2);

    // Next work call hits threshold=3 and includes tool counts.
    fx.append_line(json!({"step_index":4,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"run_command"}]}));
    let n1 = fx.run_hook(fx.payload("hf", 4, 5, "plan", "gemini-helium-xhigh"));
    let msg = n1["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    assert!(msg.starts_with("[agy-nudge] 3 silent calls ("));
    assert!(msg.contains("read_file(2)"));
    assert!(msg.contains("edit_file(1)"));
    assert!(msg.contains("run_command(1)"));

    // Immediate handoff on the nudge step itself also includes `; model handoff`.
    fx.append_line(json!({"step_index":5,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("hf", 5, 6, "plan", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":6,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("hf", 6, 7, "plan", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":7,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    let n2 = fx.run_hook(fx.payload("hf", 7, 8, "plan", "gemini-helium-xhigh"));
    let msg2 = n2["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    assert!(msg2.contains("model handoff"));
}

#[test]
fn turn_end_silence_recorded_and_status_includes_nudged_streaks() {
    let fx = Fixture::new("silence-stats");
    fx.write_settings(json!({"calls_threshold": 3}));
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"t1"}));
    fx.run_hook(fx.payload("ss", 0, 1, "t1", "gemini-4-neon-high"));

    // 3 silent calls trigger nudge_calls (calls=3 must appear in [silence]).
    for i in 1..=3u64 {
        fx.append_line(json!({"step_index":i,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
        fx.run_hook(fx.payload("ss", i, i + 1, "t1", "gemini-4-neon-high"));
    }

    // Trailing 2 silent calls before turn ends (no pending nudge reset yet) -> recorded on next inv=0.
    fx.append_line(json!({"step_index":4,"source":"MODEL","type":"PLANNER_RESPONSE","content":"先推进","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("ss", 4, 5, "t1", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":5,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("ss", 5, 6, "t1", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":6,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.append_line(json!({"step_index":7,"source":"MODEL","type":"PLANNER_RESPONSE","content":"完成","tool_calls":[]}));
    fx.append_line(json!({"step_index":8,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"t2"}));
    fx.run_hook(fx.payload("ss", 0, 9, "t2", "gemini-4-neon-high"));
    assert_eq!(fx.events().last().unwrap()["silent_streak_calls"], 2);

    let st_json = Command::new(BIN)
        .args(["status", "--json"])
        .env("PLUGIN_DATA", &fx.pd)
        .env("PLUGIN_ROOT", &fx.root)
        .output()
        .unwrap();
    let st: Value = serde_json::from_slice(&st_json.stdout).unwrap();
    assert_eq!(st["silence"]["calls_max"], 3.0);
}

#[test]
fn cli_tail_and_doctor_commands() {
    let fx = Fixture::new("tail-doctor");
    fx.write_settings(json!({"calls_threshold": 2}));
    fx.append_line(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"go"}));
    fx.run_hook(fx.payload("td-alpha", 0, 1, "go", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("td-alpha", 1, 2, "go", "gemini-4-neon-high"));
    fx.append_line(json!({"step_index":2,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"read_file"}]}));
    fx.run_hook(fx.payload("td-alpha", 2, 3, "go", "gemini-4-neon-high"));

    let tail_out = Command::new(BIN)
        .args(["tail", "5", "--nudges", "--cid", "td-a", "--json"])
        .env("PLUGIN_DATA", &fx.pd)
        .env("PLUGIN_ROOT", &fx.root)
        .output()
        .unwrap();
    assert!(tail_out.status.success());
    let rows: Vec<Value> = serde_json::from_slice(&tail_out.stdout).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["act"], "nudge_calls");

    let real_plugin_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("plugin");
    let doc_ok = Command::new(BIN)
        .args(["doctor", "--json"])
        .env("PLUGIN_DATA", &fx.pd)
        .env("PLUGIN_ROOT", &real_plugin_root)
        .output()
        .unwrap();
    assert!(doc_ok.status.success());
    let rep_ok: Value = serde_json::from_slice(&doc_ok.stdout).unwrap();
    assert_eq!(rep_ok["ok"], true);
    assert!(rep_ok.get("fallback_preview").is_none());

    // Version mismatch makes doctor exit non-zero.
    fs::write(fx.root.join("plugin.json"), r#"{"version":"0.0.1"}"#).unwrap();
    let doc_bad = Command::new(BIN)
        .args(["doctor"])
        .env("PLUGIN_DATA", &fx.pd)
        .env("PLUGIN_ROOT", &fx.root)
        .output()
        .unwrap();
    assert!(!doc_bad.status.success());
    assert!(String::from_utf8(doc_bad.stdout).unwrap().contains("issues_found"));
}
