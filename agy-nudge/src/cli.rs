//! Structured status, tail, doctor, and prune CLI for agy-nudge (schema v3, supports --json).

use crate::config::{load_config_with_error, Config, STATE_RETENTION_DAYS};
use crate::engine::{
    load_state, round_to, EventRecord, SessionRole, MARK_BLOCKED, MARK_CHECKPOINT, MARK_DONE,
    MARK_ROUTINE, SCHEMA_VERSION,
};
use crate::util::{atomic_write, default_plugin_data, default_plugin_root, now_epoch, proc_env};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::UNIX_EPOCH;

const TMP_ORPHAN_MAX_AGE_SEC: f64 = 3_600.0;

fn percentile(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let k = (sorted.len() - 1) as f64 * pct;
    let lo = k.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    sorted[lo] * (1.0 - (k - lo as f64)) + sorted[hi] * (k - lo as f64)
}

fn rate_pct(num: u64, den: u64) -> Option<f64> {
    (den > 0).then(|| round_to((num as f64 * 100.0) / den as f64, 1))
}

fn fmt_pct(pct: Option<f64>) -> String {
    match pct {
        Some(v) => format!(" ({v:.1}%)"),
        None => String::new(),
    }
}

#[derive(Debug, Default, Serialize)]
struct ModelStats {
    events: u64,
    nudges: u64,
    rebuilt: u64,
}

#[derive(Debug, Default, Serialize)]
struct EventStats {
    total: u64,
    legacy_events_skipped: u64,
    turn_start: u64,
    below: u64,
    nudge_calls: u64,
    nudge_time: u64,
    cap: u64,
    cap_breaker: u64,
    rebuilt: u64,
    rebuild_reasons: BTreeMap<String, u64>,
    meta_calls_skipped: u64,
    model_handoffs: u64,
    hollow_reply_hits: u64,
    latency_p50_ms: f64,
    latency_p95_ms: f64,
    latency_max_ms: f64,
    file_bytes: u64,
}

#[derive(Debug, Default, Serialize)]
struct ComplianceStats {
    immediate: u64,
    turn_end: u64,
    delayed: u64,
    ignored: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    immediate_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effective_rate: Option<f64>,
}

#[derive(Debug, Default, Serialize)]
struct SilenceStats {
    calls_p50: f64,
    calls_p95: f64,
    calls_max: f64,
    sec_p50: f64,
    sec_p95: f64,
    sec_max: f64,
}

#[derive(Debug, Default, Serialize)]
struct ActiveStats {
    total: u64,
    main: u64,
    subagent: u64,
}

#[derive(Debug, Serialize)]
struct StatusReport {
    version: &'static str,
    schema_version: u8,
    data_dir: String,
    config: Config,
    events: EventStats,
    compliance: ComplianceStats,
    silence: SilenceStats,
    active_conversations: ActiveStats,
    models: BTreeMap<String, ModelStats>,
    errors: u64,
    last_prune_hours: Option<f64>,
}

#[derive(Debug, Default, Serialize)]
struct PruneReport {
    version: &'static str,
    schema_version: u8,
    data_dir: String,
    removed_state_files: u64,
    removed_tmp_files: u64,
    kept_v3_events: u64,
    dropped_legacy_events: u64,
    bytes_before: u64,
    bytes_after: u64,
    bytes_reclaimed: u64,
}

#[derive(Debug, Serialize)]
struct DoctorCheck {
    name: &'static str,
    ok: bool,
    detail: String,
}

#[derive(Debug, Serialize)]
struct DoctorReport {
    version: &'static str,
    schema_version: u8,
    plugin_root: String,
    data_dir: String,
    ok: bool,
    checks: Vec<DoctorCheck>,
}

fn is_legacy_version_line(line: &str) -> bool {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(line) else {
        return false;
    };
    map.get("v")
        .and_then(Value::as_u64)
        .is_some_and(|v| v != SCHEMA_VERSION as u64)
}

