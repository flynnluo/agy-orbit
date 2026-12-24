//! Core PreInvocation engine: modularized across types/parser/replay/render (zero-overhead hot path).

mod parser;
mod replay;
mod render;
mod types;

pub use types::{EventRecord, HookPayload, State};
use types::{AnchorKind, DataBackend};
use replay::{rebuild_from_tail, scan_delta};
use render::render_nudge;
#[cfg(test)]
use crate::config::Config;
#[cfg(test)]
use parser::{is_irrelevant_type_prefix, parse_events};
#[cfg(test)]
use types::EventKind;

use crate::config::{load_config_with_error, SkipEmptyMode};
use crate::util::{append_rotated, atomic_write, fnv1a_hex, now_epoch, resolve_transcript, safe_id};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

pub(crate) const MARKER_PREFIX: &str = "[agy-nudge]\nlevel:";
pub const SCHEMA_VERSION: u8 = 2;
pub(crate) const TAIL_READ_BYTES: u64 = 131_072;
pub(crate) const MAX_DELTA_BYTES: u64 = 2_097_152;
const ERROR_MAX_BYTES: u64 = 524_288;
const PRUNE_INTERVAL_SEC: f64 = 86_400.0;
const TMP_ORPHAN_MAX_AGE_SEC: f64 = 3_600.0;


pub(crate) fn round_to(val: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (val * scale).round() / scale
}

pub(crate) fn acc_gap(prev_ts: f64, ts: f64, gap_cap: f64) -> f64 {
    if prev_ts > 0.0 && ts > prev_ts {
        (ts - prev_ts).min(gap_cap)
    } else {
        0.0
    }
}

pub fn resolve_data_dir(
    payload: &HookPayload,
    env_get: &dyn Fn(&str) -> Option<String>,
) -> (Option<PathBuf>, DataBackend) {
    if let Some(pd) = env_get("PLUGIN_DATA") {
        return (Some(PathBuf::from(pd)), DataBackend::PluginData);
    }
    if let Some(adp) = payload.artifact_directory_path.as_deref().filter(|s| !s.is_empty()) {
        if Path::new(adp).is_dir() {
            return (Some(Path::new(adp).join("scratch").join("agy-nudge")), DataBackend::Scratch);
        }
    }
    (None, DataBackend::None)
}

fn append_jsonl(path: &Path, rec: &EventRecord, max_bytes: u64) {
    if max_bytes == 0 {
        return;
    }
    if let Ok(mut line) = serde_json::to_vec(rec) {
        line.push(b'\n');
        append_rotated(path, &line, max_bytes);
    }
}

pub fn log_error(data_dir: Option<&Path>, msg: &str) {
    let Some(base) = data_dir else {
        return;
    };
    let entry = format!(
        "--- ts={:.3} pid={} v={}\n{msg}\n",
        now_epoch(),
        std::process::id(),
        env!("CARGO_PKG_VERSION")
    );
    append_rotated(&base.join("errors.log"), entry.as_bytes(), ERROR_MAX_BYTES);
}

pub(crate) fn load_state(path: &Path) -> Option<State> {
    let raw = fs::read(path).ok()?;
    let st: State = serde_json::from_slice(&raw).ok()?;
    (st.v == SCHEMA_VERSION).then_some(st)
}

fn save_state(path: &Path, st: &State) {
    if let Ok(bytes) = serde_json::to_vec(st) {
        let _ = atomic_write(path, &bytes);
    }
}

fn maybe_prune(data_dir: &Path, retention_days: u64, now: f64, backend: DataBackend, skip_path: &Path) {
    if backend != DataBackend::PluginData {
        return;
    }
    let marker = data_dir.join(".last_prune");
    if let Ok(meta) = fs::metadata(&marker) {
        if let Ok(mtime) = meta.modified() {
            match mtime.elapsed() {
                Ok(elapsed) if elapsed.as_secs_f64() < PRUNE_INTERVAL_SEC => return,
                // Clock skew moved mtime into the future: skip rather than pruning early.
                Err(_) => return,
                _ => {}
            }
        }
    }
    let cutoff = now - retention_days as f64 * 86_400.0;
    let tmp_cutoff = now - TMP_ORPHAN_MAX_AGE_SEC;
    if let Ok(entries) = fs::read_dir(data_dir.join("state")) {
        for ent in entries.flatten() {
            let p = ent.path();
            if p == skip_path {
                continue;
            }
            let ext = p.extension().and_then(|e| e.to_str());
            let item_cutoff = match ext {
                Some("json") => cutoff,
                Some("tmp") => tmp_cutoff,
                _ => continue,
            };
            if let Ok(mtime) = ent.metadata().and_then(|m| m.modified()) {
                let secs = mtime.duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(now);
                if secs < item_cutoff {
                    let _ = fs::remove_file(&p);
                }
            }
        }
    }
    let _ = fs::write(&marker, format!("{}\n", now.floor() as i64));
}


