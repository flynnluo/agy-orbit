//! Structured per-line CLI for agy-nudge: status | audit (both support --json).

use crate::config::{load_config, Config};
use crate::engine::{EventRecord, State, MARKER_PREFIX, SCHEMA_VERSION};
use orbit_agy::paths::{default_plugin_data, home_dir, proc_env, SURFACE_DIRS, TRANSCRIPT_REL};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

const LINE_MARKER: &str = "▸ ";
const STAGE_MARKER: &str = "◆ [Stage]";

fn percentile(sorted: &[f64], pct: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let k = (sorted.len() - 1) as f64 * pct;
    let lo = k.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    sorted[lo] * (1.0 - (k - lo as f64)) + sorted[hi] * (k - lo as f64)
}

fn pct_str(num: u64, den: u64) -> String {
    if den == 0 {
        "0.0%".to_owned()
    } else {
        format!("{:.1}%", (num as f64 * 100.0) / den as f64)
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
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
    turn_start: u64,
    below: u64,
    cap: u64,
    cap_fast: u64,
    cap_streak: u64,
    skip_empty: u64,
    nudge_calls: u64,
    nudge_time: u64,
    rebuilt: u64,
    post_nudge_content: u64,
    latency_p50_ms: f64,
    latency_p95_ms: f64,
    latency_max_ms: f64,
    file_bytes: u64,
}

#[derive(Debug, Default, Serialize)]
struct ActiveStats {
    total: u64,
    ever_had_ui: u64,
    mode_strict: u64,
    mode_soft: u64,
}

#[derive(Debug, Serialize)]
struct StatusReport {
    data_dir: String,
    config: Config,
    events: EventStats,
    active_conversations: ActiveStats,
    models: BTreeMap<String, ModelStats>,
    errors: u64,
    last_prune_hours: Option<f64>,
}

fn collect_status(data_dir: &Path, cfg: Config) -> StatusReport {
    let mut ev = EventStats::default();
    let mut models: BTreeMap<String, ModelStats> = BTreeMap::new();
    let mut ms_vals = Vec::new();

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
            let Ok(rec) = serde_json::from_str::<EventRecord>(&line) else {
                continue;
            };
            if rec.v != SCHEMA_VERSION {
                continue;
            }
            ev.total += 1;
            ms_vals.push(rec.ms);
            let model_key = if rec.model.is_empty() { "(unknown)".to_owned() } else { rec.model };
            let entry = models.entry(model_key).or_default();
            entry.events += 1;
            match rec.act.as_str() {
                "turn_start" => ev.turn_start += 1,
                "below" => ev.below += 1,
                "cap" => ev.cap += 1,
                "cap_fast" => ev.cap_fast += 1,
                "cap_streak" => ev.cap_streak += 1,
                "skip_empty" => ev.skip_empty += 1,
                "nudge_calls" => {
                    ev.nudge_calls += 1;
                    entry.nudges += 1;
                }
                "nudge_time" => {
                    ev.nudge_time += 1;
                    entry.nudges += 1;
                }
                _ => {}
            }
            if rec.rebuilt == Some(1) {
                ev.rebuilt += 1;
                entry.rebuilt += 1;
            }
            if rec.post_nudge == Some(1) {
                ev.post_nudge_content += 1;
            }
        }
    }

    ms_vals.sort_by(f64::total_cmp);
    ev.latency_p50_ms = round2(percentile(&ms_vals, 0.50));
    ev.latency_p95_ms = round2(percentile(&ms_vals, 0.95));
    ev.latency_max_ms = round2(ms_vals.last().copied().unwrap_or(0.0));

    let mut active = ActiveStats::default();
    if let Ok(entries) = fs::read_dir(data_dir.join("state")) {
        for ent in entries.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(raw) = fs::read(&p) else {
                continue;
            };
            let Ok(st) = serde_json::from_slice::<State>(&raw) else {
                continue;
            };
            if st.v != SCHEMA_VERSION {
                continue;
            }
            active.total += 1;
            if st.ever_had_ui {
                active.ever_had_ui += 1;
            }
            if st.ever_seen_content || st.seen_content || cfg.is_strict_model(&st.model) {
                active.mode_strict += 1;
            } else {
                active.mode_soft += 1;
            }
        }
    }

    let errors = File::open(data_dir.join("errors.log"))
        .map(|f| BufReader::new(f).lines().map_while(Result::ok).filter(|l| l.starts_with("--- ")).count() as u64)
        .unwrap_or(0);

    let last_prune_hours = fs::metadata(data_dir.join(".last_prune"))
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .map(|d| (d.as_secs_f64() / 3600.0 * 10.0).round() / 10.0);

    StatusReport {
        data_dir: data_dir.display().to_string(),
        config: cfg,
        events: ev,
        active_conversations: active,
        models,
        errors,
        last_prune_hours,
    }
}