fn collect_status(data_dir: &Path, cfg: Config) -> StatusReport {
    let mut ev = EventStats::default();
    let mut comply = ComplianceStats::default();
    let mut models: BTreeMap<String, ModelStats> = BTreeMap::new();
    let mut ms_vals = Vec::new();
    let mut streak_calls = Vec::new();
    let mut streak_secs = Vec::new();

    for name in ["events.jsonl.1", "events.jsonl"] {
        let ep = data_dir.join(name);
        let Ok(meta) = fs::metadata(&ep) else {
            continue;
        };
        ev.file_bytes += meta.len();
        let Ok(file) = File::open(&ep) else {
            continue;
        };
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if line.trim().is_empty() {
                continue;
            }
            let rec = match serde_json::from_str::<EventRecord>(&line) {
                Ok(r) if r.v == SCHEMA_VERSION => r,
                Ok(_) => {
                    ev.legacy_events_skipped += 1;
                    continue;
                }
                Err(_) => {
                    if is_legacy_version_line(&line) {
                        ev.legacy_events_skipped += 1;
                    }
                    continue;
                }
            };
            ev.total += 1;
            ms_vals.push(rec.ms);
            let model_key = if rec.model.is_empty() {
                "(unknown)".to_owned()
            } else {
                rec.model
            };
            let entry = models.entry(model_key).or_default();
            entry.events += 1;
            match rec.act.as_str() {
                "turn_start" => ev.turn_start += 1,
                "below" => ev.below += 1,
                "nudge_calls" => {
                    ev.nudge_calls += 1;
                    entry.nudges += 1;
                    streak_calls.push(rec.calls as f64);
                    streak_secs.push(rec.sec);
                }
                "nudge_time" => {
                    ev.nudge_time += 1;
                    entry.nudges += 1;
                    streak_calls.push(rec.calls as f64);
                    streak_secs.push(rec.sec);
                }
                "cap" => ev.cap += 1,
                "cap_breaker" => ev.cap_breaker += 1,
                _ => {}
            }
            if let Some(reason) = rec.rebuild {
                ev.rebuilt += 1;
                entry.rebuilt += 1;
                *ev.rebuild_reasons.entry(reason).or_insert(0) += 1;
            }
            if let Some(c) = rec.comply.as_deref() {
                match c {
                    "immediate" => comply.immediate += 1,
                    "turn_end" => comply.turn_end += 1,
                    "delayed" => comply.delayed += 1,
                    "ignored" => comply.ignored += 1,
                    _ => {}
                }
            }
            if let Some(sc) = rec.silent_streak_calls {
                streak_calls.push(sc as f64);
            }
            if let Some(ss) = rec.silent_streak_sec {
                streak_secs.push(ss);
            }
            if let Some(h) = rec.hollow {
                ev.hollow_reply_hits += h as u64;
            }
            if let Some(ms) = rec.meta_skip {
                ev.meta_calls_skipped += ms as u64;
            }
            if rec.handoff == Some(true) {
                ev.model_handoffs += 1;
            }
        }
    }

    let resolved = comply.immediate + comply.turn_end + comply.delayed + comply.ignored;
    comply.immediate_rate = rate_pct(comply.immediate, resolved);
    comply.effective_rate = rate_pct(comply.immediate + comply.turn_end, resolved);

    ms_vals.sort_by(f64::total_cmp);
    ev.latency_p50_ms = round_to(percentile(&ms_vals, 0.50), 2);
    ev.latency_p95_ms = round_to(percentile(&ms_vals, 0.95), 2);
    ev.latency_max_ms = round_to(ms_vals.last().copied().unwrap_or(0.0), 2);

    streak_calls.sort_by(f64::total_cmp);
    streak_secs.sort_by(f64::total_cmp);
    let silence = SilenceStats {
        calls_p50: round_to(percentile(&streak_calls, 0.50), 1),
        calls_p95: round_to(percentile(&streak_calls, 0.95), 1),
        calls_max: round_to(streak_calls.last().copied().unwrap_or(0.0), 1),
        sec_p50: round_to(percentile(&streak_secs, 0.50), 1),
        sec_p95: round_to(percentile(&streak_secs, 0.95), 1),
        sec_max: round_to(streak_secs.last().copied().unwrap_or(0.0), 1),
    };

    let mut active = ActiveStats::default();
    if let Ok(entries) = fs::read_dir(data_dir.join("state")) {
        for ent in entries.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(st) = load_state(&p) else {
                continue;
            };
            active.total += 1;
            match st.role {
                SessionRole::Main => active.main += 1,
                SessionRole::Subagent => active.subagent += 1,
                SessionRole::Unknown => {}
            }
        }
    }

    let errors = count_errors(data_dir);

    let last_prune_hours = fs::metadata(data_dir.join(".last_prune"))
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .map(|d| (d.as_secs_f64() / 3600.0 * 10.0).round() / 10.0);

    StatusReport {
        version: env!("CARGO_PKG_VERSION"),
        schema_version: SCHEMA_VERSION,
        data_dir: data_dir.display().to_string(),
        config: cfg,
        events: ev,
        compliance: comply,
        silence,
        active_conversations: active,
        models,
        errors,
        last_prune_hours,
    }
}

