//! Antigravity conversation DB adapter (Tier 1 native timings + transcript.jsonl effort suffix).

use crate::adapters::{now_ms, stat_db_with_wal, AgentAdapter, ScanContext};
use crate::jsonl::{scan_jsonl_incremental, stat_file_meta};
use crate::proto::{parse_agy_gen_metadata, parse_agy_step_metadata, AgyGenMetadata, AgyStepTiming};
use crate::sqlite::{Connection, SqlVal};
use crate::types::{
    NormalizedUsageRecord, RawTurnTiming, ScanResult, SourceProbeStatus, SyncCursor, AGENT_AGY,
};
use crate::util::TRANSCRIPT_REL;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const AGY_FLAVORS: &[(&str, &str)] = &[
    ("antigravity", "Antigravity (app)"),
    ("antigravity-cli", "Antigravity (cli)"),
    ("antigravity-ide", "Antigravity (ide)"),
];

fn read_transcript_models(
    transcript_path: &Path,
    inode: &str,
    byte_offset: u64,
    deadline: std::time::Instant,
    step_models: &mut HashMap<i64, String>,
) -> Option<(u64, String, u64)> {
    let res = scan_jsonl_incremental(
        transcript_path,
        inode,
        byte_offset,
        &[b"\"PLANNER_RESPONSE\""],
        deadline,
        |obj| {
            if obj.get("type").and_then(Value::as_str) == Some("PLANNER_RESPONSE") {
                if let (Some(si), Some(model)) = (
                    obj.get("step_index").and_then(Value::as_i64),
                    obj.get("model").and_then(Value::as_str).map(str::trim),
                ) {
                    if !model.is_empty() {
                        step_models.insert(si, model.to_owned());
                    }
                }
            }
        },
    )?;
    Some((res.new_offset, res.inode, res.size))
}

fn get_flavor_tag(db_path: &str) -> &'static str {
    for (dir, tag) in AGY_FLAVORS {
        if db_path.contains(&format!("/.gemini/{dir}/"))
            || db_path.contains(&format!("\\.gemini\\{dir}\\"))
        {
            return tag;
        }
    }
    "Antigravity"
}

fn get_transcript_path(db_path: &Path) -> PathBuf {
    let conv_id = db_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let root = db_path
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new("."));
    root.join("brain").join(conv_id).join(TRANSCRIPT_REL)
}

pub struct AgyAdapter;

impl AgentAdapter for AgyAdapter {
    fn agent_id(&self) -> i64 {
        AGENT_AGY
    }

