//! Incremental sync coordinator and TTL-cached local source probe.

use crate::adapters::agy::AgyAdapter;
use crate::adapters::codex::CodexAdapter;
use crate::adapters::opencode::OpenCodeAdapter;
use crate::adapters::pi::PiAdapter;
use crate::adapters::{now_ms, AgentAdapter, ScanContext};
use crate::db::PulseDatabase;
use crate::sqlite::SqliteError;
use crate::types::{NormalizedUsageRecord, SourceProbeStatus, SyncCursor};
use orbit_mcp::CancelToken;
use serde::Serialize;
use std::path::Path;
use std::time::{Duration, Instant};

const PROBE_TTL: Duration = Duration::from_secs(15);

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

pub struct ProbeCache {
    key: String,
    data_rev: i64,
    expires_at: Instant,
    value: Vec<SourceProbeStatus>,
}

pub struct SyncEngine {
    adapters: Vec<Box<dyn AgentAdapter>>,
    probe_cache: Option<ProbeCache>,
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
            probe_cache: None,
        }
    }

    pub fn clear_probe_cache(&mut self) {
        self.probe_cache = None;
    }

    pub fn run_incremental_sync(
        &mut self,
        db: &mut PulseDatabase,
        home_dir: &Path,
        budget_ms: u64,
        throttle_sec: u64,
        cancel: Option<&CancelToken>,
    ) -> Result<SyncSummary, SqliteError> {
        let start_ms = now_ms();
        let start = Instant::now();
        let deadline = start + Duration::from_millis(budget_ms);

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

        let mut budget_exhausted = false;
        let mut cancelled = false;
        let mut sources_scanned = 0usize;
        let mut sources_skipped_unchanged = 0usize;
        let mut sources_skipped_busy = 0usize;
        let mut all_records: Vec<NormalizedUsageRecord> = Vec::new();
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

            for source_path in adapter.discover_sources(home_dir) {
                if cancel.is_some_and(CancelToken::is_cancelled) {
                    cancelled = true;
                    break;
                }
                if Instant::now() > deadline {
                    budget_exhausted = true;
                    break;
                }

                let prev_cursor = db.get_cursor(&source_path, adapter.agent_id());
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
                    all_records.extend(res.records);
                }
                dirty_cursors.push(res.cursor);
            }
            if cancelled || budget_exhausted {
                break;
            }
        }

        let records_parsed = all_records.len();
        let (inserted, updated) = db.ingest_records(&mut all_records)?;
        if !dirty_cursors.is_empty() {
            db.conn.exec("BEGIN IMMEDIATE")?;
            let res = dirty_cursors.iter().try_for_each(|c| db.save_cursor(c));
            if res.is_ok() {
                db.conn.exec("COMMIT")?;
            } else {
                let _ = db.conn.exec("ROLLBACK");
                return Err(res.unwrap_err());
            }
        }
        if inserted > 0 || updated > 0 {
            self.clear_probe_cache();
        }

        let end_ms = now_ms();
        if !cancelled {
            db.set_meta("last_sync_ms", &end_ms.to_string(), end_ms)?;
        }

        Ok(SyncSummary {
            elapsed_ms: end_ms - start_ms,
            throttled: false,
            budget_exhausted,
            cancelled,
            sources_scanned,
            sources_skipped_unchanged,
            sources_skipped_busy,
            records_parsed,
            inserted,
            updated,
        })
    }

    pub fn probe_all_sources(&mut self, db: &mut PulseDatabase, home_dir: &Path) -> Vec<SourceProbeStatus> {
        let now = Instant::now();
        let data_rev = db.get_data_rev();
        let key = format!("{}|{}", db.db_path, home_dir.display());
        if let Some(ref entry) = self.probe_cache {
            if entry.key == key && entry.data_rev == data_rev && entry.expires_at > now {
                return entry.value.clone();
            }
        }
        let counts = db.get_event_counts_by_agent(data_rev);
        let out: Vec<SourceProbeStatus> = self
            .adapters
            .iter()
            .map(|a| a.probe_status(home_dir, *counts.get(&a.agent_id()).unwrap_or(&0)))
            .collect();
        self.probe_cache = Some(ProbeCache {
            key,
            data_rev,
            expires_at: now + PROBE_TTL,
            value: out.clone(),
        });
        out
    }
}