fn count_errors(data_dir: &Path) -> u64 {
    let mut errors = 0u64;
    for name in ["errors.log.1", "errors.log"] {
        if let Ok(f) = File::open(data_dir.join(name)) {
            errors += BufReader::new(f)
                .lines()
                .map_while(Result::ok)
                .filter(|l| l.starts_with("--- "))
                .count() as u64;
        }
    }
    errors
}

fn load_v3_events(data_dir: &Path) -> Vec<EventRecord> {
    let mut out = Vec::new();
    for name in ["events.jsonl.1", "events.jsonl"] {
        let Ok(file) = File::open(data_dir.join(name)) else {
            continue;
        };
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(rec) = serde_json::from_str::<EventRecord>(&line) {
                if rec.v == SCHEMA_VERSION {
                    out.push(rec);
                }
            }
        }
    }
    out
}

fn is_notable_event(rec: &EventRecord) -> bool {
    matches!(
        rec.act.as_str(),
        "nudge_calls" | "nudge_time" | "cap" | "cap_breaker"
    ) || rec.comply.is_some()
        || rec.handoff == Some(true)
}

fn fmt_age(now: f64, ts: f64) -> String {
    let diff = (now - ts).max(0.0);
    if diff < 60.0 {
        format!("-{:.0}s", diff)
    } else if diff < 3_600.0 {
        let s = diff.round() as u64;
        format!("-{}m{:02}s", s / 60, s % 60)
    } else {
        format!("-{:.1}h", diff / 3_600.0)
    }
}

pub fn tail_main(limit: usize, nudges_only: bool, cid_filter: Option<&str>, as_json: bool) -> i32 {
    let data_dir = default_plugin_data("agy-nudge", &proc_env);
    let mut events: Vec<EventRecord> = load_v3_events(&data_dir)
        .into_iter()
        .filter(|r| cid_filter.is_none_or(|p| r.cid.starts_with(p)))
        .filter(|r| !nudges_only || is_notable_event(r))
        .collect();
    if events.len() > limit {
        events.drain(0..events.len() - limit);
    }
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&events).unwrap_or_else(|_| "[]".to_owned())
        );
        return 0;
    }
    if events.is_empty() {
        println!("(no matching v3 events)");
        return 0;
    }
    let now = now_epoch();
    for r in &events {
        let mut tags = Vec::new();
        if let Some(c) = &r.comply {
            tags.push(format!("comply={c}"));
        }
        if let Some(rb) = &r.rebuild {
            tags.push(format!("rebuild={rb}"));
        }
        if r.handoff == Some(true) {
            tags.push("handoff".to_owned());
        }
        if let Some(ms) = r.meta_skip {
            tags.push(format!("meta_skip={ms}"));
        }
        if let Some(h) = r.hollow {
            tags.push(format!("hollow={h}"));
        }
        let tag_str = if tags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", tags.join(", "))
        };
        let model = if r.model.is_empty() { "-" } else { &r.model };
        println!(
            "{:>7} {:<12} inv={:<3} {:<14} c={:<2} s={:<5.1} n={} {}{}",
            fmt_age(now, r.ts),
            r.cid,
            r.inv,
            r.act,
            r.calls,
            r.sec,
            r.n,
            model,
            tag_str
        );
    }
    0
}

