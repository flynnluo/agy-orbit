//! SQLite v2 store (`PRAGMA user_version = 2`), modularized across window/cache/ingest/query.

mod cache;
mod ingest;
mod query;
mod window;

pub(crate) use cache::{to_agg_rows, AggAcc, QueryCache};
pub use window::{resolve_time_window, DAY_MS, HOUR_MS};
pub(crate) use window::{build_where, local_day_hour_key, local_day_key, local_hour_key};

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
    if !cols.iter().flatten().any(|c| c == "provider_tag") {
        conn.exec("BEGIN IMMEDIATE")?;
        let res = (|| {
            conn.exec("DROP INDEX IF EXISTS idx_events_ts_cover")?;
            conn.exec(COVERING_INDEX_SQL)?;
            Ok(())
        })();
        if res.is_ok() {
            conn.exec("COMMIT")?;
        } else {
            let _ = conn.exec("ROLLBACK");
            return res;
        }
    }
    conn.exec("CREATE INDEX IF NOT EXISTS idx_events_model ON usage_events(model_id);")
}


const ALLOWED_PREF_KEYS: &[&str] = &[
    "range",
    "subagentFilter",
    "splitModelsBySource",
    "liveSync",
    "chartMetric",
    "chartCollapsed",
    "showPrevOverlay",
    "breakdownGroup",
    "visibleCols",
    "colOrder",
];

fn ensure_tps_guard_migration(conn: &Connection) -> Result<(), SqliteError> {
    let cur = conn
        .prepare("SELECT value FROM sync_meta WHERE key = 'tps_guard_v'")?
        .query_row_opt(&[], |r| r.column_string(0))?;
    if cur.as_deref() == Some("3") {
        return Ok(());
    }
    let rows = conn
        .prepare(
            "SELECT event_uid, out_visible + out_thought, ttft_ms, duration_ms - ttft_ms, tps_x10
             FROM usage_events
             WHERE timing_tier = 1
               AND ttft_ms IS NOT NULL
               AND duration_ms IS NOT NULL
               AND (duration_ms - ttft_ms) > 0",
        )?
        .query_map(&[], |r| {
            (
                r.column_string(0),
                r.column_i64(1),
                r.column_i64(2),
                r.column_i64(3),
                r.column_opt_i64(4),
            )
        })?;
    let mut updates: Vec<(Option<i64>, String)> = Vec::new();
    for (uid, out_tot, ttft_ms, gen_ms, old_tps) in rows {
        let next_tps = crate::kinetics::recompute_tier1_tps_x10(out_tot, ttft_ms, gen_ms);
        if next_tps != old_tps {
            updates.push((next_tps, uid));
        }
    }

    conn.exec("BEGIN IMMEDIATE")?;
    let res = (|| {
        let updated = updates.len();
        if !updates.is_empty() {
            let mut upd_st = conn.prepare("UPDATE usage_events SET tps_x10 = ? WHERE event_uid = ?")?;
            for (next_tps, uid) in updates {
                upd_st.bind_all(&[
                    next_tps.map(SqlVal::Int).unwrap_or(SqlVal::Null),
                    SqlVal::Text(uid),
                ])?;
                let _ = upd_st.step()?;
            }
        }
        let ts = now_ms();
        conn.execute(
            "INSERT INTO sync_meta (key, value, updated_ms) VALUES ('tps_guard_v', '3', ?)
             ON CONFLICT(key) DO UPDATE SET value = '3', updated_ms = excluded.updated_ms",
            &[SqlVal::Int(ts)],
        )?;
        if updated > 0 {
            conn.execute(
                "INSERT INTO sync_meta (key, value, updated_ms) VALUES ('data_rev', '1', ?)
                 ON CONFLICT(key) DO UPDATE SET
                   value = CAST(CAST(sync_meta.value AS INTEGER) + 1 AS TEXT),
                   updated_ms = excluded.updated_ms",
                &[SqlVal::Int(ts)],
            )?;
        }
        Ok(())
    })();
    if res.is_ok() {
        conn.exec("COMMIT")?;
    } else {
        let _ = conn.exec("ROLLBACK");
    }
    res
}

