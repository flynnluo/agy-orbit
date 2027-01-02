//! Core PreInvocation engine (v3 state): quiet-fuse cadence, silent circuit breaker,
//! deterministic subagent filtering, and single-source-of-truth nudges.

mod parser;
mod replay;
mod render;
mod types;

pub use types::{EventRecord, HookPayload, SessionRole, State, SCHEMA_VERSION};
use replay::{probe_first_line_role, rebuild_from_tail, scan_delta, scan_turn_end_tail};
use render::render_llm_nudge;
pub(crate) use render::{MARK_BLOCKED, MARK_CHECKPOINT, MARK_DONE, MARK_ROUTINE};
use types::{AnchorKind, DataBackend, RebuildReason};

use crate::config::{
    load_config_with_error, EVENTS_MAX_BYTES, STATE_RETENTION_DAYS, STEP_GAP_CAP_SECONDS,
};
use crate::util::{append_rotated, atomic_write, now_epoch, resolve_transcript, safe_id};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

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
    if let Some(adp) = payload
        .artifact_directory_path
        .as_deref()
        .filter(|s| !s.is_empty())
    {
        if Path::new(adp).is_dir() {
            return (
                Some(Path::new(adp).join("scratch").join("agy-nudge")),
                DataBackend::Scratch,
            );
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

fn maybe_prune(
    data_dir: &Path,
    retention_days: u64,
    now: f64,
    backend: DataBackend,
    skip_path: &Path,
) {
    if backend != DataBackend::PluginData {
        return;
    }
    let marker = data_dir.join(".last_prune");
    if let Ok(meta) = fs::metadata(&marker) {
        if let Ok(mtime) = meta.modified() {
            match mtime.elapsed() {
                Ok(elapsed) if elapsed.as_secs_f64() < PRUNE_INTERVAL_SEC => return,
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
                let secs = mtime
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs_f64())
                    .unwrap_or(now);
                if secs < item_cutoff {
                    let _ = fs::remove_file(&p);
                }
            }
        }
    }
    let _ = fs::write(&marker, format!("{}\n", now.floor() as i64));
}

#[derive(Default)]
struct EventMeta<'a> {
    anchor: Option<&'a str>,
    rebuild: Option<&'a str>,
    comply: Option<&'a str>,
    streak_calls: Option<u64>,
    streak_sec: Option<f64>,
    hollow: Option<u32>,
    meta_skip: Option<u32>,
    handoff: Option<bool>,
}