fn collect_doctor(plugin_root: &Path, data_dir: &Path, env_get: &dyn Fn(&str) -> Option<String>) -> DoctorReport {
    let mut checks = Vec::new();

    // 1. plugin.json version match
    let manifest_path = plugin_root.join("plugin.json");
    let manifest_check = match fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
    {
        Some(v) => {
            let ver = v.get("version").and_then(Value::as_str).unwrap_or("");
            let expected = env!("CARGO_PKG_VERSION");
            DoctorCheck {
                name: "plugin_manifest",
                ok: ver == expected,
                detail: format!("version={ver} (expected {expected})"),
            }
        }
        None => DoctorCheck {
            name: "plugin_manifest",
            ok: false,
            detail: format!("missing or invalid {}", manifest_path.display()),
        },
    };
    checks.push(manifest_check);

    // 2. hooks.json wiring
    let hooks_path = plugin_root.join("hooks.json");
    let hooks_check = match fs::read_to_string(&hooks_path) {
        Ok(raw) => match serde_json::from_str::<Value>(&raw) {
            Ok(_) => {
                let ok = raw.contains("PreInvocation") && raw.contains("./bin/agy-nudge");
                DoctorCheck {
                    name: "hooks_json",
                    ok,
                    detail: if ok {
                        "PreInvocation -> ./bin/agy-nudge".to_owned()
                    } else {
                        "missing PreInvocation or ./bin/agy-nudge entry".to_owned()
                    },
                }
            }
            Err(e) => DoctorCheck {
                name: "hooks_json",
                ok: false,
                detail: format!("invalid JSON: {e}"),
            },
        },
        Err(e) => DoctorCheck {
            name: "hooks_json",
            ok: false,
            detail: format!("cannot read {}: {e}", hooks_path.display()),
        },
    };
    checks.push(hooks_check);

    // 3. rules/AGENTS.md visual grammar sync
    let agents_path = plugin_root.join("rules/AGENTS.md");
    let agents_check = match fs::read_to_string(&agents_path) {
        Ok(raw) => {
            let mut missing = Vec::new();
            for marker in [MARK_ROUTINE, MARK_CHECKPOINT, MARK_DONE, MARK_BLOCKED, "<br>1."] {
                if !raw.contains(marker) {
                    missing.push(marker);
                }
            }
            DoctorCheck {
                name: "agents_rule",
                ok: missing.is_empty(),
                detail: if missing.is_empty() {
                    "dual-layer dash/LED marks (4-state) and <br>1. flush rule synced".to_owned()
                } else {
                    format!("missing markers: {}", missing.join(", "))
                },
            }
        }
        Err(e) => DoctorCheck {
            name: "agents_rule",
            ok: false,
            detail: format!("cannot read {}: {e}", agents_path.display()),
        },
    };
    checks.push(agents_check);

    // 4. settings.json parse & env override status
    let (cfg, cfg_err) = load_config_with_error(Some(plugin_root), env_get);
    let disable_env = env_get("AGY_NUDGE_DISABLE").unwrap_or_default();
    let settings_check = match cfg_err {
        None => DoctorCheck {
            name: "settings",
            ok: true,
            detail: format!(
                "enabled={}, thresholds={}/{}s (min {}), env_disable={}",
                cfg.enabled,
                cfg.calls_threshold,
                cfg.active_seconds_threshold,
                cfg.min_calls_for_time,
                if disable_env.is_empty() { "off" } else { &disable_env }
            ),
        },
        Some(err) => DoctorCheck {
            name: "settings",
            ok: false,
            detail: err,
        },
    };
    checks.push(settings_check);

    // 5. runtime error log
    let errors = count_errors(data_dir);
    checks.push(DoctorCheck {
        name: "errors_log",
        ok: errors == 0,
        detail: format!("errors={errors}"),
    });

    let ok = checks.iter().all(|c| c.ok);
    DoctorReport {
        version: env!("CARGO_PKG_VERSION"),
        schema_version: SCHEMA_VERSION,
        plugin_root: plugin_root.display().to_string(),
        data_dir: data_dir.display().to_string(),
        ok,
        checks,
    }
}

pub fn doctor_main(as_json: bool) -> i32 {
    let root = default_plugin_root(&proc_env);
    let data_dir = default_plugin_data("agy-nudge", &proc_env);
    let rep = collect_doctor(&root, &data_dir, &proc_env);
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&rep).unwrap_or_else(|_| "{}".to_owned())
        );
        return if rep.ok { 0 } else { 1 };
    }
    println!(
        "[agy-nudge doctor v{} (schema v{})]",
        rep.version, rep.schema_version
    );
    println!("plugin_root: {}", rep.plugin_root);
    println!("data_dir: {}", rep.data_dir);
    for c in &rep.checks {
        let tag = if c.ok { "OK  " } else { "FAIL" };
        println!("[{tag}] {:<16} {}", c.name, c.detail);
    }
    println!("status: {}", if rep.ok { "healthy" } else { "issues_found" });
    if rep.ok { 0 } else { 1 }
}