fn ensure_v030_cleanup_migration(conn: &Connection) -> Result<(), SqliteError> {
    let cur = conn
        .prepare("SELECT value FROM sync_meta WHERE key = 'v030_cleanup_v'")?
        .query_row_opt(&[], |r| r.column_string(0))?;
    if cur.as_deref() == Some("1") {
        return Ok(());
    }
    let kinetic_rows = conn
        .prepare("SELECT agent_id, model_id, theta_json FROM model_kinetic_state")?
        .query_map(&[], |r| (r.column_i64(0), r.column_i64(1), r.column_string(2)))?;
    let mut poisoned: Vec<(i64, i64)> = Vec::new();
    for (aid, mid, tj) in kinetic_rows {
        if let Ok(theta) = serde_json::from_str::<Vec<f64>>(&tj) {
            if theta.first().is_some_and(|t0| *t0 >= 20_000.0) {
                poisoned.push((aid, mid));
            }
        }
    }

    conn.exec("BEGIN IMMEDIATE")?;
    let res = (|| {
        let _ = conn.execute("DELETE FROM sync_meta WHERE key LIKE 'last_hook_sync:%'", &[])?;
        if !poisoned.is_empty() {
            let mut del_st =
                conn.prepare("DELETE FROM model_kinetic_state WHERE agent_id = ? AND model_id = ?")?;
            for (aid, mid) in poisoned {
                del_st.bind_all(&[SqlVal::Int(aid), SqlVal::Int(mid)])?;
                let _ = del_st.step()?;
            }
        }
        // Migrate persisted legacy "stack" chart metric to "tokens" (Line mode).
        if let Some(raw) = conn
            .prepare("SELECT value_json FROM ui_prefs WHERE key = 'chartMetric'")?
            .query_row_opt(&[], |r| r.column_string(0))?
        {
            if raw.trim() == "\"stack\"" {
                let ts = now_ms();
                conn.execute(
                    "UPDATE ui_prefs SET value_json = '\"tokens\"', updated_ms = ? WHERE key = 'chartMetric'",
                    &[SqlVal::Int(ts)],
                )?;
            }
        }
        let ts = now_ms();
        conn.execute(
            "INSERT INTO sync_meta (key, value, updated_ms) VALUES ('v030_cleanup_v', '1', ?)
             ON CONFLICT(key) DO UPDATE SET value = '1', updated_ms = excluded.updated_ms",
            &[SqlVal::Int(ts)],
        )?;
        Ok(())
    })();
    if res.is_ok() {
        conn.exec("COMMIT")?;
    } else {
        let _ = conn.exec("ROLLBACK");
    }
    res
}

fn has_effort_suffix(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["-xhigh", "-high", "-medium", "-low", "-minimal", "-thinking"]
        .iter()
        .any(|sfx| lower.ends_with(sfx))
}

