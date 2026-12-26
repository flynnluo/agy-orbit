use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const BIN: &str = env!("CARGO_BIN_EXE_agy-nudge");
const BASE_TS: &str = "2026-12-21T12:00:";

struct Fixture {
    tmp: PathBuf,
    adp: PathBuf,
    pd: PathBuf,
    log: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("agy-nudge-it-{tag}-{}-{nanos}", std::process::id()));
        let adp = tmp.join("adp");
        let pd = tmp.join("pd");
        let log = adp.join(".system_generated/logs/transcript.jsonl");
        let root = tmp.join("plugin");
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::create_dir_all(&root).unwrap();
        Self { tmp, adp, pd, log, root }
    }

    fn append_line(&self, obj: Value) {
        let mut f = OpenOptions::new().create(true).append(true).open(&self.log).unwrap();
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
        child.stdin.take().unwrap().write_all(payload.to_string().as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn payload(&self, cid: &str, inv: u64, user: &str, model: &str) -> Value {
        json!({
            "conversationId": cid,
            "artifactDirectoryPath": self.adp.display().to_string(),
            "transcriptPath": self.log.display().to_string(),
            "lastUserInput": user,
            "modelName": model,
            "invocationNum": inv,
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
fn fail_open_on_malformed_inputs() {
    for bad in ["", "{broken", "[]", "{}", r#"{"invocationNum":-1}"#, r#"{"a":1} trailing"#] {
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
}

#[test]
fn structured_kv_strict_chain_and_post_nudge_tracking() {
    let fx = Fixture::new("strict-chain");
    fx.append_line(json!({"step_index":0,"type":"USER_INPUT","created_at":format!("{BASE_TS}00Z"),"content":"go"}));
    assert_eq!(fx.run_hook(fx.payload("c1", 0, "go", "gemini-pro")), json!({}));

    for i in 0..6u64 {
        fx.append_line(json!({"step_index":2*i+1,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}{:02}Z", i*2+1),"content":""}));
        fx.append_line(json!({"step_index":2*i+2,"type":"GENERIC","created_at":format!("{BASE_TS}{:02}Z", i*2+2),"content":"ok"}));
    }
    let out1 = fx.run_hook(fx.payload("c1", 6, "go", "gemini-pro"));
    let msg1 = out1["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    let lines1: Vec<&str> = msg1.lines().collect();
    assert_eq!(lines1[0], "[agy-nudge]");
    assert_eq!(lines1[1], "level: 1/2");
    assert_eq!(lines1[2], "mode: strict");
    assert_eq!(lines1[3], "trigger: calls");
    assert_eq!(lines1[4], "anchor: turn");
    assert_eq!(lines1[5], "calls: 6");
    assert!(lines1[6].starts_with("active_s: "));
    assert_eq!(lines1[7], "status: 无可见进展");
    assert_eq!(lines1[8], "format:");
    assert_eq!(lines1[9], "> <一句自然进展>");
    assert!(lines1[10].starts_with("action: "));
    assert_eq!(lines1.len(), 11);
    assert!(!msg1.contains("若已汇报"));

    // Visible reply after level 1 resets streak to 0, so next silence starts at level 1/2 again.
    fx.append_line(json!({"step_index":13,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}20Z"),"content":"> 已完成排查，继续修改"}));
    assert_eq!(fx.run_hook(fx.payload("c1", 7, "go", "gemini-pro")), json!({}));

    for i in 7..13u64 {
        fx.append_line(json!({"step_index":2*i+1,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}{:02}Z", i*2+10),"content":""}));
        fx.append_line(json!({"step_index":2*i+2,"type":"GENERIC","created_at":format!("{BASE_TS}{:02}Z", i*2+11),"content":"ok"}));
    }
    let out2 = fx.run_hook(fx.payload("c1", 13, "go", "gemini-pro"));
    let msg2 = out2["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    assert!(msg2.contains("\nlevel: 1/2\n"), "expected reset streak level 1: {msg2}");
    assert!(msg2.contains("\nanchor: content\n"), "expected content anchor: {msg2}");
    assert!(msg2.contains("\nstatus: 再次静默\n"), "expected 再次静默: {msg2}");
    assert!(msg2.contains("\n> <一句自然进展>\n"));

    // Ignoring level 1 escalates to level 2/2 with > **Label** · <短主题> multi-line template.
    for i in 13..19u64 {
        fx.append_line(json!({"step_index":2*i+1,"type":"PLANNER_RESPONSE","created_at":format!("2026-12-21T12:01:{:02}Z", (i-13)*2+1),"content":""}));
        fx.append_line(json!({"step_index":2*i+2,"type":"GENERIC","created_at":format!("2026-12-21T12:01:{:02}Z", (i-13)*2+2),"content":"ok"}));
    }
    let out3 = fx.run_hook(fx.payload("c1", 19, "go", "gemini-pro"));
    let msg3 = out3["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    let lines3: Vec<&str> = msg3.lines().collect();
    assert_eq!(lines3[1], "level: 2/2");
    assert_eq!(lines3[4], "anchor: nudge");
    assert_eq!(lines3[7], "status: 仍未汇报");
    assert_eq!(lines3[8], "format:");
    assert_eq!(lines3[9], "> **<English Label>** · <短主题>\\");
    assert_eq!(lines3[10], "> &ensp;• Done: <事实>\\");
    assert_eq!(lines3[11], "> &ensp;• Finding: <可选>\\");
    assert_eq!(lines3[12], "> &ensp;• Blocker: <仅阻塞>\\");
    assert_eq!(lines3[13], "> &ensp;• Next: <动作>");
    assert!(lines3[14].starts_with("action: 立即随下批 tool call 按 format 输出阶段汇报"));

    // Ignoring level 2 hits cap_streak (not permanent turn cap).
    for i in 19..25u64 {
        fx.append_line(json!({"step_index":2*i+1,"type":"PLANNER_RESPONSE","created_at":format!("2026-12-21T12:01:{:02}Z", (i-13)*2+1),"content":""}));
        fx.append_line(json!({"step_index":2*i+2,"type":"GENERIC","created_at":format!("2026-12-21T12:01:{:02}Z", (i-13)*2+2),"content":"ok"}));
    }
    assert_eq!(fx.run_hook(fx.payload("c1", 25, "go", "gemini-pro")), json!({}));
    assert_eq!(fx.events().last().unwrap()["act"], "cap_streak");

    // Visible content recovers from cap_streak and allows the 4th nudge (total turn cap).
    fx.append_line(json!({"step_index":51,"type":"PLANNER_RESPONSE","created_at":"2026-12-21T12:01:40Z","content":"> **Checkpoint** · 核心排查\\\n> &ensp;• Done: ok\\\n> &ensp;• Next: continue"}));
    assert_eq!(fx.run_hook(fx.payload("c1", 26, "go", "gemini-pro")), json!({}));
    for i in 26..32u64 {
        fx.append_line(json!({"step_index":2*i+1,"type":"PLANNER_RESPONSE","created_at":format!("2026-12-21T12:01:{:02}Z", 41 + (i-26)*2),"content":""}));
        fx.append_line(json!({"step_index":2*i+2,"type":"GENERIC","created_at":format!("2026-12-21T12:01:{:02}Z", 42 + (i-26)*2),"content":"ok"}));
    }
    let out4 = fx.run_hook(fx.payload("c1", 32, "go", "gemini-pro"));
    let msg4 = out4["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    assert!(msg4.contains("\nlevel: 1/2\n"), "expected recovered level 1: {msg4}");

    // Even after recovering streak again, hitting max_nudges_per_turn=4 returns cap/cap_fast.
    fx.append_line(json!({"step_index":65,"type":"PLANNER_RESPONSE","created_at":"2026-12-21T12:02:00Z","content":"> 继续推进验证"}));
    assert_eq!(fx.run_hook(fx.payload("c1", 33, "go", "gemini-pro")), json!({}));
    for i in 33..39u64 {
        fx.append_line(json!({"step_index":2*i+1,"type":"PLANNER_RESPONSE","created_at":format!("2026-12-21T12:02:{:02}Z", 1 + (i-33)*2),"content":""}));
        fx.append_line(json!({"step_index":2*i+2,"type":"GENERIC","created_at":format!("2026-12-21T12:02:{:02}Z", 2 + (i-33)*2),"content":"ok"}));
    }
    assert_eq!(fx.run_hook(fx.payload("c1", 39, "go", "gemini-pro")), json!({}));
    let last_act = fx.events().last().unwrap()["act"].as_str().unwrap().to_owned();
    assert!(last_act == "cap" || last_act == "cap_fast", "expected cap or cap_fast, got {last_act}");

    let evs = fx.events();
    assert!(evs.iter().filter(|e| e["post_nudge"] == 1).count() >= 3);
    assert_eq!(evs.iter().filter(|e| e["rebuilt"] == 1).count(), 0);
}

#[test]
fn empty_format_omits_format_block() {
    let fx = Fixture::new("empty-format");
    fx.write_settings(json!({"calls_threshold": 1, "format_line": "", "format": ""}));
    fx.append_line(json!({"step_index":0,"type":"USER_INPUT","created_at":format!("{BASE_TS}00Z"),"content":"go"}));
    assert_eq!(fx.run_hook(fx.payload("f1", 0, "go", "gemini-pro")), json!({}));
    fx.append_line(json!({"step_index":1,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}01Z"),"content":""}));
    let out1 = fx.run_hook(fx.payload("f1", 1, "go", "gemini-pro"));
    let msg1 = out1["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    assert!(!msg1.contains("\nformat:\n"), "unexpected format block: {msg1}");
    assert!(!msg1.contains("按 format"), "dangling format ref: {msg1}");
    assert!(msg1.contains("按规则单行输出"), "expected level-1 fallback action: {msg1}");
    assert_eq!(msg1.lines().count(), 9);

    fx.append_line(json!({"step_index":2,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}02Z"),"content":""}));
    let out2 = fx.run_hook(fx.payload("f1", 2, "go", "gemini-pro"));
    let msg2 = out2["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    assert!(msg2.contains("\nlevel: 2/2\n"));
    assert!(!msg2.contains("\nformat:\n"), "unexpected format block: {msg2}");
    assert!(!msg2.contains("按 format"), "dangling format ref: {msg2}");
    assert!(msg2.contains("按规则阶段短分行输出"), "expected level-2 fallback action: {msg2}");
    assert_eq!(msg2.lines().count(), 9);
}

#[test]
fn no_spurious_rebuild_when_transcript_created_after_inv0() {
    let fx = Fixture::new("inv0-missing-log");
    assert_eq!(fx.run_hook(fx.payload("fresh", 0, "hi", "gemini-pro")), json!({}));
    fx.append_line(json!({"step_index":0,"type":"USER_INPUT","created_at":format!("{BASE_TS}00Z"),"content":"hi"}));
    fx.append_line(json!({"step_index":1,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}01Z"),"content":""}));
    assert_eq!(fx.run_hook(fx.payload("fresh", 1, "hi", "gemini-pro")), json!({}));
    let evs = fx.events();
    assert_eq!(evs.len(), 2);
    assert!(evs.iter().all(|e| e.get("rebuilt").is_none()), "unexpected rebuild: {evs:?}");
}

#[test]
fn skip_empty_no_ui_session_skips_subagents_but_keeps_mixed_wakeup() {
    let fx = Fixture::new("skip-empty");
    fx.append_line(json!({"step_index":0,"type":"USER_INPUT","created_at":format!("{BASE_TS}00Z"),"content":""}));
    assert_eq!(fx.run_hook(fx.payload("sub1", 0, "", "gemini-pro")), json!({}));
    for i in 1..=6u64 {
        fx.append_line(json!({"step_index":i,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}{:02}Z", i),"content":""}));
    }
    assert_eq!(fx.run_hook(fx.payload("sub1", 6, "", "gemini-pro")), json!({}));
    assert!(!fx.pd.join("state/sub1.json").exists());
    assert!(fx.events().is_empty(), "skip_empty should not write events.jsonl");

    assert_eq!(fx.run_hook(fx.payload("main1", 0, "build app", "gemini-pro")), json!({}));
    assert_eq!(fx.run_hook(fx.payload("main1", 0, "", "gemini-pro")), json!({}));
    assert!(fx.run_hook(fx.payload("main1", 6, "", "gemini-pro")).get("injectSteps").is_some());
}

#[test]
fn empty_turn_cap_does_not_mask_new_boundary() {
    let fx = Fixture::new("empty-cap-boundary");
    fx.write_settings(json!({"skip_empty": "off", "max_nudges_per_turn": 1, "calls_threshold": 2}));
    fx.append_line(json!({"step_index":0,"type":"USER_INPUT","created_at":format!("{BASE_TS}00Z"),"content":""}));
    fx.run_hook(fx.payload("e1", 0, "", "gemini-pro"));
    for i in 0..2u64 {
        fx.append_line(json!({"step_index":i+1,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}{:02}Z", i+1),"content":""}));
    }
    assert!(fx.run_hook(fx.payload("e1", 2, "", "gemini-pro")).get("injectSteps").is_some());

    fx.append_line(json!({"step_index":3,"type":"USER_INPUT","created_at":format!("{BASE_TS}10Z"),"content":""}));
    fx.append_line(json!({"step_index":4,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}11Z"),"content":""}));
    assert_eq!(fx.run_hook(fx.payload("e1", 6, "", "gemini-pro")), json!({}));
    let last = fx.events().pop().unwrap();
    assert_ne!(last["act"], "cap_fast");
    assert_eq!(last["n"], 0);
}

#[test]
fn claude_soft_mode_and_model_switch_reset() {
    let fx = Fixture::new("model-switch");
    fx.append_line(json!({"step_index":0,"type":"USER_INPUT","created_at":format!("{BASE_TS}00Z"),"content":"go"}));
    fx.run_hook(fx.payload("m1", 0, "go", "claude-sonnet"));
    for i in 0..6u64 {
        fx.append_line(json!({"step_index":i+1,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}{:02}Z", i+1),"content":""}));
    }
    let msg1 = fx.run_hook(fx.payload("m1", 6, "go", "claude-sonnet"))["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap().to_owned();
    assert!(msg1.contains("\nmode: soft\n"));
    assert!(msg1.contains("若已汇报则忽略"));

    fx.append_line(json!({"step_index":7,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}10Z"),"content":"visible"}));
    fx.run_hook(fx.payload("m1", 7, "go", "claude-sonnet"));
    for i in 8..13u64 {
        fx.append_line(json!({"step_index":i,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}{:02}Z", i+5),"content":""}));
    }
    let msg2 = fx.run_hook(fx.payload("m1", 12, "go", "other-model"))["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap().to_owned();
    assert!(msg2.contains("\nmode: soft\n"), "model switch should reset sticky strict: {msg2}");
}

#[test]
fn cli_status_and_removed_subcommands() {
    let fx = Fixture::new("cli-json");
    fx.append_line(json!({"step_index":0,"type":"USER_INPUT","created_at":format!("{BASE_TS}00Z"),"content":"go"}));
    fx.run_hook(fx.payload("s1", 0, "go", "gemini-pro"));

    let st_text = Command::new(BIN).args(["status"]).env("PLUGIN_DATA", &fx.pd).env("PLUGIN_ROOT", &fx.root).output().unwrap();
    assert!(st_text.status.success());
    let txt = String::from_utf8(st_text.stdout).unwrap();
    assert!(txt.contains("[agy-nudge status]"));
    assert!(txt.contains("\nmax_consecutive_nudges: 2\n"));
    assert!(txt.contains("\ninteractive_tools: ask_question, ask_custom_permission\n"));
    assert!(txt.contains("\n[events]\ntotal: 1\n"));
    assert!(txt.contains("\ncap_streak: 0\n"));
    assert!(txt.contains("\n[active_conversations]\ntotal: 1\n"));

    let st_json = Command::new(BIN).args(["status", "--json"]).env("PLUGIN_DATA", &fx.pd).env("PLUGIN_ROOT", &fx.root).output().unwrap();
    let parsed: Value = serde_json::from_slice(&st_json.stdout).unwrap();
    assert_eq!(parsed["events"]["total"], 1);
    assert_eq!(parsed["events"]["cap_streak"], 0);
    assert_eq!(parsed["active_conversations"]["ever_had_ui"], 1);

    let audit_out = Command::new(BIN).args(["audit", "--json"]).output().unwrap();
    assert_eq!(audit_out.status.code(), Some(2));

    let bench_out = Command::new(BIN).args(["bench"]).output().unwrap();
    assert_eq!(bench_out.status.code(), Some(2));

    let bad_arg = Command::new(BIN).args(["status", "--bogus"]).output().unwrap();
    assert_eq!(bad_arg.status.code(), Some(2));

    let rev_json = Command::new(BIN).args(["--json", "status"]).env("PLUGIN_DATA", &fx.pd).env("PLUGIN_ROOT", &fx.root).output().unwrap();
    assert!(rev_json.status.success());
    let parsed_rev: Value = serde_json::from_slice(&rev_json.stdout).unwrap();
    assert_eq!(parsed_rev["events"]["total"], 1);
}

#[test]
fn invalid_settings_json_logs_error_and_fails_open() {
    let fx = Fixture::new("bad-settings");
    fs::write(fx.root.join("settings.json"), "{invalid json").unwrap();
    fx.append_line(json!({"step_index":0,"type":"USER_INPUT","created_at":format!("{BASE_TS}00Z"),"content":"go"}));
    assert_eq!(fx.run_hook(fx.payload("b1", 0, "go", "gemini-pro")), json!({}));
    let err_log = fs::read_to_string(fx.pd.join("errors.log")).unwrap_or_default();
    assert!(err_log.contains("invalid settings.json"), "expected settings parse warning: {err_log}");
}

#[test]
fn interactive_tool_resets_silence_and_excludes_user_wait_time() {
    let fx = Fixture::new("interactive-reset");
    fx.write_settings(json!({"calls_threshold": 3, "active_seconds_threshold": 60, "min_calls_for_time": 2, "step_gap_cap_seconds": 45}));
    fx.append_line(json!({"step_index":0,"type":"USER_INPUT","created_at":"2026-12-21T12:00:00Z","content":"grill me"}));
    assert_eq!(fx.run_hook(fx.payload("q1", 0, "grill me", "claude-sonnet")), json!({}));

    // First ask_question with 60s user wait.
    fx.append_line(json!({"step_index":1,"type":"PLANNER_RESPONSE","created_at":"2026-12-21T12:00:01Z","content":"","tool_calls":[{"name":"ask_question","args":{"questions":"[]"}}]}));
    fx.append_line(json!({"step_index":2,"type":"GENERIC","created_at":"2026-12-21T12:01:01Z","content":"A1: ok"}));
    assert_eq!(fx.run_hook(fx.payload("q1", 1, "grill me", "claude-sonnet")), json!({}));
    let ev1 = fx.events().pop().unwrap();
    assert_eq!(ev1["calls"], 0);
    assert_eq!(ev1["sec"], 0.0);
    assert_eq!(ev1["mode"], "soft", "interactive call must not flip soft model to strict");

    // Second ask_question with 180s user wait.
    fx.append_line(json!({"step_index":3,"type":"PLANNER_RESPONSE","created_at":"2026-12-21T12:01:02Z","content":"","tool_calls":[{"name":"ask_question","args":{"questions":"[]"}}]}));
    fx.append_line(json!({"step_index":4,"type":"GENERIC","created_at":"2026-12-21T12:04:02Z","content":"A2: ok"}));
    assert_eq!(fx.run_hook(fx.payload("q1", 2, "grill me", "claude-sonnet")), json!({}));
    let ev2 = fx.events().pop().unwrap();
    assert_eq!(ev2["calls"], 0);
    assert_eq!(ev2["sec"], 0.0);

    // Rebuild path after interactive call + two normal responses: user-wait gap (180s) must still be excluded.
    fx.append_line(json!({"step_index":5,"type":"PLANNER_RESPONSE","created_at":"2026-12-21T12:04:03Z","content":""}));
    fx.append_line(json!({"step_index":6,"type":"GENERIC","created_at":"2026-12-21T12:04:05Z","content":"ok"}));
    fx.append_line(json!({"step_index":7,"type":"PLANNER_RESPONSE","created_at":"2026-12-21T12:04:06Z","content":""}));
    fx.append_line(json!({"step_index":8,"type":"GENERIC","created_at":"2026-12-21T12:04:08Z","content":"ok"}));
    assert_eq!(fx.run_hook(fx.payload("q2", 4, "grill me", "claude-sonnet")), json!({}));
    let ev_reb = fx.events().pop().unwrap();
    assert_eq!(ev_reb["rebuilt"], 1);
    assert_eq!(ev_reb["calls"], 2);
    assert!(ev_reb["sec"].as_f64().unwrap() < 60.0, "wait gap leaked on rebuild: {ev_reb}");
}

#[test]
fn ever_seen_content_persists_strict_across_turns_for_same_model() {
    let fx = Fixture::new("ever-seen-strict");
    fx.append_line(json!({"step_index":0,"type":"USER_INPUT","created_at":format!("{BASE_TS}00Z"),"content":"t1"}));
    assert_eq!(fx.run_hook(fx.payload("e2", 0, "t1", "claude-sonnet")), json!({}));
    fx.append_line(json!({"step_index":1,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}01Z"),"content":"> visible in turn 1"}));
    assert_eq!(fx.run_hook(fx.payload("e2", 1, "t1", "claude-sonnet")), json!({}));

    // Turn 2 with same model: no visible text yet in turn 2, must still be strict.
    fx.append_line(json!({"step_index":2,"type":"USER_INPUT","created_at":format!("{BASE_TS}10Z"),"content":"t2"}));
    assert_eq!(fx.run_hook(fx.payload("e2", 0, "t2", "claude-sonnet")), json!({}));
    for i in 0..6u64 {
        fx.append_line(json!({"step_index":3+i,"type":"PLANNER_RESPONSE","created_at":format!("{BASE_TS}{:02}Z", 11+i),"content":""}));
    }
    let out = fx.run_hook(fx.payload("e2", 6, "t2", "claude-sonnet"));
    let msg = out["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    assert!(msg.contains("\nmode: strict\n"), "expected persistent strict mode for same model: {msg}");
}

#[test]
fn per_call_active_time_caps_single_call_and_fires_on_two_slow_calls() {
    let fx = Fixture::new("per-call-time");
    fx.write_settings(json!({"calls_threshold":99,"active_seconds_threshold":90,"min_calls_for_time":2,"step_gap_cap_seconds":45}));
    fx.append_line(json!({"step_index":0,"type":"USER_INPUT","created_at":"2026-12-21T12:00:00Z","content":"go"}));
    fx.append_line(json!({"step_index":1,"type":"PLANNER_RESPONSE","created_at":"2026-12-21T12:00:01Z","content":""}));
    fx.append_line(json!({"step_index":2,"type":"GENERIC","created_at":"2026-12-21T12:01:00Z","content":"slow1"}));
    fx.append_line(json!({"step_index":3,"type":"PLANNER_RESPONSE","created_at":"2026-12-21T12:01:01Z","content":""}));
    fx.append_line(json!({"step_index":4,"type":"GENERIC","created_at":"2026-12-21T12:02:00Z","content":"slow2"}));
    let out = fx.run_hook(fx.payload("t1", 2, "go", "gemini-pro"));
    let msg = out["injectSteps"][0]["systemMessage"]["systemMessage"].as_str().unwrap();
    assert!(msg.contains("\ntrigger: time\n"), "expected time nudge: {msg}");
    assert!(msg.contains("\nactive_s: 90\n"), "expected capped 90s: {msg}");
}
