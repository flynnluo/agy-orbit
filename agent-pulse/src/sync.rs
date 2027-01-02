//! Incremental sync coordinator and TTL-cached local source probe.

use crate::adapters::agy::AgyAdapter;
use crate::adapters::codex::CodexAdapter;
use crate::adapters::opencode::OpenCodeAdapter;
use crate::adapters::pi::PiAdapter;
use crate::adapters::{now_ms, AgentAdapter, ScanContext};
use crate::db::PulseDatabase;
use crate::sqlite::SqliteError;
use crate::types::{NormalizedUsageRecord, SourceProbeStatus, SyncCursor};
use crate::mcp_stdio::CancelToken;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const PROBE_TTL: Duration = Duration::from_secs(15);
const DISCOVER_TTL: Duration = Duration::from_secs(30);

fn dir_mtime_sig(dir: &Path) -> i64 {
    std::fs::metadata(dir)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn discover_signature(agent_id: i64, home_dir: &Path) -> i64 {
    match agent_id {
        crate::types::AGENT_AGY => {
            let mut h = 0i64;
            for d in ["antigravity", "antigravity-cli", "antigravity-ide"] {
                h = h.wrapping_mul(31).wrapping_add(dir_mtime_sig(&home_dir.join(".gemini").join(d).join("conversations")));
            }
            h
        }
        crate::types::AGENT_PI => dir_mtime_sig(&home_dir.join(".pi/agent/sessions")),
        crate::types::AGENT_CODEX => dir_mtime_sig(&home_dir.join(".codex/sessions")),
        _ => 0,
    }
}

struct DiscoverCacheEntry {
    home_key: String,
    sig: i64,
    expires_at: Instant,
    paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSummary {
    pub elapsed_ms: i64,
    pub throttled: bool,
    pub budget_exhausted: bool,
    pub cancelled: bool,
    pub sources_scanned: usize,
    pub sources_skipped_unchanged: usize,
    pub sources_skipped_busy: usize,
    pub records_parsed: usize,
    pub inserted: usize,
    pub updated: usize,
}

pub struct ScanBatch {
    pub budget_exhausted: bool,
    pub cancelled: bool,
    pub sources_scanned: usize,
    pub sources_skipped_unchanged: usize,
    pub sources_skipped_busy: usize,
    pub records: Vec<NormalizedUsageRecord>,
    pub dirty_cursors: Vec<SyncCursor>,
}

pub struct ProbeCache {
    key: String,
    data_rev: i64,
    expires_at: Instant,
    value: Vec<SourceProbeStatus>,
}

pub struct SyncEngine {
    adapters: Vec<Box<dyn AgentAdapter>>,
    probe_cache: Mutex<Option<ProbeCache>>,
    discover_cache: Mutex<HashMap<i64, DiscoverCacheEntry>>,
    sync_gate: Mutex<()>,
}

impl SyncEngine {
    pub fn new() -> Self {
        Self {
            adapters: vec![
                Box::new(AgyAdapter),
                Box::new(PiAdapter),
                Box::new(CodexAdapter),
                Box::new(OpenCodeAdapter),
            ],
            probe_cache: Mutex::new(None),
            discover_cache: Mutex::new(HashMap::new()),
            sync_gate: Mutex::new(()),
        }
    }

    pub fn is_syncing(&self) -> bool {
        self.sync_gate.try_lock().is_err()
    }

    pub fn clear_discover_cache(&self) {
        if let Ok(mut guard) = self.discover_cache.lock() {
            guard.clear();
        }
    }

    fn discover_cached(&self, adapter: &dyn AgentAdapter, home_dir: &Path) -> Vec<String> {
        let aid = adapter.agent_id();
        let home_key = home_dir.to_string_lossy().into_owned();
        let sig = discover_signature(aid, home_dir);
        let now = Instant::now();
        if let Ok(guard) = self.discover_cache.lock() {
            if let Some(entry) = guard.get(&aid) {
                if entry.home_key == home_key && entry.sig == sig && entry.expires_at > now {
                    return entry.paths.clone();
                }
            }
        }
        let paths = adapter.discover_sources(home_dir);
        if let Ok(mut guard) = self.discover_cache.lock() {
            guard.insert(
                aid,
                DiscoverCacheEntry {
                    home_key,
                    sig,
                    expires_at: now + DISCOVER_TTL,
                    paths: paths.clone(),
                },
            );
        }
        paths
    }

    pub fn clear_probe_cache(&self) {
        if let Ok(mut guard) = self.probe_cache.lock() {
            *guard = None;
        }
    }

    /// Lock-free filesystem scan using a pre-snapshotted map of cursors.
    pub fn scan_sources(
        &self,
        home_dir: &Path,
        prev_cursors: &HashMap<(i64, String), SyncCursor>,
        budget_ms: u64,
        cancel: Option<&CancelToken>,
    ) -> ScanBatch {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(budget_ms);
        let mut budget_exhausted = false;
        let mut cancelled = false;
        let mut sources_scanned = 0usize;
        let mut sources_skipped_unchanged = 0usize;
        let mut sources_skipped_busy = 0usize;
        let mut records: Vec<NormalizedUsageRecord> = Vec::new();
        let mut dirty_cursors: Vec<SyncCursor> = Vec::new();
        let ctx = ScanContext { deadline };

        for adapter in &self.adapters {
            if cancel.is_some_and(CancelToken::is_cancelled) {
                cancelled = true;
                break;
            }
            if Instant::now() > deadline {
                budget_exhausted = true;
                break;
            }

            let agent_id = adapter.agent_id();
            for source_path in self.discover_cached(adapter.as_ref(), home_dir) {
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    cancelled = true;
                    break;
                }
                if Instant::now() > deadline {
                    budget_exhausted = true;
                    break;
                }

                let prev_cursor = prev_cursors
                    .get(&(agent_id, source_path.clone()))
                    .cloned()
                    .unwrap_or_else(|| SyncCursor::empty(source_path.clone(), agent_id));
                let res = adapter.scan_incremental(&source_path, &prev_cursor, &ctx);
                if res.skipped_busy {
                    sources_skipped_busy += 1;
                    continue;
                }
                if res.skipped_unchanged {
                    sources_skipped_unchanged += 1;
                    let changed = res.cursor.inode != prev_cursor.inode
                        || res.cursor.file_size != prev_cursor.file_size
                        || res.cursor.mtime_ms != prev_cursor.mtime_ms
                        || res.cursor.wal_size != prev_cursor.wal_size
                        || res.cursor.wal_mtime_ms != prev_cursor.wal_mtime_ms
                        || res.cursor.last_rowid != prev_cursor.last_rowid;
                    if changed {
                        dirty_cursors.push(res.cursor);
                    }
                    continue;
                }
                sources_scanned += 1;
                if !res.records.is_empty() {
                    records.extend(res.records);
                }
                dirty_cursors.push(res.cursor);
            }
            if cancelled || budget_exhausted {
                break;
            }
        }

        ScanBatch {
            budget_exhausted,
            cancelled,
            sources_scanned,
            sources_skipped_unchanged,
            sources_skipped_busy,
            records,
            dirty_cursors,
        }
    }

    /// Two-phase sync: brief DB lock to read cursors, lock-free scan, brief DB lock single-tx commit.
    pub fn run_two_phase_sync(
        &self,
        db_lock: &Mutex<PulseDatabase>,
        home_dir: &Path,
        budget_ms: u64,
        throttle_sec: u64,
        cancel: Option<&CancelToken>,
    ) -> Result<SyncSummary, SqliteError> {
        let _sync_guard = self.sync_gate.lock().unwrap_or_else(|e| e.into_inner());
        let start_ms = now_ms();

        let prev_cursors = {
            let db = db_lock.lock().unwrap_or_else(|e| e.into_inner());
            if throttle_sec > 0 {
                let prev_ms = db
                    .get_meta("last_sync_ms")
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(0);
                if prev_ms > 0 && start_ms - prev_ms < (throttle_sec * 1000) as i64 {
                    return Ok(SyncSummary {
                        elapsed_ms: now_ms() - start_ms,
                        throttled: true,
                        budget_exhausted: false,
                        cancelled: false,
                        sources_scanned: 0,
                        sources_skipped_unchanged: 0,
                        sources_skipped_busy: 0,
                        records_parsed: 0,
                        inserted: 0,
                        updated: 0,
                    });
                }
            }
            db.list_cursors()
        };

        let mut batch = self.scan_sources(home_dir, &prev_cursors, budget_ms, cancel);
        let records_parsed = batch.records.len();
        let end_ms = now_ms();
        let (inserted, updated) = {
            let mut db = db_lock.lock().unwrap_or_else(|e| e.into_inner());
            db.ingest_records_and_cursors(
                &mut batch.records,
                &batch.dirty_cursors,
                (!batch.cancelled && !batch.budget_exhausted).then_some(end_ms),
            )?
        };
        if inserted > 0 || updated > 0 {
            self.clear_probe_cache();
        }

        Ok(SyncSummary {
            elapsed_ms: end_ms - start_ms,
            throttled: false,
            budget_exhausted: batch.budget_exhausted,
            cancelled: batch.cancelled,
            sources_scanned: batch.sources_scanned,
            sources_skipped_unchanged: batch.sources_skipped_unchanged,
            sources_skipped_busy: batch.sources_skipped_busy,
            records_parsed,
            inserted,
            updated,
        })
    }

    pub fn run_incremental_sync(
        &self,
        db: &mut PulseDatabase,
        home_dir: &Path,
        budget_ms: u64,
        throttle_sec: u64,
        cancel: Option<&CancelToken>,
    ) -> Result<SyncSummary, SqliteError> {
        let _sync_guard = self.sync_gate.lock().unwrap_or_else(|e| e.into_inner());
        let start_ms = now_ms();

        if throttle_sec > 0 {
            let prev_ms = db
                .get_meta("last_sync_ms")
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);
            if prev_ms > 0 && start_ms - prev_ms < (throttle_sec * 1000) as i64 {
                return Ok(SyncSummary {
                    elapsed_ms: now_ms() - start_ms,
                    throttled: true,
                    budget_exhausted: false,
                    cancelled: false,
                    sources_scanned: 0,
                    sources_skipped_unchanged: 0,
                    sources_skipped_busy: 0,
                    records_parsed: 0,
                    inserted: 0,
                    updated: 0,
                });
            }
        }

        let prev_cursors = db.list_cursors();
        let mut batch = self.scan_sources(home_dir, &prev_cursors, budget_ms, cancel);
        let records_parsed = batch.records.len();
        let end_ms = now_ms();
        let (inserted, updated) = db.ingest_records_and_cursors(
            &mut batch.records,
            &batch.dirty_cursors,
            (!batch.cancelled && !batch.budget_exhausted).then_some(end_ms),
        )?;
        if inserted > 0 || updated > 0 {
            self.clear_probe_cache();
        }

        Ok(SyncSummary {
            elapsed_ms: end_ms - start_ms,
            throttled: false,
            budget_exhausted: batch.budget_exhausted,
            cancelled: batch.cancelled,
            sources_scanned: batch.sources_scanned,
            sources_skipped_unchanged: batch.sources_skipped_unchanged,
            sources_skipped_busy: batch.sources_skipped_busy,
            records_parsed,
            inserted,
            updated,
        })
    }

    pub fn probe_all_sources(&self, db: &mut PulseDatabase, home_dir: &Path) -> Vec<SourceProbeStatus> {
        let now = Instant::now();
        let data_rev = db.get_data_rev();
        let key = format!("{}|{}", db.db_path, home_dir.display());
        if let Ok(guard) = self.probe_cache.lock() {
            if let Some(ref entry) = *guard {
                if entry.key == key && entry.data_rev == data_rev && entry.expires_at > now {
                    return entry.value.clone();
                }
            }
        }
        let counts = db.get_event_counts_by_agent(data_rev);
        let out: Vec<SourceProbeStatus> = self
            .adapters
            .iter()
            .map(|a| a.probe_status(home_dir, *counts.get(&a.agent_id()).unwrap_or(&0)))
            .collect();
        if let Ok(mut guard) = self.probe_cache.lock() {
            *guard = Some(ProbeCache {
                key,
                data_rev,
                expires_at: now + PROBE_TTL,
                value: out.clone(),
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pricing::PricingEngine;
    use crate::util::now_nanos;
    use std::fs;
    use std::sync::Arc;

    #[test]
    fn two_phase_sync_commits_records_cursors_and_meta_together() {
        let root = std::env::temp_dir().join(format!("pulse-2p-{}-{}", std::process::id(), now_nanos()));
        let pi_dir = root.join(".pi/agent/sessions");
        fs::create_dir_all(&pi_dir).unwrap();
        fs::write(
            pi_dir.join("s1.jsonl"),
            concat!(
                r#"{"type":"session","id":"s1"}"#, "\n",
                r#"{"type":"model_change","provider":"anthropic","modelId":"claude-sonnet-4-6"}"#, "\n",
                r#"{"type":"message","id":"m1","timestamp":"2026-12-24T00:00:00Z","message":{"role":"assistant","durationMs":1500,"usage":{"input":100,"output":50,"cacheRead":0,"cacheWrite":0,"reasoning":0}}}"#, "\n",
            ),
        )
        .unwrap();

        let pricing = PricingEngine::load(None, None);
        let db = Arc::new(Mutex::new(PulseDatabase::open(":memory:", None, pricing).unwrap()));
        let engine = SyncEngine::new();
        let s1 = engine.run_two_phase_sync(&db, &root, 5_000, 0, None).unwrap();
        assert_eq!(s1.inserted, 1);
        assert_eq!(s1.sources_scanned, 1);
        {
            let guard = db.lock().unwrap();
            assert_eq!(guard.list_cursors().len(), 1);
            assert!(guard.get_meta("last_sync_ms").is_some());
            assert_eq!(guard.get_data_rev(), 1);
        }
        let s2 = engine.run_two_phase_sync(&db, &root, 5_000, 0, None).unwrap();
        assert_eq!(s2.inserted, 0);
        assert_eq!(s2.sources_skipped_unchanged, 1);
        let _ = fs::remove_dir_all(&root);
    }
}