pub fn run(
    payload: &HookPayload,
    now: f64,
    env_get: &dyn Fn(&str) -> Option<String>,
    plugin_root: Option<&Path>,
    home: Option<&Path>,
) -> (Value, EventRecord) {
    let t0 = Instant::now();
    let cid = payload.conversation_id.as_deref().unwrap_or("");
    let model = payload.model_name.as_deref().unwrap_or("").to_owned();
    let last_ui = payload.last_user_input.as_deref().unwrap_or("").trim();
    let has_ui = !last_ui.is_empty();
    let safe_cid = if cid.is_empty() {
        String::new()
    } else {
        safe_id(cid)
    };
    let cid_short = &safe_cid[..safe_cid.len().min(12)];

    let (cfg, cfg_err) = load_config_with_error(plugin_root, env_get);
    let (data_dir, backend) = resolve_data_dir(payload, env_get);
    if let Some(err) = &cfg_err {
        log_error(data_dir.as_deref(), err);
    }
    let state_path = data_dir
        .as_ref()
        .filter(|_| !safe_cid.is_empty())
        .map(|d| d.join("state").join(format!("{safe_cid}.json")));
    let events_path = data_dir.as_ref().map(|d| d.join("events.jsonl"));

    let make_finish = |inv_i64: i64| {
        let model_c = model.clone();
        let cid_c = cid_short.to_owned();
        let ep_c = events_path.clone();
        move |out: Value,
              act: &str,
              calls: u64,
              sec: f64,
              nudges: u32,
              meta: EventMeta<'_>,
              log_event: bool| {
            let rec = EventRecord {
                v: SCHEMA_VERSION,
                ts: round_to(now, 3),
                cid: cid_c,
                inv: inv_i64,
                ms: round_to(t0.elapsed().as_secs_f64() * 1000.0, 2),
                act: act.to_owned(),
                model: model_c,
                calls,
                sec: round_to(sec, 1),
                n: nudges,
                anchor: meta.anchor.map(str::to_owned),
                rebuild: meta.rebuild.map(str::to_owned),
                comply: meta.comply.map(str::to_owned),
                silent_streak_calls: meta.streak_calls,
                silent_streak_sec: meta.streak_sec.map(|v| round_to(v, 1)),
                hollow: meta.hollow,
                meta_skip: meta.meta_skip,
                handoff: meta.handoff,
            };
            if log_event {
                if let Some(ep) = &ep_c {
                    append_jsonl(ep, &rec, EVENTS_MAX_BYTES);
                }
            }
            (out, rec)
        }
    };

    let Some(inv) = payload.invocation_num else {
        return make_finish(-1)(json!({}), "bad_inv", 0, 0.0, 0, EventMeta::default(), false);
    };
    let finish = make_finish(i64::try_from(inv).unwrap_or(i64::MAX));

    if !cfg.enabled {
        return finish(json!({}), "disabled", 0, 0.0, 0, EventMeta::default(), false);
    }

    let prev = state_path.as_deref().and_then(load_state);
    if prev.as_ref().is_some_and(|s| s.role == SessionRole::Subagent) {
        return finish(json!({}), "skip_subagent", 0, 0.0, 0, EventMeta::default(), false);
    }

    let tinfo = resolve_transcript(
        payload.transcript_path.as_deref(),
        payload.artifact_directory_path.as_deref(),
        payload.conversation_id.as_deref(),
        home,
    );
    let (ino, size) = tinfo.as_ref().map_or((0, 0), |(_, i, s)| (*i, *s));
    let tpath = tinfo.as_ref().map(|(p, _, _)| p.as_path());

    let mut role = prev.as_ref().map_or(SessionRole::Unknown, |s| s.role);
    if role == SessionRole::Unknown {
        if let (Some(tp), true) = (tpath, size > 0) {
            role = probe_first_line_role(tp);
        }
        if role == SessionRole::Subagent {
            if let Some(sp) = &state_path {
                save_state(sp, &State::new_turn(SessionRole::Subagent, ino, size, -1, inv, now));
            }
            return finish(json!({}), "skip_subagent", 0, 0.0, 0, EventMeta::default(), false);
        }
        if role == SessionRole::Unknown {
            if !has_ui {
                return finish(json!({}), "skip_subagent", 0, 0.0, 0, EventMeta::default(), false);
            }
            role = SessionRole::Main;
        }
    }

    if inv == 0 {
        let mut meta = EventMeta::default();
        if let Some(old) = prev.as_ref() {
            let had_pending = old.pending_nudge_inv.is_some();
            if had_pending || old.silent_calls > 0 {
                match (tpath, old.ino == ino && ino != 0) {
                    (Some(tp), true) => {
                        let tail = scan_turn_end_tail(
                            tp,
                            size,
                            old.offset,
                            old.last_step,
                            old.silent_calls,
                            old.active_sec,
                            had_pending,
                        );
                        meta.comply = tail.comply;
                        if tail.is_hollow {
                            meta.hollow = Some(1);
                        }
                        meta.streak_calls = tail.streak_calls;
                        meta.streak_sec = tail.streak_sec;
                    }
                    _ => {
                        if had_pending {
                            meta.comply = Some("ignored");
                        }
                        if old.silent_calls > 0 {
                            meta.streak_calls = Some(old.silent_calls);
                            meta.streak_sec = Some(old.active_sec);
                        }
                    }
                }
            }
        }
        let carry_step = prev
            .as_ref()
            .filter(|old| old.ino == ino && ino != 0 && size >= old.offset)
            .map_or(-1, |old| old.last_step);
        if let (Some(sp), Some(dd)) = (&state_path, &data_dir) {
            let mut turn_st = State::new_turn(role, ino, size, carry_step, 0, now);
            turn_st.last_model = model.clone();
            save_state(sp, &turn_st);
            maybe_prune(dd, STATE_RETENTION_DAYS, now, backend, sp);
        }
        return finish(json!({}), "turn_start", 0, 0.0, 0, meta, true);
    }

    let rebuild_reason = match prev.as_ref() {
        None => Some(RebuildReason::ColdStart),
        Some(old) if old.ino != 0 && ino != 0 && ino != old.ino => {
            Some(RebuildReason::InodeChanged)
        }
        Some(old) if tinfo.is_some() && size < old.offset => Some(RebuildReason::FileTruncated),
        Some(old) if inv < old.last_inv => Some(RebuildReason::StepRegression),
        Some(old)
            if payload
                .initial_num_steps
                .is_some_and(|n| (n as i64) < old.last_step) =>
        {
            Some(RebuildReason::StepRegression)
        }
        Some(_) => None,
    };

    let mut meta = EventMeta {
        rebuild: rebuild_reason.map(RebuildReason::as_str),
        ..Default::default()
    };

    let (mut st, anchor_reset) = match (rebuild_reason, prev) {
        (Some(_), _) => (rebuild_from_tail(tpath, ino, size, inv, now, role), false),
        (None, Some(mut cur)) => {
            if cur.ino == 0 && ino != 0 {
                cur.ino = ino;
            }
            let skip_io = size == cur.offset
                && payload
                    .initial_num_steps
                    .is_some_and(|n| (n as i64) <= cur.last_step + 1);
            let delta = if !skip_io && size > cur.offset {
                if let Some(tp) = tpath {
                    scan_delta(tp, size, &mut cur, inv)
                } else {
                    Default::default()
                }
            } else {
                Default::default()
            };
            if delta.hollow_hits > 0 {
                meta.hollow = Some(delta.hollow_hits);
            }
            if delta.meta_skips > 0 {
                meta.meta_skip = Some(delta.meta_skips);
            }
            if delta.comply.is_some() {
                meta.comply = delta.comply;
            }
            if delta.streak_calls.is_some() {
                meta.streak_calls = delta.streak_calls;
                meta.streak_sec = delta.streak_sec;
            }
            (cur, delta.anchor_reset)
        }
        (None, None) => (rebuild_from_tail(tpath, ino, size, inv, now, role), false),
    };

    if st.role == SessionRole::Subagent {
        if let Some(sp) = &state_path {
            save_state(sp, &st);
        }
        return finish(json!({}), "skip_subagent", 0, 0.0, 0, EventMeta::default(), false);
    }

    let is_handoff = !model.is_empty() && !st.last_model.is_empty() && st.last_model != model;
    if is_handoff {
        meta.handoff = Some(true);
    }
    if !model.is_empty() {
        st.last_model = model.clone();
    }

    // Unconditional wall-clock accumulation across invocations (capped per step gap).
    if !anchor_reset && rebuild_reason.is_none() {
        st.active_sec = round_to(st.active_sec + acc_gap(st.last_inv_ts, now, STEP_GAP_CAP_SECONDS), 3);
    }
    st.last_inv = inv;
    st.last_inv_ts = now;

    // Trigger evaluation runs strictly BEFORE cap/breaker checks so `cap*` counts real blocked triggers.
    let trigger = if st.silent_calls >= cfg.calls_threshold {
        Some("calls")
    } else if st.silent_calls >= cfg.min_calls_for_time
        && st.active_sec >= cfg.active_seconds_threshold as f64
    {
        Some("time")
    } else {
        None
    };

    let Some(trigger) = trigger else {
        if let Some(sp) = &state_path {
            save_state(sp, &st);
        }
        return finish(
            json!({}),
            "below",
            st.silent_calls,
            st.active_sec,
            st.llm_nudges,
            meta,
            true,
        );
    };

    if st.pending_nudge_inv.take().is_some() && meta.comply.is_none() {
        meta.comply = Some("ignored");
    }

    let fired_calls = st.silent_calls;
    let fired_sec = st.active_sec;
    let prev_anchor = st.anchor_kind;

    if st.llm_nudges < cfg.max_llm_nudges_per_turn && st.consec_ignored < cfg.consec_ignored_cap {
        let tools = st.tool_counts.clone();
        st.llm_nudges += 1;
        st.consec_ignored += 1;
        st.pending_nudge_inv = Some(inv);
        st.silent_calls = 0;
        st.active_sec = 0.0;
        st.anchor_kind = AnchorKind::Nudge;
        st.tool_counts.clear();
        if let Some(sp) = &state_path {
            save_state(sp, &st);
        }
        meta.anchor = Some(prev_anchor.as_str());
        let act = if trigger == "calls" {
            "nudge_calls"
        } else {
            "nudge_time"
        };
        return finish(
            render_llm_nudge(fired_calls, fired_sec, &tools, is_handoff),
            act,
            fired_calls,
            fired_sec,
            st.llm_nudges,
            meta,
            true,
        );
    }

    let breaker_tripped = st.consec_ignored >= cfg.consec_ignored_cap;
    if let Some(sp) = &state_path {
        save_state(sp, &st);
    }
    let cap_act = if breaker_tripped {
        "cap_breaker"
    } else {
        "cap"
    };
    finish(
        json!({}),
        cap_act,
        fired_calls,
        fired_sec,
        st.llm_nudges,
        meta,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::now_nanos;

    #[test]
    fn maybe_prune_cleans_stale_tmp_orphans() {
        let dir = std::env::temp_dir().join(format!(
            "agy-nudge-prune-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        let state_dir = dir.join("state");
        fs::create_dir_all(&state_dir).unwrap();
        let old_tmp = state_dir.join(".old.json.1.2.tmp");
        fs::write(&old_tmp, b"partial").unwrap();
        let skip = state_dir.join("keep.json");
        fs::write(&skip, b"{}").unwrap();
        maybe_prune(&dir, 7, now_epoch() + 7_200.0, DataBackend::PluginData, &skip);
        assert!(!old_tmp.exists());
        assert!(skip.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scratch_fallback_logs_errors_to_scratch_dir() {
        let dir = std::env::temp_dir().join(format!(
            "agy-nudge-scratch-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let payload = HookPayload {
            artifact_directory_path: Some(dir.display().to_string()),
            ..Default::default()
        };
        let (dd, backend) = resolve_data_dir(&payload, &|_| None);
        assert_eq!(backend, DataBackend::Scratch);
        log_error(dd.as_deref(), "boom");
        assert!(fs::read_to_string(dd.unwrap().join("errors.log"))
            .unwrap()
            .contains("boom"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quiet_fuse_time_trigger_and_content_no_off_by_one() {
        use crate::util::TRANSCRIPT_REL;
        use std::fs::OpenOptions;
        use std::io::Write;

        let dir = std::env::temp_dir().join(format!(
            "agy-nudge-time-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        let adp = dir.join("adp");
        let pd = dir.join("pd");
        let log = adp.join(TRANSCRIPT_REL);
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        let append = |v: Value| {
            let mut f = OpenOptions::new().create(true).append(true).open(&log).unwrap();
            writeln!(f, "{v}").unwrap();
        };
        let pd_s = pd.display().to_string();
        let env = |k: &str| (k == "PLUGIN_DATA").then(|| pd_s.clone());
        let call = |inv: u64, steps: u64, now: f64| {
            let p = HookPayload {
                conversation_id: Some("t1".to_owned()),
                artifact_directory_path: Some(adp.display().to_string()),
                transcript_path: Some(log.display().to_string()),
                last_user_input: Some("go".to_owned()),
                model_name: Some("gemini-4-neon-high".to_owned()),
                invocation_num: Some(inv),
                initial_num_steps: Some(steps),
            };
            run(&p, now, &env, Some(&dir), Some(&dir))
        };

        let base = 1_800_000_000.0;
        append(json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"go"}));
        let _ = call(0, 1, base);

        // Content emitted on step 1 -> on inv=1, silent_calls MUST be 0 and active_sec MUST be 0.0 (no off-by-1).
        append(json!({"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","content":"先排查源码","tool_calls":[{"name":"read_file"}]}));
        let (_, r1) = call(1, 2, base + 40.0);
        assert_eq!(r1.calls, 0);
        assert_eq!(r1.sec, 0.0);

        // 2 slow silent calls (50s each, below 60s cap = 100s) stay below min_calls_for_time=3 and 105s.
        let mut step = 2u64;
        for i in 0..2u64 {
            append(json!({"step_index":step,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"run_command"}]}));
            step += 1;
            let (out, rec) = call(2 + i, step, base + 40.0 + (i as f64 + 1.0) * 50.0);
            assert_eq!(out, json!({}));
            assert_eq!(rec.act, "below");
            assert_eq!(rec.calls, i + 1);
            assert!((rec.sec - (i as f64 + 1.0) * 50.0).abs() < 0.2);
        }

        // 3rd slow silent call (capped at 60s -> 160s >= 105s) reaches min_calls_for_time=3 -> nudge_time!
        append(json!({"step_index":step,"source":"MODEL","type":"PLANNER_RESPONSE","content":"","tool_calls":[{"name":"run_command"}]}));
        step += 1;
        let (out, rec) = call(4, step, base + 240.0);
        assert!(out.get("injectSteps").is_some());
        assert_eq!(rec.act, "nudge_time");
        assert_eq!(rec.calls, 3);
        assert!((rec.sec - 160.0).abs() < 0.2);
        let _ = fs::remove_dir_all(&dir);
    }
}