fn prune_data_dir(data_dir: &Path, now: f64) -> PruneReport {
    let mut rep = PruneReport {
        version: env!("CARGO_PKG_VERSION"),
        schema_version: SCHEMA_VERSION,
        data_dir: data_dir.display().to_string(),
        ..Default::default()
    };

    let state_cutoff = now - STATE_RETENTION_DAYS as f64 * 86_400.0;
    let tmp_cutoff = now - TMP_ORPHAN_MAX_AGE_SEC;
    if let Ok(entries) = fs::read_dir(data_dir.join("state")) {
        for ent in entries.flatten() {
            let p = ent.path();
            let ext = p.extension().and_then(|e| e.to_str());
            let mtime_secs = ent
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(now, |d| d.as_secs_f64());
            match ext {
                Some("tmp") if mtime_secs < tmp_cutoff => {
                    if fs::remove_file(&p).is_ok() {
                        rep.removed_tmp_files += 1;
                    }
                }
                Some("json") if load_state(&p).is_none() || mtime_secs < state_cutoff => {
                    if fs::remove_file(&p).is_ok() {
                        rep.removed_state_files += 1;
                    }
                }
                _ => {}
            }
        }
    }

    let bak_path = data_dir.join("events.jsonl.1");
    let ev_path = data_dir.join("events.jsonl");
    let bak_existed = bak_path.is_file();
    let ev_existed = ev_path.is_file();
    let mut kept_buf = Vec::new();

    for path in [&bak_path, &ev_path] {
        let Ok(meta) = fs::metadata(path) else {
            continue;
        };
        rep.bytes_before += meta.len();
        let Ok(file) = File::open(path) else {
            continue;
        };
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(rec) = serde_json::from_str::<EventRecord>(&line) {
                if rec.v == SCHEMA_VERSION {
                    rep.kept_v3_events += 1;
                    kept_buf.extend_from_slice(line.as_bytes());
                    kept_buf.push(b'\n');
                    continue;
                }
            }
            rep.dropped_legacy_events += 1;
        }
    }

    if rep.dropped_legacy_events > 0 || bak_existed {
        if kept_buf.is_empty() {
            if ev_existed {
                let _ = fs::remove_file(&ev_path);
            }
        } else {
            let _ = atomic_write(&ev_path, &kept_buf);
        }
        if bak_existed {
            let _ = fs::remove_file(&bak_path);
        }
    }

    rep.bytes_after = [&bak_path, &ev_path]
        .iter()
        .filter_map(|p| fs::metadata(p).ok().map(|m| m.len()))
        .sum();
    rep.bytes_reclaimed = rep.bytes_before.saturating_sub(rep.bytes_after);

    if data_dir.is_dir() {
        let _ = fs::write(data_dir.join(".last_prune"), format!("{}\n", now.floor() as i64));
    }

    rep
}

pub fn prune_main(as_json: bool) -> i32 {
    let data_dir = default_plugin_data("agy-nudge", &proc_env);
    let rep = prune_data_dir(&data_dir, now_epoch());
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&rep).unwrap_or_else(|_| "{}".to_owned())
        );
        return 0;
    }

    println!("[agy-nudge prune v{} (schema v{})]", rep.version, rep.schema_version);
    println!("data_dir: {}", rep.data_dir);
    println!("removed_state_files: {}", rep.removed_state_files);
    println!("removed_tmp_files: {}", rep.removed_tmp_files);
    println!("kept_v3_events: {}", rep.kept_v3_events);
    println!("dropped_legacy_events: {}", rep.dropped_legacy_events);
    println!("bytes_before: {}", rep.bytes_before);
    println!("bytes_after: {}", rep.bytes_after);
    println!("bytes_reclaimed: {}", rep.bytes_reclaimed);
    0
}