    fn discover_sources(&self, home_dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for (dir, _) in AGY_FLAVORS {
            let conv_dir = home_dir.join(".gemini").join(dir).join("conversations");
            let Ok(entries) = fs::read_dir(&conv_dir) else {
                continue;
            };
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("db") {
                    out.push(p.to_string_lossy().into_owned());
                }
            }
        }
        out.sort();
        out
    }

    fn probe_status(&self, home_dir: &Path, event_count_in_db: usize) -> SourceProbeStatus {
        let existing_dirs: Vec<String> = AGY_FLAVORS
            .iter()
            .map(|(dir, _)| home_dir.join(".gemini").join(dir).join("conversations"))
            .filter(|p| p.exists())
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let sources = self.discover_sources(home_dir);
        let status = if event_count_in_db > 0 {
            "active"
        } else if !existing_dirs.is_empty() {
            "empty"
        } else {
            "missing"
        };
        SourceProbeStatus {
            agent_id: AGENT_AGY,
            slug: "agy".to_owned(),
            label: "Antigravity".to_owned(),
            status: status.to_owned(),
            source_count: sources.len(),
            paths: existing_dirs,
            note: Some("Tier 1 native timings (conversations/*.db + transcript.jsonl effort suffix)".to_owned()),
        }
    }

    fn scan_incremental(
        &self,
        source_path: &str,
        cursor: &SyncCursor,
        ctx: &ScanContext,
    ) -> ScanResult {
        let db_path = Path::new(source_path);
        let Some(st_info) = stat_db_with_wal(db_path, cursor) else {
            return ScanResult {
                cursor: cursor.clone(),
                records: Vec::new(),
                skipped_busy: false,
                skipped_unchanged: true,
            };
        };
        if st_info.unchanged {
            return ScanResult {
                cursor: cursor.clone(),
                records: Vec::new(),
                skipped_busy: false,
                skipped_unchanged: true,
            };
        }

        let transcript_path = get_transcript_path(db_path);
        let tr_meta = stat_file_meta(&transcript_path);
        let start_idx = if st_info.rotated { 0 } else { cursor.last_rowid };
        let conv_id = db_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_owned();
        let provider_tag = get_flavor_tag(source_path).to_owned();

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

        let gm_rows = match ro
            .prepare("SELECT idx, data FROM gen_metadata WHERE idx >= ? ORDER BY idx")
            .and_then(|mut st| st.query_map(&[SqlVal::Int(start_idx)], |r| (r.column_i64(0), r.column_blob(1))))
        {
            Ok(rows) => rows,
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

        if gm_rows.is_empty() {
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

        let mut max_idx_seen = start_idx - 1;
        let mut parsed_gms: Vec<(i64, AgyGenMetadata)> = Vec::new();
        let mut min_step_idx = i64::MAX;
        let mut all_have_last_step = true;

        for (gm_idx, data) in gm_rows {
            if gm_idx > max_idx_seen {
                max_idx_seen = gm_idx;
            }
            if data.is_empty() {
                continue;
            }
            let Some(gm) = parse_agy_gen_metadata(&data) else {
                continue;
            };
            if let Some(lsi) = gm.last_step_index {
                min_step_idx = min_step_idx.min(lsi + 1);
            } else {
                all_have_last_step = false;
            }
            parsed_gms.push((gm_idx, gm));
        }

        if parsed_gms.is_empty() {
            let mut next = cursor.clone();
            next.inode = st_info.db_meta.inode;
            next.file_size = st_info.db_meta.size;
            next.mtime_ms = st_info.db_meta.mtime_ms;
            next.wal_size = st_info.wal_size;
            next.wal_mtime_ms = st_info.wal_mtime_ms;
            next.last_rowid = max_idx_seen + 1;
            next.updated_ms = now_ms();
            return ScanResult {
                cursor: next,
                records: Vec::new(),
                skipped_busy: false,
                skipped_unchanged: true,
            };
        }

        let step_rows = if all_have_last_step && min_step_idx < i64::MAX {
            ro.prepare("SELECT idx, metadata FROM steps WHERE step_type = 15 AND idx >= ? ORDER BY idx")
                .and_then(|mut st| st.query_map(&[SqlVal::Int(min_step_idx)], |r| (r.column_i64(0), r.column_blob(1))))
        } else {
            ro.prepare("SELECT idx, metadata FROM steps WHERE step_type = 15 ORDER BY idx")
                .and_then(|mut st| st.query_map(&[], |r| (r.column_i64(0), r.column_blob(1))))
        };
        let step_rows = match step_rows {
            Ok(rows) => rows,
            Err(err) => {
                return ScanResult {
                    cursor: cursor.clone(),
                    records: Vec::new(),
                    skipped_busy: err.is_busy(),
                    skipped_unchanged: !err.is_busy(),
                };
            }
        };

        let mut step_timings: HashMap<i64, AgyStepTiming> = HashMap::new();
        let mut step_idxs: Vec<i64> = Vec::new();
        for (s_idx, meta) in step_rows {
            step_idxs.push(s_idx);
            if !meta.is_empty() {
                step_timings.insert(s_idx, parse_agy_step_metadata(&meta));
            }
        }

        let mut pending: Vec<(i64, Option<i64>, AgyGenMetadata)> = Vec::new();
        let mut needed_steps: HashSet<i64> = HashSet::new();
        for (gm_idx, gm) in parsed_gms {
            let mut step_idx: Option<i64> = None;
            if let Some(lsi) = gm.last_step_index {
                let expected = lsi + 1;
                step_idx = if step_timings.contains_key(&expected) {
                    Some(expected)
                } else {
                    let pos = step_idxs.partition_point(|&si| si <= lsi);
                    step_idxs.get(pos).copied()
                };
            }
            if step_idx.is_none() && !all_have_last_step && (gm_idx as usize) < step_idxs.len() && gm_idx >= 0 {
                step_idx = Some(step_idxs[gm_idx as usize]);
            }
            if let Some(si) = step_idx {
                needed_steps.insert(si);
            }
            pending.push((gm_idx, step_idx, gm));
        }

        let mut next_aux_offset = cursor.aux_offset;
        let mut next_aux_inode = cursor.aux_inode.clone();
        let mut next_aux_size = cursor.aux_size;
        let mut step_models: HashMap<i64, String> = HashMap::new();

        if let Some(tm) = tr_meta.as_ref() {
            if !needed_steps.is_empty() {
                if let Some((off, ino, sz)) = read_transcript_models(
                    &transcript_path,
                    if st_info.rotated { "0" } else { &cursor.aux_inode },
                    if st_info.rotated { 0 } else { cursor.aux_offset },
                    ctx.deadline,
                    &mut step_models,
                ) {
                    next_aux_offset = off;
                    next_aux_inode = ino;
                    next_aux_size = sz;
                }
                let tr_changed = tm.inode != cursor.aux_inode || tm.size != cursor.aux_size;
                if !st_info.rotated
                    && cursor.aux_offset > 0
                    && tr_changed
                    && needed_steps.iter().any(|si| !step_models.contains_key(si))
                {
                    if let Some((off, ino, sz)) = read_transcript_models(
                        &transcript_path,
                        &tm.inode,
                        0,
                        ctx.deadline,
                        &mut step_models,
                    ) {
                        next_aux_offset = off;
                        next_aux_inode = ino;
                        next_aux_size = sz;
                    }
                }
            }
        }

        let mut records = Vec::with_capacity(pending.len());
        for (gm_idx, step_idx, gm) in pending {
            let st = step_idx.and_then(|si| step_timings.get(&si));
            let ts_ms = st
                .and_then(|t| t.start_ms.or(t.first_token_ms).or(t.completed_ms))
                .unwrap_or(st_info.db_meta.mtime_ms);
            let ttft_ms = gm.ttft_ms.or_else(|| {
                let s = st?;
                match (s.start_ms, s.first_token_ms) {
                    (Some(a), Some(b)) if b >= a => Some(b - a),
                    _ => None,
                }
            });
            let stream_ms = gm.stream_ms.or_else(|| {
                let s = st?;
                match (s.first_token_ms, s.completed_ms) {
                    (Some(a), Some(b)) if b >= a => Some(b - a),
                    _ => None,
                }
            });
            let raw_model = step_idx
                .and_then(|si| step_models.get(&si).cloned())
                .unwrap_or(gm.model_name);
            let event_uid = if !gm.request_id.is_empty() {
                // request_id is globally unique across forked/cloned conversation DBs.
                format!("{AGENT_AGY}:req:{}", gm.request_id)
            } else {
                format!("{AGENT_AGY}:{conv_id}:gm:{gm_idx}")
            };
            let timing = match (ttft_ms, stream_ms) {
                (Some(t), Some(s)) => RawTurnTiming {
                    tier: 1,
                    native_ttft_ms: Some(t as f64),
                    native_stream_ms: Some(s as f64),
                    ..Default::default()
                },
                _ => RawTurnTiming {
                    tier: 3,
                    ..Default::default()
                },
            };

            records.push(NormalizedUsageRecord {
                event_uid,
                ts_ms,
                agent_id: AGENT_AGY,
                session_id: conv_id.clone(),
                provider_tag: provider_tag.clone(),
                raw_model,
                is_subagent: gm.is_subagent,
                subagent_type: gm.subagent_type,
                fresh_in: gm.fresh_in,
                cache_hit: gm.cache_read,
                cache_write: 0,
                out_visible: gm.out_visible,
                out_thought: gm.out_thought,
                explicit_cost_micro_usd: None,
                timing,
            });
        }

        ScanResult {
            cursor: SyncCursor {
                source_path: source_path.to_owned(),
                agent_id: AGENT_AGY,
                inode: st_info.db_meta.inode,
                byte_offset: cursor.byte_offset,
                last_rowid: max_idx_seen + 1,
                file_size: st_info.db_meta.size,
                mtime_ms: st_info.db_meta.mtime_ms,
                wal_size: st_info.wal_size,
                wal_mtime_ms: st_info.wal_mtime_ms,
                aux_offset: next_aux_offset,
                aux_inode: next_aux_inode,
                aux_size: next_aux_size,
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
    use std::time::Instant;

    fn enc_varint(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let mut b = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            out.push(b);
            if v == 0 {
                break;
            }
        }
    }
    fn enc_len(out: &mut Vec<u8>, field: u64, data: &[u8]) {
        enc_varint(out, (field << 3) | 2);
        enc_varint(out, data.len() as u64);
        out.extend_from_slice(data);
    }
    fn enc_num(out: &mut Vec<u8>, field: u64, val: u64) {
        enc_varint(out, field << 3);
        enc_varint(out, val);
    }
    fn enc_kv(out: &mut Vec<u8>, k: &str, v: &str) {
        let mut p = Vec::new();
        enc_len(&mut p, 1, k.as_bytes());
        enc_len(&mut p, 2, v.as_bytes());
        enc_len(out, 20, &p);
    }

    #[test]
    fn agy_joins_transcript_effort_suffix_and_uses_req_uid() {
        let root = std::env::temp_dir().join(format!("pulse-agy-{}", crate::util::now_nanos()));
        let base = root.join(".gemini/antigravity");
        let conv_dir = base.join("conversations");
        let tr_dir = base.join("brain/conv-1/.system_generated/logs");
        fs::create_dir_all(&conv_dir).unwrap();
        fs::create_dir_all(&tr_dir).unwrap();
        fs::write(
            tr_dir.join("transcript.jsonl"),
            r#"{"type":"PLANNER_RESPONSE","step_index":5,"model":"gemini-4-neon-high"}"#.to_owned() + "\n",
        )
        .unwrap();

        let db_path = conv_dir.join("conv-1.db");
        let conn = Connection::open(db_path.to_str().unwrap()).unwrap();
        conn.exec(
            "CREATE TABLE gen_metadata (idx INTEGER PRIMARY KEY, data BLOB);
             CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, metadata BLOB);",
        )
        .unwrap();

        let mut usage = Vec::new();
        enc_num(&mut usage, 2, 1000);
        enc_num(&mut usage, 3, 250);
        enc_num(&mut usage, 5, 4000);
        let mut dur11 = Vec::new();
        enc_num(&mut dur11, 1, 2);
        let mut dur12 = Vec::new();
        enc_num(&mut dur12, 1, 1);
        let mut f1 = Vec::new();
        enc_len(&mut f1, 4, &usage);
        enc_len(&mut f1, 11, &dur11);
        enc_len(&mut f1, 12, &dur12);
        enc_len(&mut f1, 19, b"gemini-4-neon");
        enc_kv(&mut f1, "request_id", "rid-xyz");
        enc_kv(&mut f1, "last_step_index", "4");
        let mut gm_blob = Vec::new();
        enc_len(&mut gm_blob, 1, &f1);

        let mut ts1 = Vec::new();
        enc_num(&mut ts1, 1, 1_760_000_100);
        let mut step_blob = Vec::new();
        enc_len(&mut step_blob, 1, &ts1);

        conn.execute(
            "INSERT INTO gen_metadata (idx, data) VALUES (0, ?)",
            &[SqlVal::Blob(gm_blob)],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO steps (idx, step_type, metadata) VALUES (5, 15, ?)",
            &[SqlVal::Blob(step_blob)],
        )
        .unwrap();
        drop(conn);

        let ctx = ScanContext { deadline: Instant::now() + std::time::Duration::from_secs(5) };
        let res = AgyAdapter.scan_incremental(
            db_path.to_str().unwrap(),
            &SyncCursor::empty(db_path.to_string_lossy().into_owned(), AGENT_AGY),
            &ctx,
        );
        assert_eq!(res.records.len(), 1);
        let r = &res.records[0];
        assert_eq!(r.event_uid, "1:req:rid-xyz");
        assert_eq!(r.raw_model, "gemini-4-neon-high");
        assert_eq!(r.timing.tier, 1);
        assert_eq!(r.timing.native_ttft_ms, Some(2_000.0));
        assert_eq!(r.timing.native_stream_ms, Some(1_000.0));
        assert_eq!(r.ts_ms, 1_760_000_100_000);
        let _ = fs::remove_dir_all(&root);
    }
}
