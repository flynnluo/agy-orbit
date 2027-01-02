//! OpenCode SQLite adapter (v2 `session_message` + v1 `message` fallback).

use crate::adapters::{now_ms, pos_int, stat_db_with_wal, AgentAdapter, ScanContext};
use crate::sqlite::{Connection, SqlVal};
use crate::types::{
    NormalizedUsageRecord, RawTurnTiming, ScanResult, SourceProbeStatus, SyncCursor, AGENT_OPENCODE,
};
use crate::util::proc_env;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const OPENCODE_PARSER_VER: u64 = 2;

fn opencode_db_path(home_dir: &Path) -> PathBuf {
    proc_env("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir.join(".local").join("share"))
        .join("opencode")
        .join("opencode.db")
}

pub struct OpenCodeAdapter;

impl AgentAdapter for OpenCodeAdapter {
    fn agent_id(&self) -> i64 {
        AGENT_OPENCODE
    }

    fn discover_sources(&self, home_dir: &Path) -> Vec<String> {
        let p = opencode_db_path(home_dir);
        if p.exists() {
            vec![p.to_string_lossy().into_owned()]
        } else {
            Vec::new()
        }
    }

    fn probe_status(&self, home_dir: &Path, event_count_in_db: usize) -> SourceProbeStatus {
        let p = opencode_db_path(home_dir);
        let exists = p.exists();
        let status = if event_count_in_db > 0 {
            "active"
        } else if exists {
            "empty"
        } else {
            "missing"
        };
        SourceProbeStatus {
            agent_id: AGENT_OPENCODE,
            slug: "opencode".to_owned(),
            label: "OpenCode".to_owned(),
            status: status.to_owned(),
            source_count: usize::from(exists),
            paths: if exists {
                vec![p.to_string_lossy().into_owned()]
            } else {
                Vec::new()
            },
            note: Some("v2 session_message (Tier 1 native when available) + v1 message fallback (Tier 3)".to_owned()),
        }
    }

    fn scan_incremental(
        &self,
        source_path: &str,
        cursor: &SyncCursor,
        _ctx: &ScanContext,
    ) -> ScanResult {
        let Some(st_info) = stat_db_with_wal(Path::new(source_path), cursor) else {
            return ScanResult {
                cursor: cursor.clone(),
                records: Vec::new(),
                skipped_busy: false,
                skipped_unchanged: true,
            };
        };
        if st_info.unchanged && cursor.aux_size == OPENCODE_PARSER_VER {
            return ScanResult {
                cursor: cursor.clone(),
                records: Vec::new(),
                skipped_busy: false,
                skipped_unchanged: true,
            };
        }

        let since = if st_info.rotated || cursor.aux_size != OPENCODE_PARSER_VER {
            0
        } else {
            cursor.last_rowid
        };
        let mut max_updated_ms = since;

        let ro = match Connection::open_read_only(source_path) {
            Ok(c) => c,
            Err(err) => {
                return ScanResult {
                    cursor: cursor.clone(),
                    records: Vec::new(),
                    skipped_busy: err.is_busy(),
                    skipped_unchanged: !err.is_busy(),
                };
            }
        };
        let _ = ro.exec("PRAGMA busy_timeout = 100;");

        let tables: HashSet<String> = match ro
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .and_then(|mut st| st.query_map(&[], |r| r.column_string(0)))
        {
            Ok(v) => v.into_iter().collect(),
            Err(err) => {
                return ScanResult {
                    cursor: cursor.clone(),
                    records: Vec::new(),
                    skipped_busy: err.is_busy(),
                    skipped_unchanged: !err.is_busy(),
                };
            }
        };

        let use_v2 = tables.contains("session_message");
        let has_session_v2 = tables.contains("session_v2");
        if !use_v2 && !tables.contains("message") {
            let mut next = cursor.clone();
            next.inode = st_info.db_meta.inode;
            next.file_size = st_info.db_meta.size;
            next.mtime_ms = st_info.db_meta.mtime_ms;
            next.wal_size = st_info.wal_size;
            next.wal_mtime_ms = st_info.wal_mtime_ms;
            next.updated_ms = now_ms();
            return ScanResult {
                cursor: next,
                records: Vec::new(),
                skipped_busy: false,
                skipped_unchanged: true,
            };
        }

        let sql = if use_v2 && has_session_v2 {
            "SELECT m.id, m.session_id, m.time_created, m.time_updated, m.data, s.parent_id AS parent_id \
             FROM session_message m LEFT JOIN session_v2 s ON s.id = m.session_id \
             WHERE m.type = 'assistant' AND m.time_updated >= ? ORDER BY m.time_updated ASC"
        } else if use_v2 {
            "SELECT id, session_id, time_created, time_updated, data, NULL AS parent_id \
             FROM session_message WHERE type = 'assistant' AND time_updated >= ? ORDER BY time_updated ASC"
        } else {
            "SELECT id, session_id, time_created, time_updated, data, NULL AS parent_id \
             FROM message WHERE time_updated >= ? ORDER BY time_updated ASC"
        };

        let rows = match ro.prepare(sql).and_then(|mut st| {
            st.query_map(&[SqlVal::Int(since)], |r| {
                (
                    r.column_string(0),
                    r.column_string(1),
                    r.column_i64(2),
                    r.column_i64(3),
                    r.column_opt_string(4),
                    r.column_opt_string(5),
                )
            })
        }) {
            Ok(r) => r,
            Err(err) => {
                let mut next = cursor.clone();
                if !err.is_busy() {
                    next.inode = st_info.db_meta.inode;
                    next.file_size = st_info.db_meta.size;
                    next.mtime_ms = st_info.db_meta.mtime_ms;
                    next.wal_size = st_info.wal_size;
                    next.wal_mtime_ms = st_info.wal_mtime_ms;
                    next.updated_ms = now_ms();
                }
                return ScanResult {
                    cursor: next,
                    records: Vec::new(),
                    skipped_busy: err.is_busy(),
                    skipped_unchanged: !err.is_busy(),
                };
            }
        };

        let mut records = Vec::new();
        for (id, session_id, time_created, time_updated, data_opt, parent_id_opt) in rows {
            if time_updated > max_updated_ms {
                max_updated_ms = time_updated;
            }
            let Some(data_str) = data_opt else {
                continue;
            };
            let Ok(Value::Object(data)) = serde_json::from_str::<Value>(&data_str) else {
                continue;
            };
            if !use_v2 && data.get("role").and_then(Value::as_str) != Some("assistant") {
                continue;
            }
            let Some(Value::Object(tokens)) = data.get("tokens") else {
                continue;
            };
            let cache = tokens.get("cache").and_then(Value::as_object);
            let fresh_in = pos_int(tokens.get("input"));
            let out_visible = pos_int(tokens.get("output"));
            let out_thought = pos_int(tokens.get("reasoning"));
            let cache_hit = cache.map_or(0, |c| pos_int(c.get("read")));
            let cache_write = cache.map_or(0, |c| pos_int(c.get("write")));
            if fresh_in == 0 && out_visible == 0 && out_thought == 0 && cache_hit == 0 && cache_write == 0 {
                continue;
            }

            let time_obj = data.get("time").and_then(Value::as_object);
            let created_ms = time_obj
                .and_then(|t| t.get("created").and_then(Value::as_f64))
                .map(|v| v.round() as i64)
                .unwrap_or(if time_created > 0 { time_created } else { time_updated });
            let completed_ms = time_obj
                .and_then(|t| t.get("completed").and_then(Value::as_f64))
                .map(|v| v.round() as i64)
                .unwrap_or(time_updated);
            let first_token_ms = time_obj
                .and_then(|t| t.get("firstToken").and_then(Value::as_f64))
                .map(|v| v.round() as i64)
                .unwrap_or(0);
            let streamed_ms = time_obj
                .and_then(|t| t.get("streamed").and_then(Value::as_f64))
                .map(|v| v.round() as i64)
                .unwrap_or(0);

            let dur = (completed_ms > created_ms && completed_ms - created_ms <= 600_000)
                .then_some((completed_ms - created_ms) as f64);
            let native_ttft = (first_token_ms > created_ms && first_token_ms - created_ms <= 600_000)
                .then_some((first_token_ms - created_ms) as f64);
            let stream_end = if streamed_ms > first_token_ms {
                streamed_ms
            } else {
                completed_ms
            };
            let native_stream = native_ttft.and_then(|_| {
                (stream_end > first_token_ms && stream_end - first_token_ms <= 600_000)
                    .then_some((stream_end - first_token_ms) as f64)
            });

            let is_subagent = parent_id_opt.is_some_and(|p| !p.is_empty());
            let model_obj = data.get("model").and_then(Value::as_object);
            let provider_tag = model_obj
                .and_then(|m| m.get("providerID").and_then(Value::as_str))
                .filter(|s| !s.is_empty())
                .or_else(|| data.get("providerID").and_then(Value::as_str).filter(|s| !s.is_empty()))
                .or_else(|| data.get("provider").and_then(Value::as_str).filter(|s| !s.is_empty()))
                .unwrap_or("Session logs")
                .to_owned();
            let base_model = model_obj
                .and_then(|m| m.get("id").and_then(Value::as_str))
                .filter(|s| !s.is_empty())
                .or_else(|| data.get("modelID").and_then(Value::as_str).filter(|s| !s.is_empty()))
                .or_else(|| data.get("model").and_then(Value::as_str).filter(|s| !s.is_empty()))
                .unwrap_or("unknown");
            let variant = model_obj
                .and_then(|m| m.get("variant").and_then(Value::as_str))
                .map(str::trim)
                .unwrap_or("");
            let raw_model = if !variant.is_empty()
                && base_model != "unknown"
                && !base_model.ends_with(&format!("-{variant}"))
            {
                format!("{base_model}-{variant}")
            } else {
                base_model.to_owned()
            };
            let explicit_cost_micro_usd = data
                .get("cost")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| (v * 1_000_000.0).round() as i64);

            let timing = match (native_ttft, native_stream) {
                (Some(t), Some(s)) => RawTurnTiming {
                    tier: 1,
                    duration_ms: dur,
                    native_ttft_ms: Some(t),
                    native_stream_ms: Some(s),
                    ..Default::default()
                },
                _ => RawTurnTiming {
                    tier: 3,
                    duration_ms: dur,
                    ..Default::default()
                },
            };

            records.push(NormalizedUsageRecord {
                event_uid: format!("{AGENT_OPENCODE}:{session_id}:{id}"),
                ts_ms: if created_ms > 0 { created_ms } else { time_updated },
                agent_id: AGENT_OPENCODE,
                session_id,
                provider_tag,
                raw_model,
                is_subagent,
                subagent_type: if is_subagent {
                    "subagent".to_owned()
                } else {
                    String::new()
                },
                fresh_in,
                cache_hit,
                cache_write,
                out_visible,
                out_thought,
                explicit_cost_micro_usd,
                timing,
            });
        }

        ScanResult {
            cursor: SyncCursor {
                source_path: source_path.to_owned(),
                agent_id: AGENT_OPENCODE,
                inode: st_info.db_meta.inode,
                byte_offset: cursor.byte_offset,
                last_rowid: max_updated_ms,
                file_size: st_info.db_meta.size,
                mtime_ms: st_info.db_meta.mtime_ms,
                wal_size: st_info.wal_size,
                wal_mtime_ms: st_info.wal_mtime_ms,
                aux_offset: 0,
                aux_inode: "0".to_owned(),
                aux_size: OPENCODE_PARSER_VER,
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
    use std::time::Instant;

    #[test]
    fn opencode_v2_parses_native_timing_subagent_and_zero_cost() {
        let dir = std::env::temp_dir().join(format!("pulse-oc-{}", crate::util::now_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("opencode.db");
        let conn = Connection::open(db_path.to_str().unwrap()).unwrap();
        conn.exec(
            "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, parent_id TEXT);
             CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT, type TEXT, time_created INTEGER, time_updated INTEGER, data TEXT);
             INSERT INTO session_v2 VALUES ('sess-sub', 'sess-parent');
             INSERT INTO session_message VALUES ('m1', 'sess-sub', 'assistant', 1000, 5000, '{\"tokens\":{\"input\":400,\"output\":200,\"reasoning\":50,\"cache\":{\"read\":100,\"write\":20}},\"time\":{\"created\":1000,\"firstToken\":2000,\"completed\":5000,\"streamed\":4500},\"model\":{\"providerID\":\"openrouter\",\"id\":\"deepseek-v4\",\"variant\":\"high\"},\"cost\":0.0}');",
        )
        .unwrap();
        drop(conn);

        let ctx = ScanContext { deadline: Instant::now() + std::time::Duration::from_secs(5) };
        let res = OpenCodeAdapter.scan_incremental(
            db_path.to_str().unwrap(),
            &SyncCursor::empty(db_path.to_string_lossy().into_owned(), AGENT_OPENCODE),
            &ctx,
        );
        assert_eq!(res.records.len(), 1);
        let r = &res.records[0];
        assert!(r.is_subagent);
        assert_eq!(r.raw_model, "deepseek-v4-high");
        assert_eq!(r.explicit_cost_micro_usd, Some(0));
        assert_eq!(r.timing.tier, 1);
        assert_eq!(r.timing.native_ttft_ms, Some(1000.0));
        assert_eq!(r.timing.native_stream_ms, Some(2500.0));
        let _ = fs::remove_dir_all(&dir);
    }
}
