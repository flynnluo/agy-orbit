//! Codex CLI Responses API session JSONL adapter.

use crate::adapters::{now_ms, parse_ts_ms, pos_int, walk_jsonl, AgentAdapter, ScanContext};
use crate::jsonl::{scan_jsonl_incremental, stat_file_meta};
use crate::types::{
    NormalizedUsageRecord, RawTurnTiming, ScanResult, SourceProbeStatus, SyncCursor, AGENT_CODEX,
};
use crate::util::proc_env;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Deserialize)]
struct CodexResume {
    #[serde(default)]
    sid: String,
    #[serde(default)]
    m: String,
    #[serde(default)]
    p: String,
    #[serde(default)]
    tk: String,
    #[serde(default)]
    ts: Option<i64>,
    #[serde(default)]
    fc: Option<i64>,
    #[serde(default)]
    lc: Option<i64>,
    #[serde(default)]
    fct: i64,
}

fn codex_root(home_dir: &Path) -> PathBuf {
    proc_env("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir.join(".codex"))
        .join("sessions")
}

pub struct CodexAdapter;

impl AgentAdapter for CodexAdapter {
    fn agent_id(&self) -> i64 {
        AGENT_CODEX
    }

    fn discover_sources(&self, home_dir: &Path) -> Vec<String> {
        let root = codex_root(home_dir);
        if !root.exists() {
            return Vec::new();
        }
        let mut out = Vec::new();
        walk_jsonl(&root, &mut out);
        out.sort();
        out
    }

    fn probe_status(&self, home_dir: &Path, event_count_in_db: usize) -> SourceProbeStatus {
        let root = codex_root(home_dir);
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
            agent_id: AGENT_CODEX,
            slug: "codex".to_owned(),
            label: "Codex".to_owned(),
            status: status.to_owned(),
            source_count: sources.len(),
            paths: if exists {
                vec![root.to_string_lossy().into_owned()]
            } else {
                Vec::new()
            },
            note: Some("Responses API JSONL spec (fixture-tested)".to_owned()),
        }
    }

    fn scan_incremental(
        &self,
        source_path: &str,
        cursor: &SyncCursor,
        ctx: &ScanContext,
    ) -> ScanResult {
        let path = Path::new(source_path);
        let default_sid = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("session")
            .to_owned();
        let meta = match stat_file_meta(path) {
            Some(m) => m,
            None => {
                return ScanResult {
                    cursor: cursor.clone(),
                    records: Vec::new(),
                    skipped_busy: false,
                    skipped_unchanged: true,
                };
            }
        };
        let rotated_pre = (cursor.inode != "0" && cursor.inode != meta.inode) || meta.size < cursor.byte_offset;
        if !rotated_pre && meta.size == cursor.byte_offset {
            return ScanResult {
                cursor: cursor.clone(),
                records: Vec::new(),
                skipped_busy: false,
                skipped_unchanged: true,
            };
        }
        let resume = if !rotated_pre && cursor.byte_offset > 0 && cursor.aux_inode.starts_with('{') {
            serde_json::from_str::<CodexResume>(&cursor.aux_inode).unwrap_or_default()
        } else {
            CodexResume::default()
        };
        let mut session_id = if resume.sid.is_empty() { default_sid } else { resume.sid };
        let mut current_model = if resume.m.is_empty() { "gpt-5-codex".to_owned() } else { resume.m };
        let mut provider_tag = if resume.p.is_empty() { "Session logs".to_owned() } else { resume.p };
        let mut turn_start_ms: Option<i64> = resume.ts;
        let mut first_chunk_ts_ms: Option<i64> = resume.fc;
        let mut last_chunk_ts_ms: Option<i64> = resume.lc;
        let mut first_chunk_tokens_est: i64 = resume.fct;
        let mut last_total_key = resume.tk;
        let mut seq = cursor.last_rowid;
        let mut records = Vec::new();
        let fallback_now = now_ms();

        let res = scan_jsonl_incremental(
            path,
            &cursor.inode,
            cursor.byte_offset,
            &[
                b"\"token_count\"",
                b"\"turn_context\"",
                b"\"session_meta\"",
                b"\"user_message\"",
                b"\"agent_message\"",
                b"\"agent_reasoning\"",
                b"\"reasoning\"",
                b"\"task_started\"",
            ],
            ctx.deadline,
            |rec| {
                let rec_type = rec.get("type").and_then(Value::as_str).unwrap_or("");
                let p = match rec.get("payload") {
                    Some(Value::Object(m)) => m,
                    _ => rec,
                };
                let ts_ms = parse_ts_ms(rec.get("timestamp").or_else(|| p.get("timestamp")), fallback_now);

                if rec_type == "session_meta" {
                    if let Some(id) = p.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        session_id = id.to_owned();
                    }
                    if let Some(m) = p.get("model").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        current_model = m.to_owned();
                    }
                    if let Some(mp) = p.get("model_provider").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        provider_tag = mp.to_owned();
                    }
                    return;
                }
                if rec_type == "turn_context" {
                    if let Some(m) = p.get("model").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                        current_model = m.to_owned();
                    }
                    if turn_start_ms.is_none() {
                        turn_start_ms = Some(ts_ms);
                    }
                    return;
                }
                if rec_type != "event_msg" {
                    return;
                }

                let p_type = p.get("type").and_then(Value::as_str).unwrap_or("");
                if p_type == "user_message" || p_type == "task_started" {
                    turn_start_ms = Some(ts_ms);
                    first_chunk_ts_ms = None;
                    last_chunk_ts_ms = None;
                    first_chunk_tokens_est = 0;
                    return;
                }
                if matches!(p_type, "agent_message" | "agent_reasoning" | "reasoning") {
                    let text_len = p
                        .get("message")
                        .and_then(Value::as_str)
                        .or_else(|| p.get("text").and_then(Value::as_str))
                        .map_or(0, str::len);
                    if first_chunk_ts_ms.is_none() {
                        first_chunk_ts_ms = Some(ts_ms);
                        first_chunk_tokens_est = (text_len as f64 / 4.0).round() as i64;
                    }
                    last_chunk_ts_ms = Some(ts_ms);
                    return;
                }
                if p_type != "token_count" {
                    return;
                }
                let Some(Value::Object(info)) = p.get("info") else {
                    return;
                };
                let total = info.get("total_token_usage").and_then(Value::as_object);
                let last = info.get("last_token_usage").and_then(Value::as_object);
                if last.is_none() && total.is_none() {
                    return;
                }
                if let Some(tot) = total {
                    let tk = format!(
                        "{}:{}:{}:{}",
                        pos_int(tot.get("input_tokens")),
                        pos_int(tot.get("cached_input_tokens")),
                        pos_int(tot.get("output_tokens")),
                        pos_int(tot.get("reasoning_output_tokens")),
                    );
                    if tk == last_total_key {
                        return;
                    }
                    last_total_key = tk;
                }
                let u = last.or(total).unwrap();
                let cache_hit = pos_int(u.get("cached_input_tokens"));
                let fresh_in = (pos_int(u.get("input_tokens")) - cache_hit).max(0);
                let out_thought = pos_int(u.get("reasoning_output_tokens"));
                let out_visible = (pos_int(u.get("output_tokens")) - out_thought).max(0);
                if fresh_in == 0 && cache_hit == 0 && out_visible == 0 && out_thought == 0 {
                    return;
                }

                seq += 1;
                let timing = match (turn_start_ms, first_chunk_ts_ms, last_chunk_ts_ms) {
                    (Some(ts0), Some(fc), Some(lc))
                        if lc > fc && fc >= ts0 && first_chunk_tokens_est > 0 =>
                    {
                        RawTurnTiming {
                            tier: 2,
                            first_block_delay_ms: Some((fc - ts0) as f64),
                            first_block_tokens: Some(first_chunk_tokens_est as f64),
                            tail_decode_ms: Some((lc - fc) as f64),
                            ..Default::default()
                        }
                    }
                    (Some(ts0), _, _) if ts_ms > ts0 && ts_ms - ts0 <= 600_000 => RawTurnTiming {
                        tier: 3,
                        duration_ms: Some((ts_ms - ts0) as f64),
                        ..Default::default()
                    },
                    _ => RawTurnTiming {
                        tier: 3,
                        ..Default::default()
                    },
                };

                turn_start_ms = None;
                first_chunk_ts_ms = None;
                last_chunk_ts_ms = None;
                first_chunk_tokens_est = 0;

                let uid_suffix = if last_total_key.is_empty() {
                    format!("seq:{seq}")
                } else {
                    last_total_key.clone()
                };
                records.push(NormalizedUsageRecord {
                    event_uid: format!("{AGENT_CODEX}:{session_id}:{uid_suffix}"),
                    ts_ms,
                    agent_id: AGENT_CODEX,
                    session_id: session_id.clone(),
                    provider_tag: provider_tag.clone(),
                    raw_model: current_model.clone(),
                    is_subagent: false,
                    subagent_type: String::new(),
                    fresh_in,
                    cache_hit,
                    cache_write: pos_int(u.get("cache_write_input_tokens")),
                    out_visible,
                    out_thought,
                    explicit_cost_micro_usd: None,
                    timing,
                });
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
        let next_aux = serde_json::to_string(&CodexResume {
            sid: session_id,
            m: current_model,
            p: provider_tag,
            tk: last_total_key,
            ts: turn_start_ms,
            fc: first_chunk_ts_ms,
            lc: last_chunk_ts_ms,
            fct: first_chunk_tokens_est,
        })
        .unwrap_or_else(|_| "0".to_owned());
        ScanResult {
            cursor: SyncCursor {
                source_path: source_path.to_owned(),
                agent_id: AGENT_CODEX,
                inode: res.inode,
                byte_offset: res.new_offset,
                last_rowid: next_rowid,
                file_size: res.size,
                mtime_ms: res.mtime_ms,
                wal_size: 0,
                wal_mtime_ms: 0,
                aux_offset: 0,
                aux_inode: next_aux,
                aux_size: 0,
                updated_ms: now_ms(),
            },
            records,
            skipped_busy: false,
            skipped_unchanged: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::time::Instant;

    #[test]
    fn codex_resume_preserves_tier2_chunk_timestamps_across_incremental_reads() {
        let dir = std::env::temp_dir().join(format!("pulse-cx-{}", crate::util::now_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("c.jsonl");
        fs::write(
            &file,
            concat!(
                r#"{"type":"session_meta","payload":{"id":"cx1","model":"gpt-5-codex","model_provider":"openai"}}"#, "\n",
                r#"{"type":"event_msg","timestamp":"2026-12-30T10:00:00Z","payload":{"type":"user_message"}}"#, "\n",
                r#"{"type":"event_msg","timestamp":"2026-12-30T10:00:02Z","payload":{"type":"agent_message","message":"hello world hello world"}}"#, "\n",
                r#"{"type":"event_msg","timestamp":"2026-12-30T10:00:05Z","payload":{"type":"agent_message","message":"streaming more text"}}"#, "\n",
            ),
        )
        .unwrap();
        let ctx = ScanContext { deadline: Instant::now() + std::time::Duration::from_secs(5) };
        let r1 = CodexAdapter.scan_incremental(
            file.to_str().unwrap(),
            &SyncCursor::empty(file.to_string_lossy().into_owned(), AGENT_CODEX),
            &ctx,
        );
        assert!(r1.records.is_empty());

        let mut f = fs::OpenOptions::new().append(true).open(&file).unwrap();
        writeln!(
            f,
            r#"{{"type":"event_msg","timestamp":"2026-12-30T10:00:06Z","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":500,"cached_input_tokens":0,"output_tokens":300,"reasoning_output_tokens":0}},"last_token_usage":{{"input_tokens":500,"cached_input_tokens":0,"output_tokens":300,"reasoning_output_tokens":0}}}}}}}}"#
        )
        .unwrap();
        drop(f);

        let r2 = CodexAdapter.scan_incremental(file.to_str().unwrap(), &r1.cursor, &ctx);
        assert_eq!(r2.records.len(), 1);
        assert_eq!(r2.records[0].timing.tier, 2);
        assert_eq!(r2.records[0].timing.first_block_delay_ms, Some(2_000.0));
        assert_eq!(r2.records[0].timing.tail_decode_ms, Some(3_000.0));
        let _ = fs::remove_dir_all(&dir);
    }
}