fn ensure_agy_req_dedup_migration(conn: &Connection) -> Result<(), SqliteError> {
    let cur = conn
        .prepare("SELECT value FROM sync_meta WHERE key = 'agy_dedup_v'")?
        .query_row_opt(&[], |r| r.column_string(0))?;
    if cur.as_deref() == Some("1") {
        return Ok(());
    }

    struct AgyCand {
        event_uid: String,
        raw_name: String,
        is_sub: bool,
        is_rekeyed: bool,
    }

    let rows = conn
        .prepare(
            "SELECT e.event_uid, m.raw_name, e.is_subagent
             FROM usage_events e
             JOIN dim_models m ON m.model_id = e.model_id
             WHERE e.agent_id = 1 AND e.event_uid NOT LIKE '%:gm:%'",
        )?
        .query_map(&[], |r| (r.column_string(0), r.column_string(1), r.column_i64(2) != 0))?;

    let mut groups: HashMap<String, Vec<AgyCand>> = HashMap::new();
    for (uid, raw_name, is_sub) in rows {
        let Some(rest) = uid.strip_prefix("1:") else {
            continue;
        };
        let Some((prefix, req_id)) = rest.split_once(':') else {
            continue;
        };
        if req_id.is_empty() {
            continue;
        }
        groups.entry(req_id.to_owned()).or_default().push(AgyCand {
            event_uid: uid.clone(),
            raw_name,
            is_sub,
            is_rekeyed: prefix == "req",
        });
    }

    let mut to_delete: Vec<String> = Vec::new();
    let mut to_rekey: Vec<(String, String)> = Vec::new();
    for (req_id, mut list) in groups {
        list.sort_by(|a, b| {
            let ka = (
                has_effort_suffix(&a.raw_name),
                a.is_sub,
                !a.raw_name.is_empty() && a.raw_name != "unknown",
                a.raw_name.len(),
                a.is_rekeyed,
            );
            let kb = (
                has_effort_suffix(&b.raw_name),
                b.is_sub,
                !b.raw_name.is_empty() && b.raw_name != "unknown",
                b.raw_name.len(),
                b.is_rekeyed,
            );
            kb.cmp(&ka).then_with(|| a.event_uid.cmp(&b.event_uid))
        });
        let winner = &list[0];
        let target_uid = format!("1:req:{req_id}");
        for loser in &list[1..] {
            to_delete.push(loser.event_uid.clone());
        }
        if winner.event_uid != target_uid {
            to_rekey.push((winner.event_uid.clone(), target_uid));
        }
    }

    conn.exec("BEGIN IMMEDIATE")?;
    let res = (|| {
        let mut deleted = 0usize;
        if !to_delete.is_empty() {
            let mut del_st = conn.prepare("DELETE FROM usage_events WHERE event_uid = ?")?;
            for uid in &to_delete {
                del_st.bind_all(&[SqlVal::Text(uid.clone())])?;
                let _ = del_st.step()?;
                deleted += 1;
            }
        }
        let mut rekeyed = 0usize;
        if !to_rekey.is_empty() {
            let mut upd_st =
                conn.prepare("UPDATE usage_events SET event_uid = ? WHERE event_uid = ?")?;
            for (old_uid, new_uid) in &to_rekey {
                upd_st.bind_all(&[SqlVal::Text(new_uid.clone()), SqlVal::Text(old_uid.clone())])?;
                let _ = upd_st.step()?;
                rekeyed += 1;
            }
        }
        if deleted > 0 {
            let _ = conn.execute(
                "DELETE FROM dim_models WHERE NOT EXISTS (SELECT 1 FROM usage_events e WHERE e.model_id = dim_models.model_id)",
                &[],
            );
        }
        let ts = now_ms();
        conn.execute(
            "INSERT INTO sync_meta (key, value, updated_ms) VALUES ('agy_dedup_v', '1', ?)
             ON CONFLICT(key) DO UPDATE SET value = '1', updated_ms = excluded.updated_ms",
            &[SqlVal::Int(ts)],
        )?;
        if deleted > 0 || rekeyed > 0 {
            conn.execute(
                "INSERT INTO sync_meta (key, value, updated_ms) VALUES ('data_rev', '1', ?)
                 ON CONFLICT(key) DO UPDATE SET
                   value = CAST(CAST(sync_meta.value AS INTEGER) + 1 AS TEXT),
                   updated_ms = excluded.updated_ms",
                &[SqlVal::Int(ts)],
            )?;
        }
        Ok(())
    })();
    if res.is_ok() {
        conn.exec("COMMIT")?;
    } else {
        let _ = conn.exec("ROLLBACK");
    }
    res
}

fn ensure_logs_colorder_migration(conn: &Connection) -> Result<(), SqliteError> {
    let cur = conn
        .prepare("SELECT value FROM sync_meta WHERE key = 'ui_colorder_v'")?
        .query_row_opt(&[], |r| r.column_string(0))?;
    if cur.as_deref() == Some("2") {
        return Ok(());
    }
    let existing = conn
        .prepare("SELECT value_json FROM ui_prefs WHERE key = 'colOrder'")?
        .query_row_opt(&[], |r| r.column_string(0))?;

    let mut next_json: Option<String> = None;
    if let Some(raw) = existing {
        if let Ok(mut obj) = serde_json::from_str::<Value>(&raw) {
            if let Some(logs_arr) = obj.get_mut("logs").and_then(Value::as_array_mut) {
                let mut hit_idx = None;
                let mut speed_idx = None;
                let mut ttft_idx = None;
                for (i, v) in logs_arr.iter().enumerate() {
                    match v.as_str() {
                        Some("hitRate") => hit_idx = Some(i),
                        Some("speed") => speed_idx = Some(i),
                        Some("ttft") => ttft_idx = Some(i),
                        _ => {}
                    }
                }
                // Upgrade legacy "hitRate -> speed -> ttft" ordering to "speed -> hitRate -> ttft".
                if let (Some(hi), Some(si), Some(ti)) = (hit_idx, speed_idx, ttft_idx) {
                    if hi < si && si < ti {
                        let hit_val = logs_arr.remove(hi);
                        let new_ttft = ti - 1;
                        logs_arr.insert(new_ttft, hit_val);
                        next_json = serde_json::to_string(&obj).ok();
                    }
                }
            }
        }
    }

    conn.exec("BEGIN IMMEDIATE")?;
    let res = (|| {
        let ts = now_ms();
        if let Some(encoded) = next_json {
            conn.execute(
                "INSERT INTO ui_prefs (key, value_json, updated_ms) VALUES ('colOrder', ?, ?)
                 ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_ms = excluded.updated_ms",
                &[SqlVal::Text(encoded), SqlVal::Int(ts)],
            )?;
        }
        conn.execute(
            "INSERT INTO sync_meta (key, value, updated_ms) VALUES ('ui_colorder_v', '2', ?)
             ON CONFLICT(key) DO UPDATE SET value = '2', updated_ms = excluded.updated_ms",
            &[SqlVal::Int(ts)],
        )?;
        Ok(())
    })();
    if res.is_ok() {
        conn.exec("COMMIT")?;
    } else {
        let _ = conn.exec("ROLLBACK");
    }
    res
}

