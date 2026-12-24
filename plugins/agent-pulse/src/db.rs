//! SQLite v2 store (`PRAGMA user_version = 2`), ingestion pipeline, LRU query cache, and maintenance.

use crate::adapters::now_ms;
use crate::kinetics::{evaluate_turn_timing, median, KineticState};
use crate::pricing::{PricingEngine, ResolvedModelPrice};
use crate::sqlite::{Connection, SqlVal, SqliteError};
use crate::types::{
    agent_id_from_slug, agent_label, agent_slug, AggregateRow, AvailableAgent, DashboardPayload,
    KpiSummary, LogRow, MaintainOptions, MaintainResult, ModelSourceRef, NormalizedUsageRecord,
    QueryParams, SeriesBucket, SourceProbeStatus, StatuslineAgent, StatuslineData, SyncCursor,
    TimeRangePreset,
};
use orbit_agy::time::{format_iso_utc, local_tz_offset_min, parse_iso_epoch};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::path::Path;

const EMBEDDED_SCHEMA_SQL: &str = include_str!("../schema/migrations.sql");
const SCHEMA_VERSION: i64 = 2;
pub const DAY_MS: i64 = 86_400_000;
const MAX_CACHE_ENTRIES: usize = 24;

const COVERING_INDEX_SQL: &str = "
  CREATE INDEX idx_events_ts_cover ON usage_events(
    ts_ms DESC, agent_id, model_id, is_subagent, provider_tag,
    fresh_in, cache_hit, cache_write, out_visible, out_thought,
    cost_micro_usd, explicit_cost, ttft_ms, tps_x10, timing_tier
  )
";

#[derive(Debug, Clone)]
pub struct TimeWindow {
    pub range: TimeRangePreset,
    pub start_ms: i64,
    pub end_ms: i64,
    pub tz_offset_min: i32,
    pub bucket_mode: &'static str,
}

fn local_day_key(ts_ms: i64, tz_offset_min: i32) -> String {
    let shifted_sec = (ts_ms + i64::from(tz_offset_min) * 60_000) as f64 / 1000.0;
    format_iso_utc(shifted_sec)[..10].to_owned()
}

fn local_hour_key(ts_ms: i64, tz_offset_min: i32) -> String {
    let shifted_sec = (ts_ms + i64::from(tz_offset_min) * 60_000) as f64 / 1000.0;
    format_iso_utc(shifted_sec)[11..13].to_owned()
}

pub fn resolve_time_window(params: &QueryParams, now: i64) -> TimeWindow {
    let tz_offset_min = params
        .tz_offset_min
        .map(|m| m.clamp(-720, 840))
        .unwrap_or_else(local_tz_offset_min);
    let tz_ms = i64::from(tz_offset_min) * 60_000;
    let today_key = local_day_key(now, tz_offset_min);
    let start_today = parse_iso_epoch(&format!("{today_key}T00:00:00Z"))
        .map(|s| (s * 1000.0).round() as i64 - tz_ms)
        .unwrap_or(now - (now % DAY_MS));

    if let (Some(start_ms), Some(end_ms)) = (params.start_ms, params.end_ms) {
        let bucket_mode = if (end_ms - start_ms) <= 2 * DAY_MS {
            "hourly"
        } else {
            "daily"
        };
        return TimeWindow {
            range: params.range.unwrap_or(TimeRangePreset::Today),
            start_ms,
            end_ms,
            tz_offset_min,
            bucket_mode,
        };
    }

    let range = params.range.unwrap_or(TimeRangePreset::Today);
    match range {
        TimeRangePreset::Today => TimeWindow {
            range,
            start_ms: start_today,
            end_ms: start_today + DAY_MS - 1,
            tz_offset_min,
            bucket_mode: "hourly",
        },
        TimeRangePreset::Yesterday => TimeWindow {
            range,
            start_ms: start_today - DAY_MS,
            end_ms: start_today - 1,
            tz_offset_min,
            bucket_mode: "hourly",
        },
        TimeRangePreset::SevenDays => TimeWindow {
            range,
            start_ms: start_today - 6 * DAY_MS,
            end_ms: start_today + DAY_MS - 1,
            tz_offset_min,
            bucket_mode: "daily",
        },
        TimeRangePreset::ThirtyDays => TimeWindow {
            range,
            start_ms: start_today - 29 * DAY_MS,
            end_ms: start_today + DAY_MS - 1,
            tz_offset_min,
            bucket_mode: "daily",
        },
        TimeRangePreset::All => TimeWindow {
            range,
            start_ms: 0,
            end_ms: start_today + DAY_MS - 1,
            tz_offset_min,
            bucket_mode: "daily",
        },
    }
}

