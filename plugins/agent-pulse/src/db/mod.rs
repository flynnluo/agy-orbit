//! SQLite v2 store (`PRAGMA user_version = 2`), modularized across window/cache/ingest/query.

mod cache;
mod ingest;
mod query;
mod window;

pub(crate) use cache::{to_agg_rows, AggAcc, QueryCache};
pub use window::{resolve_time_window, DAY_MS};
pub(crate) use window::{build_where, local_day_key, local_hour_key};

use crate::adapters::now_ms;
use crate::kinetics::KineticState;
use crate::pricing::{PricingEngine, ResolvedModelPrice};
use crate::sqlite::{Connection, SqlVal, SqliteError};
use crate::types::{
    MaintainOptions, MaintainResult, SyncCursor,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

const EMBEDDED_SCHEMA_SQL: &str = include_str!("../../schema/migrations.sql");
const SCHEMA_VERSION: i64 = 2;

const COVERING_INDEX_SQL: &str = "
  CREATE INDEX idx_events_ts_cover ON usage_events(
    ts_ms DESC, agent_id, model_id, is_subagent, provider_tag,
    fresh_in, cache_hit, cache_write, out_visible, out_thought,
    cost_micro_usd, explicit_cost, ttft_ms, tps_x10, timing_tier
  )
";

fn db_file_size(path: &str) -> Option<u64> {
    if path == ":memory:" || !Path::new(path).exists() {
        return None;
    }
    let mut total = fs::metadata(path).ok()?.len();
    for suffix in ["-wal", "-shm"] {
        if let Ok(m) = fs::metadata(format!("{path}{suffix}")) {
            total += m.len();
        }
    }
    Some(total)
}

fn load_schema_sql(plugin_root: Option<&Path>) -> String {
    if let Some(root) = plugin_root {
        for p in [root.join("schema/migrations.sql"), root.join("../schema/migrations.sql")] {
            if let Ok(s) = fs::read_to_string(&p) {
                return s;
            }
        }
    }
    EMBEDDED_SCHEMA_SQL.to_owned()
}

fn ensure_covering_index(conn: &Connection) -> Result<(), SqliteError> {
    let mut st = conn.prepare("PRAGMA index_info('idx_events_ts_cover')")?;
    let cols = st.query_map(&[], |r| r.column_opt_string(2))?;
    drop(st);
    if cols.iter().flatten().any(|c| c == "provider_tag") {
        return Ok(());
    }
    conn.exec("BEGIN IMMEDIATE")?;
    let res = (|| {
        conn.exec("DROP INDEX IF EXISTS idx_events_ts_cover")?;
        conn.exec(COVERING_INDEX_SQL)?;
        Ok(())
    })();
    if res.is_ok() {
        conn.exec("COMMIT")
    } else {
        let _ = conn.exec("ROLLBACK");
        res
    }
}


pub struct PulseDatabase {
    pub db_path: String,
    pub conn: Connection,
    pub pricing: PricingEngine,
    model_cache: HashMap<String, (i64, ResolvedModelPrice)>,
    kinetic_cache: HashMap<(i64, i64), KineticState>,
    query_cache: QueryCache,
    counts_cache: Option<(i64, HashMap<i64, usize>)>,
    models_cache: Option<(i64, Vec<String>)>,
}

impl PulseDatabase {
    pub fn open(
        db_path: &str,
        plugin_root: Option<&Path>,
        pricing: PricingEngine,
    ) -> Result<Self, SqliteError> {
        if db_path != ":memory:" {
            if let Some(parent) = Path::new(db_path).parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = fs::create_dir_all(parent);
                }
            }
        }
        let conn = Connection::open(db_path)?;
        conn.exec(
            "PRAGMA journal_mode = WAL;
             PRAGMA journal_size_limit = 2097152;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 3000;
             PRAGMA temp_store = MEMORY;
             PRAGMA foreign_keys = ON;",
        )?;

        let cur_ver = conn
            .prepare("PRAGMA user_version")?
            .query_row_opt(&[], |r| r.column_i64(0))?
            .unwrap_or(0);
        if cur_ver != SCHEMA_VERSION {
            let ddl = load_schema_sql(plugin_root);
            conn.exec("BEGIN IMMEDIATE")?;
            let res = (|| {
                if cur_ver > 0 && cur_ver < SCHEMA_VERSION {
                    conn.exec(
                        "DROP TABLE IF EXISTS quarter_hour_rollups;
                         DROP TABLE IF EXISTS usage_events;
                         DROP TABLE IF EXISTS dim_models;
                         DROP TABLE IF EXISTS sync_cursors;
                         DROP TABLE IF EXISTS model_kinetic_state;",
                    )?;
                }
                conn.exec(&ddl)?;
                conn.exec(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))?;
                Ok(())
            })();
            if res.is_ok() {
                conn.exec("COMMIT")?;
            } else {
                let _ = conn.exec("ROLLBACK");
                return Err(res.unwrap_err());
            }
        } else {
            ensure_covering_index(&conn)?;
        }

        Ok(Self {
            db_path: db_path.to_owned(),
            conn,
            pricing,
            model_cache: HashMap::new(),
            kinetic_cache: HashMap::new(),
            query_cache: QueryCache::new(),
            counts_cache: None,
            models_cache: None,
        })
    }

    pub(crate) fn invalidate_read_caches(&mut self) {
        self.query_cache.clear();
        self.counts_cache = None;
        self.models_cache = None;
    }

    pub fn get_cursor(&self, source_path: &str, agent_id: i64) -> SyncCursor {
        let Ok(mut st) = self.conn.prepare(
            "SELECT source_path, agent_id, inode, byte_offset, last_rowid, \
                    file_size, mtime_ms, wal_size, wal_mtime_ms, \
                    aux_offset, aux_inode, aux_size, updated_ms \
             FROM sync_cursors WHERE source_path = ?",
        ) else {
            return SyncCursor::empty(source_path.to_owned(), agent_id);
        };
        st.query_row_opt(&[SqlVal::Text(source_path.to_owned())], |r| SyncCursor {
            source_path: r.column_string(0),
            agent_id: r.column_i64(1),
            inode: r.column_string(2),
            byte_offset: r.column_i64(3).max(0) as u64,
            last_rowid: r.column_i64(4),
            file_size: r.column_i64(5).max(0) as u64,
            mtime_ms: r.column_i64(6),
            wal_size: r.column_i64(7).max(0) as u64,
            wal_mtime_ms: r.column_i64(8),
            aux_offset: r.column_i64(9).max(0) as u64,
            aux_inode: r.column_string(10),
            aux_size: r.column_i64(11).max(0) as u64,
            updated_ms: r.column_i64(12),
        })
        .ok()
        .flatten()
        .unwrap_or_else(|| SyncCursor::empty(source_path.to_owned(), agent_id))
    }

    pub fn save_cursor(&self, c: &SyncCursor) -> Result<(), SqliteError> {
        self.conn.execute(
            "INSERT INTO sync_cursors (
               source_path, agent_id, inode, byte_offset, last_rowid,
               file_size, mtime_ms, wal_size, wal_mtime_ms,
               aux_offset, aux_inode, aux_size, updated_ms
             ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(source_path) DO UPDATE SET
               agent_id = excluded.agent_id, inode = excluded.inode,
               byte_offset = excluded.byte_offset, last_rowid = excluded.last_rowid,
               file_size = excluded.file_size, mtime_ms = excluded.mtime_ms,
               wal_size = excluded.wal_size, wal_mtime_ms = excluded.wal_mtime_ms,
               aux_offset = excluded.aux_offset, aux_inode = excluded.aux_inode,
               aux_size = excluded.aux_size, updated_ms = excluded.updated_ms",
            &[
                SqlVal::Text(c.source_path.clone()),
                SqlVal::Int(c.agent_id),
                SqlVal::Text(c.inode.clone()),
                SqlVal::Int(c.byte_offset as i64),
                SqlVal::Int(c.last_rowid),
                SqlVal::Int(c.file_size as i64),
                SqlVal::Int(c.mtime_ms),
                SqlVal::Int(c.wal_size as i64),
                SqlVal::Int(c.wal_mtime_ms),
                SqlVal::Int(c.aux_offset as i64),
                SqlVal::Text(c.aux_inode.clone()),
                SqlVal::Int(c.aux_size as i64),
                SqlVal::Int(if c.updated_ms > 0 { c.updated_ms } else { now_ms() }),
            ],
        )?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Option<String> {
        self.conn
            .prepare("SELECT value FROM sync_meta WHERE key = ?")
            .ok()?
            .query_row_opt(&[SqlVal::Text(key.to_owned())], |r| r.column_string(0))
            .ok()
            .flatten()
    }

    pub fn set_meta(&self, key: &str, value: &str, ts_ms: i64) -> Result<(), SqliteError> {
        self.conn.execute(
            "INSERT INTO sync_meta (key, value, updated_ms) VALUES (?, ?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_ms = excluded.updated_ms",
            &[
                SqlVal::Text(key.to_owned()),
                SqlVal::Text(value.to_owned()),
                SqlVal::Int(ts_ms),
            ],
        )?;
        Ok(())
    }

    pub(crate) fn bump_data_rev(&self) -> Result<(), SqliteError> {
        let ts = now_ms();
        self.conn.execute(
            "INSERT INTO sync_meta (key, value, updated_ms) VALUES ('data_rev', '1', ?)
             ON CONFLICT(key) DO UPDATE SET
               value = CAST(CAST(sync_meta.value AS INTEGER) + 1 AS TEXT),
               updated_ms = excluded.updated_ms",
            &[SqlVal::Int(ts)],
        )?;
        Ok(())
    }

    pub fn get_data_rev(&self) -> i64 {
        self.get_meta("data_rev")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0)
    }

    pub fn get_prefs(&self) -> BTreeMap<String, Value> {
        let mut out = BTreeMap::new();
        if let Ok(mut st) = self.conn.prepare("SELECT key, value_json FROM ui_prefs") {
            if let Ok(rows) = st.query_map(&[], |r| (r.column_string(0), r.column_string(1))) {
                for (k, v) in rows {
                    if let Ok(parsed) = serde_json::from_str::<Value>(&v) {
                        out.insert(k, parsed);
                    }
                }
            }
        }
        out
    }

    pub fn set_prefs(&self, entries: &serde_json::Map<String, Value>) -> Result<(), SqliteError> {
        let ts = now_ms();
        self.conn.exec("BEGIN IMMEDIATE")?;
        let res = (|| {
            for (k, v) in entries {
                if k.is_empty() || k.len() > 64 {
                    continue;
                }
                let encoded = serde_json::to_string(v).unwrap_or_else(|_| "null".to_owned());
                self.conn.execute(
                    "INSERT INTO ui_prefs (key, value_json, updated_ms) VALUES (?, ?, ?)
                     ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_ms = excluded.updated_ms",
                    &[SqlVal::Text(k.clone()), SqlVal::Text(encoded), SqlVal::Int(ts)],
                )?;
            }
            Ok(())
        })();
        if res.is_ok() {
            self.conn.exec("COMMIT")
        } else {
            let _ = self.conn.exec("ROLLBACK");
            res
        }
    }

    pub fn get_event_counts_by_agent(&mut self, rev: i64) -> HashMap<i64, usize> {
        if let Some((cached_rev, ref map)) = self.counts_cache {
            if cached_rev == rev {
                return map.clone();
            }
        }
        let mut map = HashMap::new();
        if let Ok(mut st) = self
            .conn
            .prepare("SELECT agent_id, COUNT(*) FROM usage_events GROUP BY agent_id")
        {
            if let Ok(rows) = st.query_map(&[], |r| (r.column_i64(0), r.column_i64(1))) {
                for (aid, cnt) in rows {
                    map.insert(aid, cnt.max(0) as usize);
                }
            }
        }
        self.counts_cache = Some((rev, map.clone()));
        map
    }

    pub(crate) fn get_distinct_models(&mut self, rev: i64) -> Vec<String> {
        if let Some((cached_rev, ref list)) = self.models_cache {
            if cached_rev == rev {
                return list.clone();
            }
        }
        let list = self
            .conn
            .prepare(
                "SELECT DISTINCT m.canonical_name FROM dim_models m \
                 WHERE EXISTS (SELECT 1 FROM usage_events e WHERE e.model_id = m.model_id) \
                 ORDER BY m.canonical_name",
            )
            .and_then(|mut st| st.query_map(&[], |r| r.column_string(0)))
            .unwrap_or_default();
        self.models_cache = Some((rev, list.clone()));
        list
    }

    pub(crate) fn get_or_create_model(&mut self, raw_name: &str) -> Result<(i64, ResolvedModelPrice), SqliteError> {
        let key = if raw_name.is_empty() { "unknown" } else { raw_name };
        if let Some(hit) = self.model_cache.get(key) {
            return Ok(hit.clone());
        }
        let price = self.pricing.resolve(key);
        self.conn.execute(
            "INSERT INTO dim_models (raw_name, canonical_name, is_priced) VALUES (?, ?, ?)
             ON CONFLICT(raw_name) DO UPDATE SET
               canonical_name = excluded.canonical_name,
               is_priced = excluded.is_priced",
            &[
                SqlVal::Text(price.raw_name.clone()),
                SqlVal::Text(price.canonical_name.clone()),
                SqlVal::Int(i64::from(price.is_priced)),
            ],
        )?;
        let model_id = self
            .conn
            .prepare("SELECT model_id FROM dim_models WHERE raw_name = ?")?
            .query_row_opt(&[SqlVal::Text(price.raw_name.clone())], |r| r.column_i64(0))?
            .unwrap_or(0);
        let entry = (model_id, price);
        self.model_cache.insert(key.to_owned(), entry.clone());
        Ok(entry)
    }

    pub(crate) fn load_kinetic(&mut self, agent_id: i64, model_id: i64) -> KineticState {
        let key = (agent_id, model_id);
        if let Some(hit) = self.kinetic_cache.get(&key) {
            return hit.clone();
        }
        let mut state = KineticState::default();
        if let Ok(mut st) = self.conn.prepare(
            "SELECT sample_count, theta_json, cov_json FROM model_kinetic_state WHERE agent_id = ? AND model_id = ?",
        ) {
            if let Ok(Some((sc, tj, cj))) =
                st.query_row_opt(&[SqlVal::Int(agent_id), SqlVal::Int(model_id)], |r| {
                    (r.column_i64(0), r.column_string(1), r.column_string(2))
                })
            {
                if let (Ok(theta), Ok(cov)) = (
                    serde_json::from_str::<Vec<f64>>(&tj),
                    serde_json::from_str::<Vec<f64>>(&cj),
                ) {
                    if theta.len() == 4 && cov.len() == 16 {
                        state.sample_count = sc;
                        state.theta.copy_from_slice(&theta);
                        state.cov.copy_from_slice(&cov);
                    }
                }
            }
        }
        self.kinetic_cache.insert(key, state.clone());
        state
    }


    pub fn maintain(&mut self, opts: &MaintainOptions) -> Result<MaintainResult, SqliteError> {
        let size_before = db_file_size(&self.db_path);
        let mut pruned_events = 0usize;
        let mut pruned_orphan_models = 0usize;

        if opts.prune_days > 0 {
            let cutoff_ms = now_ms() - opts.prune_days * DAY_MS;
            self.conn.exec("BEGIN IMMEDIATE")?;
            let res: Result<(), SqliteError> = (|| {
                pruned_events = self
                    .conn
                    .execute("DELETE FROM usage_events WHERE ts_ms < ?", &[SqlVal::Int(cutoff_ms)])?;
                pruned_orphan_models = self.conn.execute(
                    "DELETE FROM dim_models WHERE NOT EXISTS (SELECT 1 FROM usage_events e WHERE e.model_id = dim_models.model_id)",
                    &[],
                )?;
                if pruned_events > 0 || pruned_orphan_models > 0 {
                    self.bump_data_rev()?;
                    self.model_cache.clear();
                    self.kinetic_cache.clear();
                    self.invalidate_read_caches();
                }
                Ok(())
            })();
            if res.is_ok() {
                self.conn.exec("COMMIT")?;
            } else {
                let _ = self.conn.exec("ROLLBACK");
                return Err(res.unwrap_err());
            }
        }

        let checkpoint = if opts.checkpoint {
            let row = self
                .conn
                .prepare("PRAGMA wal_checkpoint(TRUNCATE)")?
                .query_row_opt(&[], |r| (r.column_i64(0), r.column_i64(1), r.column_i64(2)))?;
            Some(match row {
                Some((b, l, c)) => format!("busy={b},log={l},checkpointed={c}"),
                None => "done".to_owned(),
            })
        } else {
            None
        };

        let vacuumed = if opts.vacuum {
            self.conn.exec("VACUUM")?;
            true
        } else {
            false
        };

        Ok(MaintainResult {
            checkpoint,
            vacuumed,
            pruned_events,
            pruned_orphan_models,
            size_before_bytes: size_before,
            size_after_bytes: db_file_size(&self.db_path),
        })
    }
}