pub struct PulseDatabase {
    pub db_path: String,
    pub conn: Connection,
    pub pricing: PricingEngine,
    model_cache: HashMap<String, (i64, ResolvedModelPrice)>,
    kinetic_cache: HashMap<(i64, i64), KineticState>,
    query_cache: QueryCache,
    counts_cache: Option<(i64, HashMap<i64, usize>)>,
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
            // Non-destructive schema initialization/upgrade: preserve existing usage history, cursors, and prefs.
            let ddl = load_schema_sql(plugin_root);
            conn.exec("BEGIN IMMEDIATE")?;
            let res = (|| {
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
        }
        ensure_covering_index(&conn)?;
        ensure_tps_guard_migration(&conn)?;
        ensure_agy_req_dedup_migration(&conn)?;
        ensure_logs_colorder_migration(&conn)?;
        ensure_v030_cleanup_migration(&conn)?;

        Ok(Self {
            db_path: db_path.to_owned(),
            conn,
            pricing,
            model_cache: HashMap::new(),
            kinetic_cache: HashMap::new(),
            query_cache: QueryCache::new(),
            counts_cache: None,
        })
    }

    pub(crate) fn invalidate_read_caches(&mut self) {
        self.query_cache.clear();
        self.counts_cache = None;
    }

    pub fn list_cursors(&self) -> HashMap<(i64, String), SyncCursor> {
        let mut out = HashMap::new();
        let Ok(mut st) = self.conn.prepare(
            "SELECT source_path, agent_id, inode, byte_offset, last_rowid, \
                    file_size, mtime_ms, wal_size, wal_mtime_ms, \
                    aux_offset, aux_inode, aux_size, updated_ms \
             FROM sync_cursors",
        ) else {
            return out;
        };
        if let Ok(rows) = st.query_map(&[], |r| SyncCursor {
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
        }) {
            for c in rows {
                out.insert((c.agent_id, c.source_path.clone()), c);
            }
        }
        out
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
                if !ALLOWED_PREF_KEYS.contains(&k.as_str()) {
                    continue;
                }
                let encoded = serde_json::to_string(v).unwrap_or_else(|_| "null".to_owned());
                if encoded.len() > 8_192 {
                    continue;
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{NormalizedUsageRecord, RawTurnTiming, AGENT_AGY};

    #[test]
    fn agy_dedup_migration_keeps_effort_suffix_and_rekeys() {
        let pricing = PricingEngine::load(None, None);
        let db = PulseDatabase::open(":memory:", None, pricing).expect("open");
        assert_eq!(db.get_data_rev(), 0, "fresh DB must not bump data_rev");

        // Seed legacy duplicate rows simulating a forked conversation DB.
        db.conn
            .execute(
                "INSERT INTO dim_models (raw_name, canonical_name, is_priced) VALUES ('gemini-4-neon', 'gemini-4-neon', 1), ('gemini-4-neon-high', 'gemini-4-neon-high', 1)",
                &[],
            )
            .expect("seed models");
        let mid_plain = db
            .conn
            .prepare("SELECT model_id FROM dim_models WHERE raw_name = 'gemini-4-neon'")
            .unwrap()
            .query_row_opt(&[], |r| r.column_i64(0))
            .unwrap()
            .unwrap();
        let mid_high = db
            .conn
            .prepare("SELECT model_id FROM dim_models WHERE raw_name = 'gemini-4-neon-high'")
            .unwrap()
            .query_row_opt(&[], |r| r.column_i64(0))
            .unwrap()
            .unwrap();

        db.conn
            .execute(
                "INSERT INTO usage_events (event_uid, ts_ms, agent_id, session_id, provider_tag, model_id, cost_micro_usd)
                 VALUES
                   ('1:conv-fork:req-abc', 1000, 1, 'conv-fork', 'Antigravity (app)', ?, 50000),
                   ('1:conv-orig:req-abc', 1000, 1, 'conv-orig', 'Antigravity (app)', ?, 50000)",
                &[SqlVal::Int(mid_plain), SqlVal::Int(mid_high)],
            )
            .expect("seed dup events");
        db.conn
            .execute("DELETE FROM sync_meta WHERE key = 'agy_dedup_v'", &[])
            .expect("reset flag");

        ensure_agy_req_dedup_migration(&db.conn).expect("migrate");

        let rows = db
            .conn
            .prepare("SELECT e.event_uid, e.session_id, m.raw_name FROM usage_events e JOIN dim_models m ON m.model_id = e.model_id")
            .unwrap()
            .query_map(&[], |r| (r.column_string(0), r.column_string(1), r.column_string(2)))
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "1:req:req-abc");
        assert_eq!(rows[0].1, "conv-orig");
        assert_eq!(rows[0].2, "gemini-4-neon-high");
        assert!(db.get_data_rev() >= 1);
    }

    #[test]
    fn ingest_refuses_to_downgrade_effort_suffixed_model() {
        let pricing = PricingEngine::load(None, None);
        let mut db = PulseDatabase::open(":memory:", None, pricing).expect("open");
        let mut first = vec![NormalizedUsageRecord {
            event_uid: "1:req:same-id".to_owned(),
            ts_ms: 1_700_000_000_000,
            agent_id: AGENT_AGY,
            session_id: "conv-orig".to_owned(),
            provider_tag: "Antigravity (app)".to_owned(),
            raw_model: "gemini-4-neon-high".to_owned(),
            is_subagent: false,
            subagent_type: String::new(),
            fresh_in: 1000,
            cache_hit: 5000,
            cache_write: 0,
            out_visible: 200,
            out_thought: 50,
            explicit_cost_micro_usd: None,
            timing: RawTurnTiming::default(),
        }];
        db.ingest_records_and_cursors(&mut first, &[], None).expect("ingest first");

        let mut forked = first.clone();
        forked[0].session_id = "conv-fork".to_owned();
        forked[0].raw_model = "gemini-4-neon".to_owned();
        let (ins, upd) = db.ingest_records_and_cursors(&mut forked, &[], None).expect("ingest fork");
        assert_eq!((ins, upd), (0, 0));

        let row = db
            .conn
            .prepare("SELECT e.session_id, m.raw_name FROM usage_events e JOIN dim_models m ON m.model_id = e.model_id WHERE e.event_uid = '1:req:same-id'")
            .unwrap()
            .query_row_opt(&[], |r| (r.column_string(0), r.column_string(1)))
            .unwrap()
            .unwrap();
        assert_eq!(row.0, "conv-orig");
        assert_eq!(row.1, "gemini-4-neon-high");
    }

    #[test]
    fn logs_colorder_migration_places_cache_left_of_ttft() {
        let pricing = PricingEngine::load(None, None);
        let db = PulseDatabase::open(":memory:", None, pricing).expect("open");
        let legacy = r#"{"logs":["time","app","model","hitRate","speed","ttft","totalTime","cost"],"models":["source","model"]}"#;
        db.conn
            .execute(
                "INSERT INTO ui_prefs (key, value_json, updated_ms) VALUES ('colOrder', ?, 1)",
                &[SqlVal::Text(legacy.to_owned())],
            )
            .expect("seed prefs");
        db.conn
            .execute("DELETE FROM sync_meta WHERE key = 'ui_colorder_v'", &[])
            .expect("reset flag");

        ensure_logs_colorder_migration(&db.conn).expect("migrate");

        let updated = db
            .conn
            .prepare("SELECT value_json FROM ui_prefs WHERE key = 'colOrder'")
            .unwrap()
            .query_row_opt(&[], |r| r.column_string(0))
            .unwrap()
            .unwrap();
        let parsed: Value = serde_json::from_str(&updated).unwrap();
        let logs: Vec<&str> = parsed["logs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            logs,
            vec!["time", "app", "model", "speed", "hitRate", "ttft", "totalTime", "cost"]
        );
    }

    #[test]
    fn tps_guard_v3_backfills_valid_tier1_and_v030_cleanup_migrates_stack_and_poisoned_state() {
        let pricing = PricingEngine::load(None, None);
        let db = PulseDatabase::open(":memory:", None, pricing).expect("open");
        db.conn.exec(
            "INSERT INTO dim_models (raw_name, canonical_name, is_priced) VALUES ('gemini-4-neon-high', 'gemini-4-neon-high', 1);
             INSERT INTO usage_events (event_uid, ts_ms, agent_id, session_id, provider_tag, model_id, out_visible, out_thought, duration_ms, ttft_ms, tps_x10, timing_tier)
             VALUES
               ('1:req:good', 1000, 1, 's1', 'app', 1, 106, 0, 10969, 10400, NULL, 1),
               ('1:req:burst', 2000, 1, 's1', 'app', 1, 15096, 0, 77400, 75700, 88800, 1);
             INSERT INTO sync_meta (key, value, updated_ms) VALUES ('last_hook_sync:legacy', '123', 1);
             INSERT INTO model_kinetic_state (agent_id, model_id, sample_count, theta_json, cov_json, updated_ms)
             VALUES (2, 1, 10, '[25000.0,0.1,0.01,15.0]', '[]', 1);
             INSERT INTO ui_prefs (key, value_json, updated_ms) VALUES ('chartMetric', '\"stack\"', 1);
             DELETE FROM sync_meta WHERE key IN ('tps_guard_v', 'v030_cleanup_v');",
        ).unwrap();

        ensure_tps_guard_migration(&db.conn).unwrap();
        ensure_v030_cleanup_migration(&db.conn).unwrap();

        let good_tps = db.conn.prepare("SELECT tps_x10 FROM usage_events WHERE event_uid = '1:req:good'")
            .unwrap().query_row_opt(&[], |r| r.column_opt_i64(0)).unwrap().unwrap();
        let burst_tps = db.conn.prepare("SELECT tps_x10 FROM usage_events WHERE event_uid = '1:req:burst'")
            .unwrap().query_row_opt(&[], |r| r.column_opt_i64(0)).unwrap().unwrap();
        assert_eq!(good_tps, Some(1863));
        assert_eq!(burst_tps, None);
        assert!(db.get_meta("last_hook_sync:legacy").is_none());
        let k_cnt = db.conn.prepare("SELECT COUNT(*) FROM model_kinetic_state").unwrap()
            .query_row_opt(&[], |r| r.column_i64(0)).unwrap().unwrap();
        assert_eq!(k_cnt, 0);
        assert_eq!(db.get_prefs()["chartMetric"], Value::String("tokens".to_owned()));

        // set_prefs allowlist rejects unknown keys while accepting valid ones.
        let mut map = serde_json::Map::new();
        map.insert("chartMetric".to_owned(), serde_json::json!("cache"));
        map.insert("bogusInjectedKey".to_owned(), serde_json::json!("evil"));
        db.set_prefs(&map).unwrap();
        let prefs = db.get_prefs();
        assert_eq!(prefs["chartMetric"], Value::String("cache".to_owned()));
        assert!(!prefs.contains_key("bogusInjectedKey"));
    }

    #[test]
    fn non_destructive_open_preserves_existing_rows_on_older_user_version() {
        let dir = std::env::temp_dir().join(format!("pulse-mig-{}", crate::util::now_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("usage.db");
        {
            let pricing = PricingEngine::load(None, None);
            let db = PulseDatabase::open(db_path.to_str().unwrap(), None, pricing).unwrap();
            db.conn.exec(
                "INSERT INTO dim_models (raw_name, canonical_name, is_priced) VALUES ('m-keep', 'm-keep', 1);
                 INSERT INTO usage_events (event_uid, ts_ms, agent_id, session_id, provider_tag, model_id, cost_micro_usd)
                 VALUES ('1:req:keep', 1000, 1, 's1', 'app', 1, 5000);
                 PRAGMA user_version = 1;",
            ).unwrap();
        }
        let pricing = PricingEngine::load(None, None);
        let db = PulseDatabase::open(db_path.to_str().unwrap(), None, pricing).unwrap();
        let kept = db.conn.prepare("SELECT COUNT(*) FROM usage_events WHERE event_uid = '1:req:keep'")
            .unwrap().query_row_opt(&[], |r| r.column_i64(0)).unwrap().unwrap();
        assert_eq!(kept, 1, "older user_version must not drop usage_events");
        let _ = fs::remove_dir_all(&dir);
    }
}