pub fn status_main(as_json: bool) -> i32 {
    let cfg = load_config(None, &proc_env);
    let rep = collect_status(&default_plugin_data("agy-nudge", &proc_env), cfg);
    if as_json {
        println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_else(|_| "{}".to_owned()));
        return 0;
    }

    let c = &rep.config;
    let e = &rep.events;
    let a = &rep.active_conversations;
    let nudges_total = e.nudge_calls + e.nudge_time;
    let non_zero_inv = e.total.saturating_sub(e.turn_start + e.skip_empty);
    let prune_str = rep.last_prune_hours.map_or_else(|| "never".to_owned(), |h| format!("{h:.1}h ago"));

    println!("[agy-nudge status]");
    println!("data_dir: {}", rep.data_dir);
    println!();
    println!("[config]");
    println!("calls_threshold: {}", c.calls_threshold);
    println!("active_seconds_threshold: {}", c.active_seconds_threshold);
    println!("min_calls_for_time: {}", c.min_calls_for_time);
    println!("step_gap_cap_seconds: {}", c.step_gap_cap_seconds);
    println!("max_nudges_per_turn: {}", c.max_nudges_per_turn);
    println!("max_consecutive_nudges: {}", c.max_consecutive_nudges);
    println!("skip_empty: {}", c.skip_empty.as_str());
    println!("strict_models: {}", c.strict_models.join(", "));
    let int_tools = if c.interactive_tools.is_empty() {
        "none".to_owned()
    } else {
        c.interactive_tools.join(", ")
    };
    println!("interactive_tools: {int_tools}");
    println!();
    println!("[events]");
    println!("total: {}", e.total);
    println!("turn_start: {}", e.turn_start);
    println!("below: {}", e.below);
    println!("cap: {}", e.cap);
    println!("cap_fast: {}", e.cap_fast);
    println!("cap_streak: {}", e.cap_streak);
    println!("skip_empty: {}", e.skip_empty);
    println!("nudge_calls: {}", e.nudge_calls);
    println!("nudge_time: {}", e.nudge_time);
    println!("rebuilt: {} ({})", e.rebuilt, pct_str(e.rebuilt, non_zero_inv));
    println!("post_nudge_content: {}/{} ({})", e.post_nudge_content, nudges_total, pct_str(e.post_nudge_content, nudges_total));
    println!("latency_p50_ms: {:.2}", e.latency_p50_ms);
    println!("latency_p95_ms: {:.2}", e.latency_p95_ms);
    println!("latency_max_ms: {:.2}", e.latency_max_ms);
    println!("file_bytes: {}", e.file_bytes);
    println!();
    println!("[active_conversations]");
    println!("total: {}", a.total);
    println!("ever_had_ui: {}", a.ever_had_ui);
    println!("mode_strict: {}", a.mode_strict);
    println!("mode_soft: {}", a.mode_soft);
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

#[derive(Debug, Serialize)]
struct AuditSurface {
    surface: String,
    transcripts: u64,
    sessions_with_nudge: u64,
    nudges_total: u64,
    line_reports: u64,
    stage_reports: u64,
    error: Option<String>,
}

