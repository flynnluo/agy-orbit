//! Pi session JSONL adapter.

use crate::adapters::{now_ms, parse_ts_ms, pos_f64, pos_int, walk_jsonl, AgentAdapter, ScanContext};
use crate::jsonl::scan_jsonl_incremental;
use crate::types::{
    NormalizedUsageRecord, RawTurnTiming, ScanResult, SourceProbeStatus, SyncCursor, AGENT_PI,
};
use orbit_agy::paths::proc_env;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

fn pi_sessions_root(home_dir: &Path) -> PathBuf {
    if let Some(d) = proc_env("PI_SESSIONS_DIR") {
        return PathBuf::from(d);
    }
    if let Some(d) = proc_env("PI_CODING_AGENT_SESSION_DIR") {
        return PathBuf::from(d);
    }
    let base = proc_env("PI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir.join(".pi").join("agent"));
    base.join("sessions")
}

fn parse_cost_micro_usd(usage: &Map<String, Value>) -> Option<i64> {
    let usd = match usage.get("cost") {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::Object(obj)) => obj.get("total").and_then(Value::as_f64),
        _ => None,
    }?;
    (usd.is_finite() && usd > 0.0).then_some((usd * 1_000_000.0).round() as i64)
}

pub struct PiAdapter;

impl AgentAdapter for PiAdapter {
    fn agent_id(&self) -> i64 {
        AGENT_PI
    }

    fn discover_sources(&self, home_dir: &Path) -> Vec<String> {
        let root = pi_sessions_root(home_dir);
        if !root.exists() {
            return Vec::new();
        }
        let mut out = Vec::new();
        walk_jsonl(&root, &mut out);
        out.sort();
        out
    }

    fn probe_status(&self, home_dir: &Path, event_count_in_db: usize) -> SourceProbeStatus {
        let root = pi_sessions_root(home_dir);
        let exists = root.exists();
        let sources = if exists {
            self.discover_sources(home_dir)
        } else {
            Vec::new()
        };
        let status = if event_count_in_db > 0 {
            "active"
        } else if exists {
            "empty"
        } else {
            "missing"
        };
        SourceProbeStatus {
            agent_id: AGENT_PI,
            slug: "pi".to_owned(),
            label: "Pi".to_owned(),
            status: status.to_owned(),
            source_count: sources.len(),
            paths: if exists {
                vec![root.to_string_lossy().into_owned()]
            } else {
                Vec::new()
            },
            note: Some("Reads ~/.pi/agent/sessions/**/*.jsonl (Tier 3 timing when duration present)".to_owned()),
        }
    }

