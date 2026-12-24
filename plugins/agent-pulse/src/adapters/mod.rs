//! Local agent log/DB adapters (read-only).

pub mod agy;
pub mod codex;
pub mod opencode;
pub mod pi;

use crate::jsonl::{stat_file_meta, FileMeta};
use crate::types::{ScanResult, SourceProbeStatus, SyncCursor};
use orbit_agy::time::parse_iso_epoch;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub struct ScanContext {
    pub deadline: Instant,
}

pub trait AgentAdapter: Send + Sync {
    fn agent_id(&self) -> i64;
    fn discover_sources(&self, home_dir: &Path) -> Vec<String>;
    fn probe_status(&self, home_dir: &Path, event_count_in_db: usize) -> SourceProbeStatus;
    fn scan_incremental(
        &self,
        source_path: &str,
        cursor: &SyncCursor,
        ctx: &ScanContext,
    ) -> ScanResult;
}

pub fn walk_jsonl(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for ent in entries.flatten() {
        let p = ent.path();
        if p.is_dir() {
            walk_jsonl(&p, out);
        } else if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            out.push(p.to_string_lossy().into_owned());
        }
    }
}

pub fn parse_ts_ms(raw: Option<&Value>, fallback_ms: i64) -> i64 {
    match raw {
        Some(Value::Number(n)) => {
            if let Some(f) = n.as_f64().filter(|v| v.is_finite()) {
                if f < 1e12 {
                    (f * 1000.0).round() as i64
                } else {
                    f.round() as i64
                }
            } else {
                fallback_ms
            }
        }
        Some(Value::String(s)) => parse_iso_epoch(s)
            .map(|sec| (sec * 1000.0).round() as i64)
            .unwrap_or(fallback_ms),
        _ => fallback_ms,
    }
}

pub fn pos_int(val: Option<&Value>) -> i64 {
    val.and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| v.trunc() as i64)
        .unwrap_or(0)
}

pub fn pos_f64(val: Option<&Value>) -> Option<f64> {
    val.and_then(Value::as_f64).filter(|v| v.is_finite())
}

pub struct DbWalMeta {
    pub db_meta: FileMeta,
    pub wal_size: u64,
    pub wal_mtime_ms: i64,
    pub rotated: bool,
    pub unchanged: bool,
}

pub fn stat_db_with_wal(db_path: &Path, cursor: &SyncCursor) -> Option<DbWalMeta> {
    let db_meta = stat_file_meta(db_path)?;
    let wal_path = PathBuf::from(format!("{}-wal", db_path.to_string_lossy()));
    let wal_meta = stat_file_meta(&wal_path);
    let wal_size = wal_meta.as_ref().map_or(0, |m| m.size);
    let wal_mtime_ms = wal_meta.as_ref().map_or(0, |m| m.mtime_ms);
    let rotated = (cursor.inode != "0" && cursor.inode != db_meta.inode)
        || db_meta.size < cursor.file_size;
    let unchanged = !rotated
        && cursor.file_size == db_meta.size
        && cursor.mtime_ms == db_meta.mtime_ms
        && cursor.wal_size == wal_size
        && cursor.wal_mtime_ms == wal_mtime_ms;
    Some(DbWalMeta {
        db_meta,
        wal_size,
        wal_mtime_ms,
        rotated,
        unchanged,
    })
}

pub use orbit_agy::time::now_ms;