fn collect_audit(home: &Path) -> Vec<AuditSurface> {
    let root = home.join(".gemini");
    let mut out = Vec::new();
    for surface in SURFACE_DIRS {
        let brain = root.join(surface).join("brain");
        if !brain.is_dir() {
            continue;
        }
        let mut entry = AuditSurface {
            surface: (*surface).to_owned(),
            transcripts: 0,
            sessions_with_nudge: 0,
            nudges_total: 0,
            line_reports: 0,
            stage_reports: 0,
            error: None,
        };
        let dirs = match fs::read_dir(&brain) {
            Ok(d) => d,
            Err(err) => {
                entry.error = Some(err.to_string());
                out.push(entry);
                continue;
            }
        };
        for conv in dirs.flatten() {
            let tpath = conv.path().join(TRANSCRIPT_REL);
            if !tpath.is_file() {
                continue;
            }
            entry.transcripts += 1;
            let Ok(file) = File::open(&tpath) else {
                continue;
            };
            let mut cur_nudges = 0u64;
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                let maybe_nudge = line.contains("SYSTEM_MESSAGE") && line.contains(MARKER_PREFIX);
                let maybe_report = line.contains("PLANNER_RESPONSE")
                    && (line.contains(LINE_MARKER) || line.contains(STAGE_MARKER));
                if !maybe_nudge && !maybe_report {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                match val.get("type").and_then(Value::as_str) {
                    Some("SYSTEM_MESSAGE") => {
                        if val.get("content").and_then(Value::as_str).is_some_and(|s| s.contains(MARKER_PREFIX)) {
                            cur_nudges += 1;
                        }
                    }
                    Some("PLANNER_RESPONSE") => {
                        if let Some(content) = val.get("content").and_then(Value::as_str) {
                            for l in content.lines() {
                                let trimmed = l.trim_start();
                                if trimmed.starts_with(LINE_MARKER) {
                                    entry.line_reports += 1;
                                } else if trimmed.starts_with(STAGE_MARKER) {
                                    entry.stage_reports += 1;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            if cur_nudges > 0 {
                entry.sessions_with_nudge += 1;
                entry.nudges_total += cur_nudges;
            }
        }
        out.push(entry);
    }
    out
}

pub fn audit_main(as_json: bool) -> i32 {
    let home = home_dir().unwrap_or_else(|| PathBuf::from("."));
    let surfaces = collect_audit(&home);
    if as_json {
        println!("{}", serde_json::to_string_pretty(&json!({ "surfaces": surfaces })).unwrap_or_else(|_| "{}".to_owned()));
        return 0;
    }

    println!("[agy-nudge audit]");
    if surfaces.is_empty() {
        println!("surfaces: none");
        return 0;
    }
    for s in &surfaces {
        println!("- surface: {}", s.surface);
        println!("  transcripts: {}", s.transcripts);
        println!("  sessions_with_nudge: {}", s.sessions_with_nudge);
        println!("  nudges_total: {}", s.nudges_total);
        println!("  line_reports: {}", s.line_reports);
        println!("  stage_reports: {}", s.stage_reports);
        println!("  error: {}", s.error.as_deref().unwrap_or("none"));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{run, HookPayload};
    use orbit_agy::time::now_nanos;

    #[test]
    fn status_reads_v2_events_and_active_state() {
        let tmp = std::env::temp_dir().join(format!(
            "agy-nudge-cli-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        let adp = tmp.join("adp");
        let pd = tmp.join("pd");
        let log = adp.join(TRANSCRIPT_REL);
        fs::create_dir_all(log.parent().unwrap()).unwrap();
        fs::write(&log, format!("{}\n", json!({"step_index":0,"type":"USER_INPUT","created_at":"2026-12-21T12:00:00Z","content":"go"}))).unwrap();
        let pd_s = pd.display().to_string();
        let env = |k: &str| (k == "PLUGIN_DATA").then(|| pd_s.clone());
        let p = HookPayload {
            conversation_id: Some("c1".to_owned()),
            artifact_directory_path: Some(adp.display().to_string()),
            transcript_path: Some(log.display().to_string()),
            last_user_input: Some("go".to_owned()),
            model_name: Some("gemini-pro".to_owned()),
            invocation_num: Some(json!(0)),
        };
        let _ = run(&p, 1_800_000_000.0, &env, Some(&tmp), Some(&tmp));
        let rep = collect_status(&pd, Config::default());
        assert_eq!(rep.events.total, 1);
        assert_eq!(rep.events.turn_start, 1);
        assert_eq!(rep.active_conversations.total, 1);
        assert_eq!(rep.active_conversations.ever_had_ui, 1);
        assert_eq!(rep.active_conversations.mode_strict, 1);
        let _ = fs::remove_dir_all(&tmp);
    }
}