    fn scan_incremental(
        &self,
        source_path: &str,
        cursor: &SyncCursor,
        ctx: &ScanContext,
    ) -> ScanResult {
        let path = Path::new(source_path);
        let mut session_id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("session")
            .to_owned();
        let mut current_model = "unknown".to_owned();
        let mut current_provider = "Session logs".to_owned();
        let mut last_user_ts_ms: Option<i64> = None;
        let mut seq = cursor.last_rowid;
        let mut records = Vec::new();
        let fallback_now = now_ms();

        let res = scan_jsonl_incremental(
            path,
            &cursor.inode,
            cursor.byte_offset,
            &[b"\"usage\"", b"\"session\"", b"\"model_change\"", b"\"user\""],
            ctx.deadline,
            |rec| {
                let rec_type = rec.get("type").and_then(Value::as_str).unwrap_or("");
                if rec_type == "session" {
                    if let Some(id) = rec.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        session_id = id.to_owned();
                    }
                    return;
                }
                if rec_type == "model_change" {
                    let p = rec.get("provider").and_then(Value::as_str).unwrap_or("");
                    let m = rec.get("modelId").and_then(Value::as_str).unwrap_or("");
                    if !p.is_empty() {
                        current_provider = p.to_owned();
                    }
                    if !m.is_empty() {
                        current_model = if !p.is_empty() {
                            format!("{p}/{m}")
                        } else {
                            m.to_owned()
                        };
                    }
                    return;
                }
                if rec_type == "message" {
                    let Some(Value::Object(msg)) = rec.get("message") else {
                        return;
                    };
                    let ts_ms = parse_ts_ms(rec.get("timestamp").or_else(|| msg.get("timestamp")), fallback_now);
                    let role = msg.get("role").and_then(Value::as_str).unwrap_or("");
                    if role == "user" {
                        last_user_ts_ms = Some(ts_ms);
                        return;
                    }
                    if role != "assistant" {
                        return;
                    }
                    let Some(Value::Object(usage)) = msg.get("usage") else {
                        return;
                    };
                    seq += 1;
                    let provider = msg
                        .get("provider")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&current_provider)
                        .to_owned();
                    let model_only = msg
                        .get("model")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&current_model);
                    let raw_model = if model_only.contains('/') || provider == "Session logs" {
                        model_only.to_owned()
                    } else {
                        format!("{provider}/{model_only}")
                    };
                    let out_total = pos_int(usage.get("output"));
                    let out_thought = pos_int(usage.get("reasoning").or_else(|| usage.get("thinkingTokens")));
                    let dur = pos_f64(msg.get("durationMs"))
                        .or_else(|| pos_f64(rec.get("durationMs")))
                        .or_else(|| {
                            last_user_ts_ms.and_then(|u| {
                                let d = ts_ms - u;
                                (d > 0 && d <= 600_000).then_some(d as f64)
                            })
                        });
                    let msg_id = rec
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .or_else(|| msg.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()))
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("seq:{seq}"));

                    records.push(NormalizedUsageRecord {
                        event_uid: format!("{AGENT_PI}:{session_id}:{msg_id}"),
                        ts_ms,
                        agent_id: AGENT_PI,
                        session_id: session_id.clone(),
                        provider_tag: provider,
                        raw_model,
                        is_subagent: false,
                        subagent_type: String::new(),
                        fresh_in: pos_int(usage.get("input")),
                        cache_hit: pos_int(usage.get("cacheRead")),
                        cache_write: pos_int(usage.get("cacheWrite")),
                        out_visible: (out_total - out_thought).max(0),
                        out_thought,
                        explicit_cost_micro_usd: parse_cost_micro_usd(usage),
                        timing: RawTurnTiming {
                            tier: 3,
                            duration_ms: dur,
                            ..Default::default()
                        },
                    });
                    return;
                }
                if rec_type == "usage" {
                    let Some(Value::Object(usage)) = rec.get("usage") else {
                        return;
                    };
                    let fresh_in = pos_int(usage.get("input"));
                    let out_visible = pos_int(usage.get("output"));
                    let cache_hit = pos_int(usage.get("cacheRead"));
                    let cache_write = pos_int(usage.get("cacheWrite"));
                    if fresh_in == 0 && out_visible == 0 && cache_hit == 0 && cache_write == 0 {
                        return;
                    }
                    seq += 1;
                    let uid_suffix = rec
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("usage:{seq}"));
                    records.push(NormalizedUsageRecord {
                        event_uid: format!("{AGENT_PI}:{session_id}:{uid_suffix}"),
                        ts_ms: parse_ts_ms(rec.get("timestamp"), fallback_now),
                        agent_id: AGENT_PI,
                        session_id: session_id.clone(),
                        provider_tag: current_provider.clone(),
                        raw_model: current_model.clone(),
                        is_subagent: false,
                        subagent_type: String::new(),
                        fresh_in,
                        cache_hit,
                        cache_write,
                        out_visible,
                        out_thought: 0,
                        explicit_cost_micro_usd: parse_cost_micro_usd(usage),
                        timing: RawTurnTiming {
                            tier: 3,
                            ..Default::default()
                        },
                    });
                }
            },
        );

        let Some(res) = res else {
            return ScanResult {
                cursor: cursor.clone(),
                records: Vec::new(),
                skipped_busy: false,
                skipped_unchanged: true,
            };
        };
        if res.unchanged {
            return ScanResult {
                cursor: cursor.clone(),
                records: Vec::new(),
                skipped_busy: false,
                skipped_unchanged: true,
            };
        }
        let next_rowid = if res.reset { records.len() as i64 } else { seq };
        ScanResult {
            cursor: SyncCursor {
                source_path: source_path.to_owned(),
                agent_id: AGENT_PI,
                inode: res.inode,
                byte_offset: res.new_offset,
                last_rowid: next_rowid,
                file_size: res.size,
                mtime_ms: res.mtime_ms,
                wal_size: 0,
                wal_mtime_ms: 0,
                aux_offset: 0,
                aux_inode: "0".to_owned(),
                aux_size: 0,
                updated_ms: now_ms(),
            },
            records,
            skipped_busy: false,
            skipped_unchanged: false,
        }
    }
}