fn build_where(start_ms: i64, end_ms: i64, params: &QueryParams) -> (String, Vec<SqlVal>) {
    let mut parts = vec!["e.ts_ms >= ?", "e.ts_ms <= ?"];
    let mut args = vec![SqlVal::Int(start_ms), SqlVal::Int(end_ms)];
    if let Some(slug) = params.agent_filter.as_deref() {
        if slug != "all" {
            if let Some(aid) = agent_id_from_slug(slug) {
                parts.push("e.agent_id = ?");
                args.push(SqlVal::Int(aid));
            }
        }
    }
    match params.subagent_filter.as_deref() {
        Some("main") => parts.push("e.is_subagent = 0"),
        Some("subagent") => parts.push("e.is_subagent = 1"),
        _ => {}
    }
    if let Some(model) = params.model_filter.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("m.canonical_name = ?");
        args.push(SqlVal::Text(model.to_owned()));
    }
    (parts.join(" AND "), args)
}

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

struct QueryCache {
    entries: HashMap<String, DashboardPayload>,
    order: VecDeque<String>,
    last_rev: i64,
}

impl QueryCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            last_rev: -1,
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.last_rev = -1;
    }

    fn get(&mut self, key: &str, rev: i64) -> Option<DashboardPayload> {
        if self.last_rev != rev {
            self.clear();
            self.last_rev = rev;
            return None;
        }
        let val = self.entries.get(key)?.clone();
        self.order.retain(|k| k != key);
        self.order.push_back(key.to_owned());
        Some(val)
    }

    fn insert(&mut self, key: String, rev: i64, payload: DashboardPayload) {
        if self.last_rev != rev {
            self.clear();
            self.last_rev = rev;
        }
        self.order.retain(|k| k != &key);
        self.order.push_back(key.clone());
        self.entries.insert(key, payload);
        while self.entries.len() > MAX_CACHE_ENTRIES {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            }
        }
    }
}

struct SrcAcc {
    agent_id: i64,
    req: usize,
    tags: BTreeSet<String>,
}

struct AggAcc {
    label: String,
    agent_id: Option<i64>,
    sources: BTreeMap<i64, SrcAcc>,
    req: usize,
    fi: i64,
    ch: i64,
    cw: i64,
    ov: i64,
    ot: i64,
    cost: i64,
    unp: usize,
    ttft: Vec<i64>,
    tps: Vec<i64>,
    est: usize,
    timed: usize,
}