pub fn run(
    payload: &HookPayload,
    now: f64,
    env_get: &dyn Fn(&str) -> Option<String>,
    plugin_root: Option<&Path>,
    home: Option<&Path>,
) -> (Value, EventRecord) {
    let t0 = Instant::now();
    let inv_opt = payload.invocation_num;
    let cid = payload.conversation_id.as_deref().unwrap_or("");
    let model = payload.model_name.as_deref().unwrap_or("").to_owned();
    let last_ui = payload.last_user_input.as_deref().unwrap_or("").trim();
    let has_ui = !last_ui.is_empty();
    let safe_cid = if cid.is_empty() { String::new() } else { safe_id(cid) };
    let cid_short = &safe_cid[..safe_cid.len().min(12)];

    let Some(inv) = inv_opt else {
        let rec = EventRecord {
            v: SCHEMA_VERSION,
            ts: round_to(now, 3),
            cid: cid_short.to_owned(),
            inv: -1,
            ms: round_to(t0.elapsed().as_secs_f64() * 1000.0, 2),
            act: "bad_inv".to_owned(),
            has_ui: u8::from(has_ui),
            model,
            calls: 0,
            sec: 0.0,
            n: 0,
            mode: None,
            anchor: None,
            rebuilt: None,
            post_nudge: None,
        };
        return (json!({}), rec);
    };

    let (cfg, cfg_err) = load_config_with_error(plugin_root, env_get);
    let uhash = fnv1a_hex(last_ui);
    let (data_dir, backend) = resolve_data_dir(payload, env_get);
    if let Some(err) = &cfg_err {
        log_error(data_dir.as_deref(), err);
    }
    let state_path = data_dir
        .as_ref()
        .filter(|_| !safe_cid.is_empty())
        .map(|d| d.join("state").join(format!("{safe_cid}.json")));
    let events_path = data_dir.as_ref().map(|d| d.join("events.jsonl"));

    let finish = |out: Value, act: &str, calls: u64, sec: f64, nudges: u32, mode: Option<&str>, anchor: Option<&str>, rebuilt: bool, post_nudge: bool, log_event: bool| {
        let rec = EventRecord {
            v: SCHEMA_VERSION,
            ts: round_to(now, 3),
            cid: cid_short.to_owned(),
            inv: i64::try_from(inv).unwrap_or(i64::MAX),
            ms: round_to(t0.elapsed().as_secs_f64() * 1000.0, 2),
            act: act.to_owned(),
            has_ui: u8::from(has_ui),
            model: model.clone(),
            calls,
            sec: round_to(sec, 1),
            n: nudges,
            mode: mode.map(str::to_owned),
            anchor: anchor.map(str::to_owned),
            rebuilt: rebuilt.then_some(1),
            post_nudge: post_nudge.then_some(1),
        };
        if log_event {
            if let Some(ep) = &events_path {
                append_jsonl(ep, &rec, cfg.events_max_bytes);
            }
        }
        (out, rec)
    };

    let max_n = cfg.max_nudges_per_turn;
    if max_n == 0 {
        return finish(json!({}), "disabled", 0, 0.0, 0, None, None, false, false, false);
    }

    let prev = state_path.as_deref().and_then(load_state);
    let ever_had_ui = has_ui || prev.as_ref().is_some_and(|s| s.ever_had_ui);

    match cfg.skip_empty {
        SkipEmptyMode::Turn if !has_ui => {
            return finish(json!({}), "skip_empty", 0, 0.0, 0, None, None, false, false, false);
        }
        SkipEmptyMode::NoUiSession if !ever_had_ui => {
            return finish(json!({}), "skip_empty", 0, 0.0, 0, None, None, false, false, false);
        }
        _ => {}
    }

    let gap_cap = cfg.step_gap_cap_seconds as f64;

    if inv == 0 {
        let tinfo = resolve_transcript(
            payload.transcript_path.as_deref(),
            payload.artifact_directory_path.as_deref(),
            payload.conversation_id.as_deref(),
            home,
        );
        let (ino, size) = tinfo.as_ref().map_or((0, 0), |(_, i, s)| (*i, *s));
        if let (Some(sp), Some(dd)) = (&state_path, &data_dir) {
            let ever_content = prev.as_ref().is_some_and(|p| p.model == model && (p.ever_seen_content || p.seen_content));
            save_state(sp, &State::new(uhash, has_ui, ever_had_ui, model.clone(), now, size, ino, ever_content));
            maybe_prune(dd, cfg.state_retention_days, now, backend, sp);
        }
        return finish(json!({}), "turn_start", 0, 0.0, 0, None, None, false, false, true);
    }

    let same_turn = prev.as_ref().is_some_and(|s| s.uhash == uhash && s.anchor_inv <= inv);

    if same_turn && has_ui {
        if let Some(st) = prev.as_ref() {
            if st.nudges >= max_n && (st.post_nudge_content || inv > st.anchor_inv.saturating_add(2)) {
                return finish(json!({}), "cap_fast", 0, 0.0, st.nudges, None, None, false, false, true);
            }
        }
    }

    let tinfo = resolve_transcript(
        payload.transcript_path.as_deref(),
        payload.artifact_directory_path.as_deref(),
        payload.conversation_id.as_deref(),
        home,
    );
    let (ino, size) = tinfo.as_ref().map_or((0, 0), |(_, i, s)| (*i, *s));
    let tpath = tinfo.as_ref().map(|(p, _, _)| p.as_path());

    let mut rebuilt = false;
    let mut newly_post_nudge = false;
    let mut saw_planner = false;
    let mut dirty = false;

    let mut st = match (same_turn, prev) {
        (true, Some(mut cur)) => {
            if !model.is_empty() && model != cur.model {
                cur.model = model.clone();
                cur.seen_content = false;
                cur.ever_seen_content = false;
                dirty = true;
            }
            if !cur.ever_had_ui && ever_had_ui {
                cur.ever_had_ui = true;
                dirty = true;
            }
            let needs_rebuild = tinfo.is_some()
                && if cur.ino == 0 && cur.offset == 0 {
                    cur.ino = ino;
                    dirty = true;
                    false
                } else {
                    ino != cur.ino || size < cur.offset
                };

            if needs_rebuild {
                rebuilt = true;
                dirty = true;
                let ever = cur.ever_seen_content || cur.seen_content;
                rebuild_from_tail(tpath, ino, size, inv, now, uhash, has_ui, ever_had_ui, model.clone(), ever, &cfg)
            } else {
                if let Some(tp) = tpath {
                    if size > cur.offset {
                        let (scanned, pn, sp) = scan_delta(tp, size, &mut cur, inv, now, &cfg);
                        dirty |= scanned;
                        newly_post_nudge = pn;
                        saw_planner = sp;
                    }
                }
                cur
            }
        }
        (_, old) => {
            rebuilt = true;
            dirty = true;
            let ever = old.is_some_and(|p| p.model == model && (p.ever_seen_content || p.seen_content));
            rebuild_from_tail(tpath, ino, size, inv, now, uhash, has_ui, ever_had_ui, model.clone(), ever, &cfg)
        }
    };

    let active_sec = st.active_sec + acc_gap(st.last_call_ts, now, gap_cap);
    if saw_planner || rebuilt {
        st.active_sec = round_to(active_sec, 3);
        st.last_call_ts = now;
        dirty = true;
    }

    let anchor_kind = st.anchor_kind;
    let calls = inv.saturating_sub(st.anchor_inv);
    let strict = st.ever_seen_content || st.seen_content || cfg.is_strict_model(&st.model);
    let mode_str = if strict { "strict" } else { "soft" };

    if st.nudges >= max_n {
        if dirty {
            if let Some(sp) = &state_path {
                save_state(sp, &st);
            }
        }
        return finish(json!({}), "cap", calls, active_sec, st.nudges, Some(mode_str), None, rebuilt, newly_post_nudge, true);
    }

    if st.streak >= cfg.max_consecutive_nudges {
        if dirty {
            if let Some(sp) = &state_path {
                save_state(sp, &st);
            }
        }
        return finish(json!({}), "cap_streak", calls, active_sec, st.nudges, Some(mode_str), None, rebuilt, newly_post_nudge, true);
    }

    let trigger = if calls >= cfg.calls_threshold {
        Some("calls")
    } else if calls >= cfg.min_calls_for_time && active_sec >= cfg.active_seconds_threshold as f64 {
        Some("time")
    } else {
        None
    };

    let Some(trigger) = trigger else {
        if dirty {
            if let Some(sp) = &state_path {
                save_state(sp, &st);
            }
        }
        return finish(json!({}), "below", calls, active_sec, st.nudges, Some(mode_str), None, rebuilt, newly_post_nudge, true);
    };

    st.nudges += 1;
    st.streak += 1;
    st.anchor_inv = inv;
    st.anchor_kind = AnchorKind::Nudge;
    st.active_sec = 0.0;
    st.last_call_ts = now;
    st.post_nudge_content = false;
    if let Some(sp) = &state_path {
        save_state(sp, &st);
    }

    let out = render_nudge(&cfg, st.streak, strict, trigger, anchor_kind, calls, active_sec);
    let act = if trigger == "calls" { "nudge_calls" } else { "nudge_time" };
    finish(out, act, calls, active_sec, st.nudges, Some(mode_str), Some(anchor_kind.as_str()), rebuilt, newly_post_nudge, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::{format_iso_utc, meta_ino_len, now_nanos, TRANSCRIPT_REL};
    use std::fs::OpenOptions;
    use std::io::Write;

    struct Sim {
        tmp: PathBuf,
        adp: PathBuf,
        pd: PathBuf,
        log: PathBuf,
        step: i64,
    }

    impl Sim {
        fn new(tag: &str) -> Self {
            let tmp = std::env::temp_dir().join(format!("agy-nudge-eng-{tag}-{}-{}", std::process::id(), now_nanos()));
            let adp = tmp.join("adp");
            let pd = tmp.join("pd");
            let log = adp.join(TRANSCRIPT_REL);
            fs::create_dir_all(log.parent().unwrap()).unwrap();
            fs::write(
                tmp.join("settings.json"),
                r#"{"calls_threshold":99,"active_seconds_threshold":90,"min_calls_for_time":2,"step_gap_cap_seconds":45}"#,
            )
            .unwrap();
            Self { tmp, adp, pd, log, step: 0 }
        }

        fn write(&mut self, stype: &str, content: &str, ts: f64) {
            let mut f = OpenOptions::new().create(true).append(true).open(&self.log).unwrap();
            writeln!(
                f,
                "{}",
                json!({"step_index": self.step, "type": stype, "content": content, "created_at": format_iso_utc(ts)})
            )
            .unwrap();
            self.step += 1;
        }

        fn invoke(&self, inv: u64, now: f64) -> (Value, EventRecord) {
            let pd = self.pd.display().to_string();
            let env = |k: &str| (k == "PLUGIN_DATA").then(|| pd.clone());
            let payload = HookPayload {
                conversation_id: Some("sim".to_owned()),
                artifact_directory_path: Some(self.adp.display().to_string()),
                transcript_path: Some(self.log.display().to_string()),
                last_user_input: Some("run".to_owned()),
                model_name: Some("gemini-pro".to_owned()),
                invocation_num: Some(inv),
            };
            run(&payload, now, &env, Some(&self.tmp), Some(&self.tmp))
        }
    }

    impl Drop for Sim {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.tmp);
        }
    }

    #[test]
    fn approval_pause_and_parallel_tools_cap_once_per_call() {
        let base = 1_800_000_000.0;
        let mut sim = Sim::new("cap-once");
        sim.write("USER_INPUT", "run", base);
        let _ = sim.invoke(0, base);
        sim.write("PLANNER_RESPONSE", "", base + 1.0);
        sim.write("GENERIC", "g1", base + 31.0);
        sim.write("GENERIC", "g2", base + 61.0);
        sim.write("GENERIC", "g3", base + 301.0);
        let (out1, rec1) = sim.invoke(1, base + 302.0);
        assert_eq!(out1, json!({}));
        assert!((rec1.sec - 45.0).abs() < 0.2);

        sim.write("PLANNER_RESPONSE", "", base + 303.0);
        sim.write("GENERIC", "ok", base + 304.0);
        let (out2, rec2) = sim.invoke(2, base + 304.0);
        assert_eq!(out2, json!({}));
        assert!((rec2.sec - 47.0).abs() < 0.2);
        assert_eq!(rec2.act, "below");
    }

    #[test]
    fn two_consecutive_slow_calls_trigger_time_nudge() {
        let base = 1_800_000_000.0;
        let mut sim = Sim::new("two-slow");
        sim.write("USER_INPUT", "run", base);
        let _ = sim.invoke(0, base);
        sim.write("PLANNER_RESPONSE", "", base + 1.0);
        sim.write("GENERIC", "build1", base + 60.0);
        let (out1, rec1) = sim.invoke(1, base + 60.0);
        assert_eq!(out1, json!({}));
        assert!((rec1.sec - 45.0).abs() < 0.2);
        sim.write("PLANNER_RESPONSE", "", base + 61.0);
        sim.write("GENERIC", "build2", base + 120.0);
        let (out2, rec2) = sim.invoke(2, base + 120.0);
        assert!(out2.get("injectSteps").is_some());
        assert_eq!(rec2.act, "nudge_time");
        assert!((rec2.sec - 90.0).abs() < 0.2);
    }

    #[test]
    fn parses_content_before_type_and_skips_generic() {
        let cfg = Config::default();
        let line = br#"{"content":"[agy-nudge]\nlevel: 1/2","type":"SYSTEM_MESSAGE","step_index":3,"created_at":"2026-12-21T12:00:00Z"}"#;
        let evs = parse_events(line, &cfg);
        assert_eq!(evs.len(), 1);
        assert!(matches!(evs[0].kind, EventKind::Nudge));

        let pr = br#"{"content":"visible reply","type":"PLANNER_RESPONSE","step_index":4}"#;
        let evs2 = parse_events(pr, &cfg);
        assert_eq!(evs2.len(), 1);
        assert!(matches!(evs2[0].kind, EventKind::Planner { has_content: true, has_interactive: false }));

        let pr_int = br#"{"tool_calls":[{"name":"ask_question","args":{"questions":"[]"}}],"type":"PLANNER_RESPONSE","step_index":5}"#;
        let evs3 = parse_events(pr_int, &cfg);
        assert_eq!(evs3.len(), 1);
        assert!(matches!(evs3[0].kind, EventKind::Planner { has_content: false, has_interactive: true }));

        let gen = br#"{"type":"GENERIC","tool_calls":[{"name":"ask_question"}],"content":"{\"type\":\"PLANNER_RESPONSE\"}","step_index":6}"#;
        assert!(parse_events(gen, &cfg).is_empty());
    }

    #[test]
    fn interactive_tool_rebuild_excludes_user_wait_gap() {
        let base = 1_800_000_000.0;
        let mut sim = Sim::new("int-rebuild");
        sim.write("USER_INPUT", "run", base);
        let mut f = OpenOptions::new().create(true).append(true).open(&sim.log).unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "step_index": sim.step,
                "type": "PLANNER_RESPONSE",
                "content": "",
                "tool_calls": [{"name": "ask_question", "args": {}}],
                "created_at": format_iso_utc(base + 1.0),
            })
        )
        .unwrap();
        sim.step += 1;
        drop(f);
        sim.write("GENERIC", "A1: ok", base + 181.0);
        sim.write("PLANNER_RESPONSE", "", base + 182.0);
        sim.write("PLANNER_RESPONSE", "", base + 185.0);
        let (out, rec) = sim.invoke(3, base + 187.0);
        assert_eq!(out, json!({}));
        assert_eq!(rec.rebuilt, Some(1));
        assert_eq!(rec.calls, 2);
        assert!((rec.sec - 5.0).abs() < 0.2, "unexpected active_sec: {}", rec.sec);
    }

    #[test]
    fn rebuild_nudge_after_interactive_same_inv_keeps_nudge_anchor() {
        let base = 1_800_000_000.0;
        let mut sim = Sim::new("nudge-after-int");
        sim.write("USER_INPUT", "run", base);
        let mut f = OpenOptions::new().create(true).append(true).open(&sim.log).unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "step_index": sim.step,
                "type": "PLANNER_RESPONSE",
                "content": "",
                "tool_calls": [{"name": "ask_question", "args": {}}],
                "created_at": format_iso_utc(base + 1.0),
            })
        )
        .unwrap();
        sim.step += 1;
        drop(f);
        sim.write("SYSTEM_MESSAGE", "[agy-nudge]\nlevel: 1/2", base + 2.0);
        let meta = fs::metadata(&sim.log).unwrap();
        let cfg = Config::default();
        let st = rebuild_from_tail(
            Some(&sim.log),
            meta_ino_len(&meta).0,
            meta.len(),
            1,
            base + 3.0,
            "h".to_owned(),
            true,
            true,
            "gemini-pro".to_owned(),
            false,
            &cfg,
        );
        assert_eq!(st.anchor_kind, AnchorKind::Nudge);
        assert_eq!(st.nudges, 1);
        assert_eq!(st.streak, 1);
    }

    #[test]
    fn generic_prefix_skip_handles_normal_and_adversarial_lines() {
        let big = format!(r#"{{"step_index":2,"type":"GENERIC","content":"{}"}}"#, "x\\\"".repeat(5000));
        assert!(is_irrelevant_type_prefix(big.as_bytes()));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":1,"type":"PLANNER_RESPONSE","content":""}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":0,"type":"USER_INPUT","content":"hi"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":0,"type":"CHECKPOINT","content":"x"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":0,"type":"SYSTEM_MESSAGE","content":"[agy-nudge]"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"content":"x","type":"GENERIC"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"meta":{"a":1},"type":"GENERIC"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"arr":[1,2],"type":"GENERIC"}"#));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":1,"type":"GENE"#));
        assert!(!is_irrelevant_type_prefix(br#"{"step_index":1,"type":"GEN\u0045RIC"}"#));
    }

    #[test]
    fn marker_prefix_ignores_prose_and_parses_escaped_keys() {
        let cfg = Config::default();
        let prose = br#"{"type":"SYSTEM_MESSAGE","content":"Run [agy-nudge status] to check","step_index":1}"#;
        assert!(parse_events(prose, &cfg).is_empty());

        let escaped = br#"{"\u0074ype":"PLANNER_RESPONSE","content":"hi","step_index":2}"#;
        let evs = parse_events(escaped, &cfg);
        assert_eq!(evs.len(), 1);
        assert!(matches!(evs[0].kind, EventKind::Planner { has_content: true, has_interactive: false }));
    }

    #[test]
    fn maybe_prune_cleans_stale_json_and_tmp_orphans() {
        let sim = Sim::new("prune-tmp");
        let state_dir = sim.pd.join("state");
        fs::create_dir_all(&state_dir).unwrap();
        let old_tmp = state_dir.join(".old.json.1.2.tmp");
        fs::write(&old_tmp, b"partial").unwrap();
        let skip = state_dir.join("keep.json");
        fs::write(&skip, b"{}").unwrap();
        // Passing a future `now` simulates aged mtimes without platform-specific utime syscalls.
        maybe_prune(&sim.pd, 7, now_epoch() + 7_200.0, DataBackend::PluginData, &skip);
        assert!(!old_tmp.exists(), "stale .tmp orphan should be pruned");
        assert!(skip.exists(), "skip_path should stay intact");
    }

    #[test]
    fn scratch_fallback_logs_errors_to_scratch_dir() {
        let sim = Sim::new("scratch-err");
        let payload = HookPayload {
            artifact_directory_path: Some(sim.adp.display().to_string()),
            ..Default::default()
        };
        let (dd, backend) = resolve_data_dir(&payload, &|_| None);
        assert_eq!(backend, DataBackend::Scratch);
        log_error(dd.as_deref(), "boom");
        assert!(fs::read_to_string(dd.unwrap().join("errors.log")).unwrap().contains("boom"));
    }
}