pub fn status_main(as_json: bool) -> i32 {
    let (cfg, cfg_err) = load_config_with_error(None, &proc_env);
    if !as_json {
        if let Some(err) = &cfg_err {
            eprintln!("warning: {err}");
        }
    }
    let rep = collect_status(&default_plugin_data("agy-nudge", &proc_env), cfg);
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&rep).unwrap_or_else(|_| "{}".to_owned())
        );
        return 0;
    }

    let c = &rep.config;
    let e = &rep.events;
    let cp = &rep.compliance;
    let s = &rep.silence;
    let a = &rep.active_conversations;
    let resolved = cp.immediate + cp.turn_end + cp.delayed + cp.ignored;
    let prune_str = rep
        .last_prune_hours
        .map_or_else(|| "never".to_owned(), |h| format!("{h:.1}h ago"));

    println!("[agy-nudge status v{} (schema v{})]", rep.version, rep.schema_version);
    println!("data_dir: {}", rep.data_dir);
    println!();
    println!("[config]");
    println!("enabled: {}", c.enabled);
    println!("calls_threshold: {}", c.calls_threshold);
    println!("active_seconds_threshold: {}", c.active_seconds_threshold);
    println!("min_calls_for_time: {}", c.min_calls_for_time);
    println!("max_llm_nudges_per_turn: {}", c.max_llm_nudges_per_turn);
    println!("consec_ignored_cap: {}", c.consec_ignored_cap);
    println!();
    println!("[events]");
    println!("total: {}", e.total);
    println!("legacy_events_skipped: {}", e.legacy_events_skipped);
    println!("turn_start: {}", e.turn_start);
    println!("below: {}", e.below);
    println!("nudge_calls: {}", e.nudge_calls);
    println!("nudge_time: {}", e.nudge_time);
    println!("cap: {}", e.cap);
    println!("cap_breaker: {}", e.cap_breaker);
    println!("rebuilt: {}", e.rebuilt);
    if !e.rebuild_reasons.is_empty() {
        let reasons = e
            .rebuild_reasons
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!("rebuild_reasons: {reasons}");
    }
    println!("meta_calls_skipped: {}", e.meta_calls_skipped);
    println!("model_handoffs: {}", e.model_handoffs);
    println!("hollow_reply_hits: {}", e.hollow_reply_hits);
    println!("latency_p50_ms: {:.2}", e.latency_p50_ms);
    println!("latency_p95_ms: {:.2}", e.latency_p95_ms);
    println!("latency_max_ms: {:.2}", e.latency_max_ms);
    println!("file_bytes: {}", e.file_bytes);
    println!();
    println!("[compliance]");
    println!("immediate: {}{}", cp.immediate, fmt_pct(cp.immediate_rate));
    println!("turn_end: {}", cp.turn_end);
    println!("delayed: {}", cp.delayed);
    println!("ignored: {}", cp.ignored);
    println!(
        "effective: {}/{}{}",
        cp.immediate + cp.turn_end,
        resolved,
        fmt_pct(cp.effective_rate)
    );
    println!();
    println!("[silence]");
    println!(
        "calls_p50/p95/max: {:.1}/{:.1}/{:.1}",
        s.calls_p50, s.calls_p95, s.calls_max
    );
    println!(
        "sec_p50/p95/max: {:.1}/{:.1}/{:.1}",
        s.sec_p50, s.sec_p95, s.sec_max
    );
    println!();
    println!("[active_conversations]");
    println!("total: {}", a.total);
    println!("main: {}", a.main);
    println!("subagent: {}", a.subagent);
    println!();
    println!("[models]");
    if rep.models.is_empty() {
        println!("none");
    } else {
        for (model, ms) in &rep.models {
            println!("- model: {model}");
            println!("  events: {}", ms.events);
            println!("  nudges: {}", ms.nudges);
            println!("  rebuilt: {}", ms.rebuilt);
        }
    }
    println!();
    println!("[health]");
    println!("errors: {}", rep.errors);
    println!("last_prune: {prune_str}");
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{run, HookPayload};
    use crate::util::{now_nanos, TRANSCRIPT_REL};
    use serde_json::json;

    #[test]
    fn status_reads_v3_events_and_active_state() {
        let tmp = std::env::temp_dir().join(format!(
            "agy-nudge-cli-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        let adp = tmp.join("adp");
        let pd = tmp.join("pd");
        let log = adp.join(TRANSCRIPT_REL);
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::write(
            &log,
            format!(
                "{}\n",
                json!({"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"go"})
            ),
        )
        .unwrap();
        let pd_s = pd.display().to_string();
        let env = |k: &str| (k == "PLUGIN_DATA").then(|| pd_s.clone());
        let p = HookPayload {
            conversation_id: Some("c1".to_owned()),
            artifact_directory_path: Some(adp.display().to_string()),
            transcript_path: Some(log.display().to_string()),
            last_user_input: Some("go".to_owned()),
            model_name: Some("gemini-pro".to_owned()),
            invocation_num: Some(0),
            initial_num_steps: Some(1),
        };
        let _ = run(&p, 1_800_000_000.0, &env, Some(&tmp), Some(&tmp));
        let rep = collect_status(&pd, Config::default());
        assert_eq!(rep.events.total, 1);
        assert_eq!(rep.events.legacy_events_skipped, 0);
        assert_eq!(rep.events.turn_start, 1);
        assert_eq!(rep.active_conversations.total, 1);
        assert_eq!(rep.active_conversations.main, 1);
        assert_eq!(rep.active_conversations.subagent, 0);
        let _ = fs::remove_dir_all(&tmp);
    }
}