impl AggAcc {
    fn new(label: String, agent_id: Option<i64>) -> Self {
        Self {
            label,
            agent_id,
            sources: BTreeMap::new(),
            req: 0,
            fi: 0,
            ch: 0,
            cw: 0,
            ov: 0,
            ot: 0,
            cost: 0,
            unp: 0,
            ttft: Vec::new(),
            tps: Vec::new(),
            est: 0,
            timed: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        aid: i64,
        provider_tag: &str,
        fi: i64,
        ch: i64,
        cw: i64,
        ov: i64,
        ot: i64,
        cost: i64,
        is_unp: usize,
        ttft: Option<i64>,
        tps: Option<i64>,
        tier: i64,
    ) {
        self.req += 1;
        self.fi += fi;
        self.ch += ch;
        self.cw += cw;
        self.ov += ov;
        self.ot += ot;
        self.cost += cost;
        self.unp += is_unp;
        let sa = self.sources.entry(aid).or_insert_with(|| SrcAcc {
            agent_id: aid,
            req: 0,
            tags: BTreeSet::new(),
        });
        sa.req += 1;
        if !provider_tag.is_empty() {
            sa.tags.insert(provider_tag.to_owned());
        }
        if let Some(t) = ttft {
            self.ttft.push(t);
        }
        if let Some(p) = tps {
            self.tps.push(p);
        }
        if ttft.is_some() || tps.is_some() {
            self.timed += 1;
            if tier != 1 {
                self.est += 1;
            }
        }
    }
}

fn to_agg_rows(map: HashMap<String, AggAcc>) -> Vec<AggregateRow> {
    let mut out: Vec<AggregateRow> = map
        .into_iter()
        .map(|(key, mut a)| {
            let in_tot = a.fi + a.ch + a.cw;
            let mut srcs: Vec<ModelSourceRef> = a
                .sources
                .into_values()
                .map(|s| ModelSourceRef {
                    agent_id: s.agent_id,
                    slug: agent_slug(s.agent_id).to_owned(),
                    label: agent_label(s.agent_id).to_owned(),
                    req_count: s.req,
                    provider_tags: s.tags.into_iter().collect(),
                })
                .collect();
            srcs.sort_by(|x, y| y.req_count.cmp(&x.req_count).then(x.agent_id.cmp(&y.agent_id)));
            AggregateRow {
                key,
                label: a.label,
                agent_id: a.agent_id,
                sources: srcs,
                req_count: a.req,
                fresh_in: a.fi,
                cache_hit: a.ch,
                cache_write: a.cw,
                out_visible: a.ov,
                out_thought: a.ot,
                tokens_processed: in_tot + a.ov + a.ot,
                cache_hit_rate_pct: if in_tot > 0 {
                    (a.ch as f64 / in_tot as f64) * 100.0
                } else {
                    0.0
                },
                cost_micro_usd: a.cost,
                unpriced_count: a.unp,
                median_ttft_ms: median(&mut a.ttft),
                median_tps_x10: median(&mut a.tps),
                estimated_share_pct: if a.timed > 0 {
                    (a.est as f64 / a.timed as f64) * 100.0
                } else {
                    0.0
                },
            }
        })
        .collect();
    out.sort_by(|x, y| {
        y.cost_micro_usd
            .cmp(&x.cost_micro_usd)
            .then(y.tokens_processed.cmp(&x.tokens_processed))
    });
    out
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

    fn invalidate_read_caches(&mut self) {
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

    fn bump_data_rev(&self) -> Result<(), SqliteError> {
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

    fn get_distinct_models(&mut self, rev: i64) -> Vec<String> {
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

    fn get_or_create_model(&mut self, raw_name: &str) -> Result<(i64, ResolvedModelPrice), SqliteError> {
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

    fn load_kinetic(&mut self, agent_id: i64, model_id: i64) -> KineticState {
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

    pub fn ingest_records(&mut self, records: &mut [NormalizedUsageRecord]) -> Result<(usize, usize), SqliteError> {
        if records.is_empty() {
            return Ok((0, 0));
        }
        records.sort_by_key(|r| r.ts_ms);

        let mut inserted = 0usize;
        let mut updated = 0usize;
        let mut dirty_kinetics: BTreeSet<(i64, i64)> = BTreeSet::new();

        for chunk in records.chunks(300) {
            self.conn.exec("BEGIN IMMEDIATE")?;
            let res: Result<(), SqliteError> = (|| {
                for rec in chunk {
                    let (model_id, price) = self.get_or_create_model(&rec.raw_model)?;
                    let fi = rec.fresh_in.max(0);
                    let ch = rec.cache_hit.max(0);
                    let cw = rec.cache_write.max(0);
                    let ov = rec.out_visible.max(0);
                    let ot = rec.out_thought.max(0);
                    let is_sub = i64::from(rec.is_subagent);
                    let cost = self.pricing.compute_cost_micro_usd(
                        &price,
                        fi,
                        ch,
                        cw,
                        ov,
                        ot,
                        rec.explicit_cost_micro_usd,
                    );

                    let prev = self
                        .conn
                        .prepare(
                            "SELECT model_id, is_subagent, fresh_in, cache_hit, cache_write, out_visible, out_thought, cost_micro_usd \
                             FROM usage_events WHERE event_uid = ?",
                        )?
                        .query_row_opt(&[SqlVal::Text(rec.event_uid.clone())], |r| {
                            (
                                r.column_i64(0),
                                r.column_i64(1),
                                r.column_i64(2),
                                r.column_i64(3),
                                r.column_i64(4),
                                r.column_i64(5),
                                r.column_i64(6),
                                r.column_i64(7),
                            )
                        })?;

                    if let Some(p) = prev {
                        if p == (model_id, is_sub, fi, ch, cw, ov, ot, cost) {
                            continue;
                        }
                    }

                    let mut k_state = self.load_kinetic(rec.agent_id, model_id);
                    let (timing, upd_state) =
                        evaluate_turn_timing(&rec.timing, fi, ch + cw, ov + ot, &mut k_state);
                    if upd_state {
                        self.kinetic_cache.insert((rec.agent_id, model_id), k_state);
                        dirty_kinetics.insert((rec.agent_id, model_id));
                    }

                    self.conn.execute(
                        "INSERT INTO usage_events (
                           event_uid, ts_ms, agent_id, session_id, provider_tag, model_id,
                           is_subagent, subagent_type, fresh_in, cache_hit, cache_write, out_visible, out_thought,
                           cost_micro_usd, explicit_cost, duration_ms, ttft_ms, tps_x10, timing_tier
                         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                         ON CONFLICT(event_uid) DO UPDATE SET
                           ts_ms = excluded.ts_ms, agent_id = excluded.agent_id, session_id = excluded.session_id,
                           provider_tag = excluded.provider_tag, model_id = excluded.model_id,
                           is_subagent = excluded.is_subagent, subagent_type = excluded.subagent_type,
                           fresh_in = excluded.fresh_in, cache_hit = excluded.cache_hit, cache_write = excluded.cache_write,
                           out_visible = excluded.out_visible, out_thought = excluded.out_thought,
                           cost_micro_usd = excluded.cost_micro_usd, explicit_cost = excluded.explicit_cost,
                           duration_ms = excluded.duration_ms, ttft_ms = excluded.ttft_ms,
                           tps_x10 = excluded.tps_x10, timing_tier = excluded.timing_tier",
                        &[
                            SqlVal::Text(rec.event_uid.clone()),
                            SqlVal::Int(rec.ts_ms),
                            SqlVal::Int(rec.agent_id),
                            SqlVal::Text(rec.session_id.clone()),
                            SqlVal::Text(rec.provider_tag.clone()),
                            SqlVal::Int(model_id),
                            SqlVal::Int(is_sub),
                            SqlVal::Text(rec.subagent_type.clone()),
                            SqlVal::Int(fi),
                            SqlVal::Int(ch),
                            SqlVal::Int(cw),
                            SqlVal::Int(ov),
                            SqlVal::Int(ot),
                            SqlVal::Int(cost),
                            rec.explicit_cost_micro_usd.map(SqlVal::Int).unwrap_or(SqlVal::Null),
                            timing.duration_ms.map(SqlVal::Int).unwrap_or(SqlVal::Null),
                            timing.ttft_ms.map(SqlVal::Int).unwrap_or(SqlVal::Null),
                            timing.tps_x10.map(SqlVal::Int).unwrap_or(SqlVal::Null),
                            SqlVal::Int(i64::from(timing.timing_tier)),
                        ],
                    )?;
                    if prev.is_some() {
                        updated += 1;
                    } else {
                        inserted += 1;
                    }
                }

                let ts = now_ms();
                for (aid, mid) in std::mem::take(&mut dirty_kinetics) {
                    if let Some(st) = self.kinetic_cache.get(&(aid, mid)) {
                        let tj = serde_json::to_string(&st.theta).unwrap_or_else(|_| "[]".to_owned());
                        let cj = serde_json::to_string(&st.cov).unwrap_or_else(|_| "[]".to_owned());
                        self.conn.execute(
                            "INSERT INTO model_kinetic_state (agent_id, model_id, sample_count, theta_json, cov_json, updated_ms)
                             VALUES (?, ?, ?, ?, ?, ?)
                             ON CONFLICT(agent_id, model_id) DO UPDATE SET
                               sample_count = excluded.sample_count, theta_json = excluded.theta_json,
                               cov_json = excluded.cov_json, updated_ms = excluded.updated_ms",
                            &[
                                SqlVal::Int(aid),
                                SqlVal::Int(mid),
                                SqlVal::Int(st.sample_count),
                                SqlVal::Text(tj),
                                SqlVal::Text(cj),
                                SqlVal::Int(ts),
                            ],
                        )?;
                    }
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

        if inserted > 0 || updated > 0 {
            self.bump_data_rev()?;
            self.invalidate_read_caches();
        }
        Ok((inserted, updated))
    }

    pub fn reload_pricing(&mut self, next: PricingEngine) -> Result<bool, SqliteError> {
        self.pricing = next;
        self.model_cache.clear();
        self.invalidate_read_caches();
        self.ensure_pricing_version()
    }

    pub fn ensure_pricing_version(&mut self) -> Result<bool, SqliteError> {
        if self.get_meta("pricing_version").as_deref() == Some(self.pricing.version.as_str()) {
            return Ok(false);
        }
        self.reprice_all()?;
        self.invalidate_read_caches();
        Ok(true)
    }

    fn reprice_all(&mut self) -> Result<(), SqliteError> {
        self.model_cache.clear();
        let models = self
            .conn
            .prepare("SELECT model_id, raw_name FROM dim_models")?
            .query_map(&[], |r| (r.column_i64(0), r.column_string(1)))?;
        let mut price_by_id: HashMap<i64, ResolvedModelPrice> = HashMap::new();

        self.conn.exec("BEGIN IMMEDIATE")?;
        let res: Result<(), SqliteError> = (|| {
            for (mid, raw_name) in models {
                let p = self.pricing.resolve(&raw_name);
                self.conn.execute(
                    "UPDATE dim_models SET canonical_name = ?, is_priced = ? WHERE model_id = ?",
                    &[
                        SqlVal::Text(p.canonical_name.clone()),
                        SqlVal::Int(i64::from(p.is_priced)),
                        SqlVal::Int(mid),
                    ],
                )?;
                price_by_id.insert(mid, p);
            }

            let events = self
                .conn
                .prepare(
                    "SELECT event_uid, model_id, fresh_in, cache_hit, cache_write, out_visible, out_thought, explicit_cost \
                     FROM usage_events",
                )?
                .query_map(&[], |r| {
                    (
                        r.column_string(0),
                        r.column_i64(1),
                        r.column_i64(2),
                        r.column_i64(3),
                        r.column_i64(4),
                        r.column_i64(5),
                        r.column_i64(6),
                        r.column_opt_i64(7),
                    )
                })?;

            for (uid, mid, fi, ch, cw, ov, ot, exp) in events {
                if let Some(p) = price_by_id.get(&mid) {
                    let cost = self.pricing.compute_cost_micro_usd(p, fi, ch, cw, ov, ot, exp);
                    self.conn.execute(
                        "UPDATE usage_events SET cost_micro_usd = ? WHERE event_uid = ?",
                        &[SqlVal::Int(cost), SqlVal::Text(uid)],
                    )?;
                }
            }
            self.conn.exec(
                "DELETE FROM dim_models WHERE NOT EXISTS (SELECT 1 FROM usage_events e WHERE e.model_id = dim_models.model_id)",
            )?;
            let ts = now_ms();
            self.set_meta("pricing_version", &self.pricing.version, ts)?;
            self.bump_data_rev()?;
            Ok(())
        })();
        if res.is_ok() {
            self.conn.exec("COMMIT")
        } else {
            let _ = self.conn.exec("ROLLBACK");
            res
        }
    }

    pub fn query_today_statusline(&self, tz_offset_min: Option<i32>) -> StatuslineData {
        let win = resolve_time_window(
            &QueryParams {
                range: Some(TimeRangePreset::Today),
                tz_offset_min,
                ..Default::default()
            },
            now_ms(),
        );
        let rows = self
            .conn
            .prepare(
                "SELECT agent_id, COUNT(*), COALESCE(SUM(fresh_in),0), COALESCE(SUM(cache_hit),0), \
                        COALESCE(SUM(cache_write),0), COALESCE(SUM(cost_micro_usd),0) \
                 FROM usage_events \
                 WHERE ts_ms >= ? AND ts_ms <= ? \
                 GROUP BY agent_id \
                 ORDER BY 6 DESC, 2 DESC",
            )
            .and_then(|mut st| {
                st.query_map(&[SqlVal::Int(win.start_ms), SqlVal::Int(win.end_ms)], |r| {
                    (
                        r.column_i64(0),
                        r.column_i64(1).max(0) as usize,
                        r.column_i64(2),
                        r.column_i64(3),
                        r.column_i64(4),
                        r.column_i64(5),
                    )
                })
            })
            .unwrap_or_default();

        let mut cost_micro_usd = 0i64;
        let mut req_count = 0usize;
        let mut fi = 0i64;
        let mut ch = 0i64;
        let mut cw = 0i64;
        let mut by_agent = Vec::new();
        for (aid, reqs, rfi, rch, rcw, rcost) in rows {
            cost_micro_usd += rcost;
            req_count += reqs;
            fi += rfi;
            ch += rch;
            cw += rcw;
            by_agent.push(StatuslineAgent {
                agent_id: aid,
                slug: agent_slug(aid).to_owned(),
                label: agent_label(aid).to_owned(),
                cost_micro_usd: rcost,
                req_count: reqs,
            });
        }
        let denom = fi + ch + cw;
        StatuslineData {
            cost_micro_usd,
            req_count,
            cache_hit_rate_pct: if denom > 0 {
                (ch as f64 / denom as f64) * 100.0
            } else {
                0.0
            },
            by_agent,
        }
    }

    pub fn query_dashboard(
        &mut self,
        params: &QueryParams,
        sources: Vec<SourceProbeStatus>,
    ) -> Result<DashboardPayload, SqliteError> {
        let data_rev = self.get_data_rev();
        let last_sync_ms = self.get_meta("last_sync_ms").and_then(|s| s.parse::<i64>().ok());
        let pricing_version = self.pricing.version.clone();
        let prefs = self.get_prefs();

        let win = resolve_time_window(params, now_ms());
        let tab = params.tab.as_deref().unwrap_or("logs").to_owned();
        let page = params.page.unwrap_or(1).max(1);
        let page_size = params.page_size.unwrap_or(30).clamp(1, 200);
        let split_models = params.split_models_by_source.unwrap_or(false);
        let cache_key = format!(
            "{data_rev}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{page}|{page_size}|{:?}|{:?}",
            win.range.as_str(),
            win.start_ms,
            win.end_ms,
            win.tz_offset_min,
            params.agent_filter.as_deref().unwrap_or("all"),
            params.subagent_filter.as_deref().unwrap_or("all"),
            params.model_filter.as_deref().unwrap_or("").trim(),
            split_models,
            tab,
            params.log_start_ms,
            params.log_end_ms
        );

        if let Some(mut hit) = self.query_cache.get(&cache_key, data_rev) {
            hit.sources = sources;
            hit.last_sync_ms = last_sync_ms;
            hit.pricing_version = pricing_version;
            hit.prefs = prefs;
            return Ok(hit);
        }

        let (where_sql, where_args) = build_where(win.start_ms, win.end_ms, params);
        let rows = self
            .conn
            .prepare(&format!(
                "SELECT e.agent_id, e.provider_tag, m.canonical_name, m.is_priced, e.ts_ms,
                        e.fresh_in, e.cache_hit, e.cache_write, e.out_visible, e.out_thought,
                        e.cost_micro_usd, e.explicit_cost, e.ttft_ms, e.tps_x10, e.timing_tier
                 FROM usage_events e
                 JOIN dim_models m ON m.model_id = e.model_id
                 WHERE {where_sql}"
            ))?
            .query_map(&where_args, |r| {
                (
                    r.column_i64(0),
                    r.column_string(1),
                    r.column_string(2),
                    r.column_i64(3),
                    r.column_i64(4),
                    r.column_i64(5),
                    r.column_i64(6),
                    r.column_i64(7),
                    r.column_i64(8),
                    r.column_i64(9),
                    r.column_i64(10),
                    r.column_opt_i64(11),
                    r.column_opt_i64(12),
                    r.column_opt_i64(13),
                    r.column_i64(14),
                )
            })?;

        let mut bucket_map: BTreeMap<String, SeriesBucket> = BTreeMap::new();
        if win.bucket_mode == "hourly" {
            for h in 0..24 {
                let key = format!("{h:02}");
                bucket_map.insert(
                    key.clone(),
                    SeriesBucket {
                        label: format!("{key}:00"),
                        bucket_key: key,
                        fresh_in: 0,
                        cache_hit: 0,
                        cache_write: 0,
                        out_total: 0,
                        cost_micro_usd: 0,
                        req_count: 0,
                    },
                );
            }
        } else if win.range != TimeRangePreset::All {
            let mut t = win.start_ms;
            while t <= win.end_ms {
                let key = local_day_key(t, win.tz_offset_min);
                bucket_map.entry(key.clone()).or_insert_with(|| SeriesBucket {
                    label: key[5..].to_owned(),
                    bucket_key: key,
                    fresh_in: 0,
                    cache_hit: 0,
                    cache_write: 0,
                    out_total: 0,
                    cost_micro_usd: 0,
                    req_count: 0,
                });
                t += DAY_MS;
            }
        }

        let mut prov_acc: HashMap<String, AggAcc> = HashMap::new();
        let mut mod_acc: HashMap<String, AggAcc> = HashMap::new();
        let mut all_ttft = Vec::new();
        let mut all_tps = Vec::new();
        let (mut fi, mut ch, mut cw, mut ov, mut ot, mut total_cost) = (0i64, 0i64, 0i64, 0i64, 0i64, 0i64);
        let mut unpriced_reqs = 0usize;
        let row_count = rows.len();

        for (aid, ptag, cname, is_priced, ts_ms, rfi, rch, rcw, rov, rot, rcost, exp, ttft, tps, tier) in rows {
            let is_unp = usize::from(exp.is_none() && is_priced == 0);
            fi += rfi;
            ch += rch;
            cw += rcw;
            ov += rov;
            ot += rot;
            total_cost += rcost;
            unpriced_reqs += is_unp;

            let b_key = if win.bucket_mode == "hourly" {
                local_hour_key(ts_ms, win.tz_offset_min)
            } else {
                local_day_key(ts_ms, win.tz_offset_min)
            };
            let b_label = if win.bucket_mode == "hourly" {
                format!("{b_key}:00")
            } else {
                b_key[5..].to_owned()
            };
            let b = bucket_map.entry(b_key.clone()).or_insert_with(|| SeriesBucket {
                bucket_key: b_key,
                label: b_label,
                fresh_in: 0,
                cache_hit: 0,
                cache_write: 0,
                out_total: 0,
                cost_micro_usd: 0,
                req_count: 0,
            });
            b.fresh_in += rfi;
            b.cache_hit += rch;
            b.cache_write += rcw;
            b.out_total += rov + rot;
            b.cost_micro_usd += rcost;
            b.req_count += 1;

            let slug = agent_slug(aid);
            prov_acc
                .entry(slug.to_owned())
                .or_insert_with(|| AggAcc::new(agent_label(aid).to_owned(), Some(aid)))
                .push(aid, &ptag, rfi, rch, rcw, rov, rot, rcost, is_unp, ttft, tps, tier);

            let mod_key = if split_models {
                format!("{aid}:{cname}")
            } else {
                cname.clone()
            };
            mod_acc
                .entry(mod_key)
                .or_insert_with(|| AggAcc::new(cname, split_models.then_some(aid)))
                .push(aid, &ptag, rfi, rch, rcw, rov, rot, rcost, is_unp, ttft, tps, tier);

            if let Some(t) = ttft {
                all_ttft.push(t);
            }
            if let Some(p) = tps {
                all_tps.push(p);
            }
        }

        let providers = to_agg_rows(prov_acc);
        let models = to_agg_rows(mod_acc);
        let input_total = fi + ch + cw;
        let out_total = ov + ot;
        let kpi = KpiSummary {
            total_cost_micro_usd: total_cost,
            total_requests: row_count,
            fresh_in: fi,
            cache_hit: ch,
            cache_write: cw,
            out_visible: ov,
            out_thought: ot,
            out_total,
            tokens_processed: input_total + out_total,
            cache_hit_rate_pct: if input_total > 0 {
                (ch as f64 / input_total as f64) * 100.0
            } else {
                0.0
            },
            unpriced_requests: unpriced_reqs,
            median_ttft_ms: median(&mut all_ttft),
            median_tps_x10: median(&mut all_tps),
        };

        let counts = self.get_event_counts_by_agent(data_rev);
        let mut available_agents: Vec<AvailableAgent> = counts
            .into_iter()
            .filter(|(_, c)| *c > 0)
            .map(|(aid, req_count)| AvailableAgent {
                agent_id: aid,
                slug: agent_slug(aid).to_owned(),
                label: agent_label(aid).to_owned(),
                req_count,
            })
            .collect();
        available_agents.sort_by_key(|a| a.agent_id);
        let available_models = self.get_distinct_models(data_rev);

        let mut total_rows = match tab.as_str() {
            "providers" => providers.len(),
            "models" => models.len(),
            _ => row_count,
        };
        let mut logs = Vec::new();
        if tab == "logs" {
            let has_slice = params.log_start_ms.is_some() && params.log_end_ms.is_some();
            let (log_sql, mut log_args) = if has_slice {
                build_where(
                    win.start_ms.max(params.log_start_ms.unwrap()),
                    win.end_ms.min(params.log_end_ms.unwrap()),
                    params,
                )
            } else {
                (where_sql, where_args)
            };
            if has_slice {
                total_rows = self
                    .conn
                    .prepare(&format!(
                        "SELECT COUNT(*) FROM usage_events e JOIN dim_models m ON m.model_id = e.model_id WHERE {log_sql}"
                    ))?
                    .query_row_opt(&log_args, |r| r.column_i64(0))?
                    .unwrap_or(0)
                    .max(0) as usize;
            }
            log_args.push(SqlVal::Int(page_size));
            log_args.push(SqlVal::Int((page - 1) * page_size));
            logs = self
                .conn
                .prepare(&format!(
                    "SELECT e.event_uid, e.ts_ms, e.agent_id, e.provider_tag,
                            m.raw_name, m.canonical_name, m.is_priced,
                            e.is_subagent, e.subagent_type,
                            e.fresh_in, e.cache_hit, e.cache_write, e.out_visible, e.out_thought,
                            e.cost_micro_usd, e.explicit_cost, e.duration_ms, e.ttft_ms, e.tps_x10, e.timing_tier
                     FROM usage_events e
                     JOIN dim_models m ON m.model_id = e.model_id
                     WHERE {log_sql}
                     ORDER BY e.ts_ms DESC
                     LIMIT ? OFFSET ?"
                ))?
                .query_map(&log_args, |r| {
                    let aid = r.column_i64(2);
                    let exp = r.column_opt_i64(15);
                    let is_priced = exp.is_some() || r.column_i64(6) == 1;
                    let cost_source = if exp.is_some() {
                        "explicit"
                    } else if is_priced {
                        "catalog"
                    } else {
                        "unpriced"
                    };
                    LogRow {
                        event_uid: r.column_string(0),
                        ts_ms: r.column_i64(1),
                        agent_id: aid,
                        agent_slug: agent_slug(aid).to_owned(),
                        agent_label: agent_label(aid).to_owned(),
                        provider_tag: r.column_string(3),
                        raw_model: r.column_string(4),
                        canonical_model: r.column_string(5),
                        is_priced,
                        is_subagent: r.column_i64(7) == 1,
                        subagent_type: r.column_string(8),
                        fresh_in: r.column_i64(9),
                        cache_hit: r.column_i64(10),
                        cache_write: r.column_i64(11),
                        out_visible: r.column_i64(12),
                        out_thought: r.column_i64(13),
                        cost_micro_usd: r.column_i64(14),
                        cost_source: cost_source.to_owned(),
                        duration_ms: r.column_opt_i64(16),
                        ttft_ms: r.column_opt_i64(17),
                        tps_x10: r.column_opt_i64(18),
                        timing_tier: r.column_i64(19).clamp(1, 3) as u8,
                    }
                })?;
        }

        let payload = DashboardPayload {
            generated_ms: now_ms(),
            range: win.range,
            start_ms: win.start_ms,
            end_ms: win.end_ms,
            tz_offset_min: win.tz_offset_min,
            bucket_mode: win.bucket_mode.to_owned(),
            split_models_by_source: split_models,
            kpi,
            series: bucket_map.into_values().collect(),
            available_agents,
            available_models,
            tab,
            page,
            page_size,
            total_rows,
            logs,
            providers,
            models,
            sources,
            last_sync_ms,
            data_rev,
            pricing_version,
            pricing_update: None,
            prefs,
        };
        self.query_cache.insert(cache_key, data_rev, payload.clone());
        Ok(payload)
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
