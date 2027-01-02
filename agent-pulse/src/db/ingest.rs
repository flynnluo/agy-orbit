//! Transactional usage event ingestion and pricing recalculation.

use super::*;
use crate::kinetics::evaluate_turn_timing;
use crate::types::NormalizedUsageRecord;
use std::collections::BTreeSet;

fn is_more_specific_model(existing: &str, incoming: &str) -> bool {
    if incoming.is_empty() || incoming == "unknown" {
        return !existing.is_empty() && existing != "unknown";
    }
    existing.len() > incoming.len()
        && existing.starts_with(incoming)
        && existing.as_bytes().get(incoming.len()) == Some(&b'-')
}

impl PulseDatabase {
    pub fn ingest_records_and_cursors(
        &mut self,
        records: &mut [NormalizedUsageRecord],
        cursors: &[SyncCursor],
        last_sync_ms: Option<i64>,
    ) -> Result<(usize, usize), SqliteError> {
        if records.is_empty() && cursors.is_empty() && last_sync_ms.is_none() {
            return Ok((0, 0));
        }
        records.sort_by_key(|r| r.ts_ms);

        // Pre-resolve models and kinetics before preparing reusable statements with disjoint borrows.
        for rec in records.iter() {
            let (mid, _) = self.get_or_create_model(&rec.raw_model)?;
            let _ = self.load_kinetic(rec.agent_id, mid);
        }

        let mut inserted = 0usize;
        let mut updated = 0usize;
        let mut dirty_kinetics: BTreeSet<(i64, i64)> = BTreeSet::new();

        const PREV_SQL: &str =
            "SELECT e.model_id, e.is_subagent, e.fresh_in, e.cache_hit, e.cache_write, e.out_visible, e.out_thought, \
                    e.cost_micro_usd, e.ts_ms, e.provider_tag, e.subagent_type, e.explicit_cost, \
                    m.raw_name, e.session_id \
             FROM usage_events e \
             JOIN dim_models m ON m.model_id = e.model_id \
             WHERE e.event_uid = ?";
        const UPSERT_SQL: &str =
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
               tps_x10 = excluded.tps_x10, timing_tier = excluded.timing_tier";
        const KINETIC_SQL: &str =
            "INSERT INTO model_kinetic_state (agent_id, model_id, sample_count, theta_json, cov_json, updated_ms)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(agent_id, model_id) DO UPDATE SET
               sample_count = excluded.sample_count, theta_json = excluded.theta_json,
               cov_json = excluded.cov_json, updated_ms = excluded.updated_ms";
        const CURSOR_SQL: &str =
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
               aux_size = excluded.aux_size, updated_ms = excluded.updated_ms";
        const META_SQL: &str =
            "INSERT INTO sync_meta (key, value, updated_ms) VALUES (?, ?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_ms = excluded.updated_ms";
        const REV_SQL: &str =
            "INSERT INTO sync_meta (key, value, updated_ms) VALUES ('data_rev', '1', ?)
             ON CONFLICT(key) DO UPDATE SET
               value = CAST(CAST(sync_meta.value AS INTEGER) + 1 AS TEXT),
               updated_ms = excluded.updated_ms";

        let conn = &self.conn;
        let pricing = &self.pricing;
        let model_cache = &self.model_cache;
        let kinetic_cache = &mut self.kinetic_cache;

        let mut prev_stmt = conn.prepare(PREV_SQL)?;
        let mut upsert_stmt = conn.prepare(UPSERT_SQL)?;
        let mut kinetic_stmt = conn.prepare(KINETIC_SQL)?;
        let mut cursor_stmt = conn.prepare(CURSOR_SQL)?;
        let mut meta_stmt = conn.prepare(META_SQL)?;
        let mut rev_stmt = conn.prepare(REV_SQL)?;

        // Single WAL transaction avoids partial commits with unsynced cursors/revs.
        conn.exec("BEGIN IMMEDIATE")?;
        let res: Result<(), SqliteError> = (|| {
            for rec in records.iter() {
                let model_key = if rec.raw_model.is_empty() {
                    "unknown"
                } else {
                    rec.raw_model.as_str()
                };
                let Some((model_id, price)) = model_cache.get(model_key) else {
                    continue;
                };
                let model_id = *model_id;
                let fi = rec.fresh_in.max(0);
                let ch = rec.cache_hit.max(0);
                let cw = rec.cache_write.max(0);
                let ov = rec.out_visible.max(0);
                let ot = rec.out_thought.max(0);
                let is_sub = i64::from(rec.is_subagent);
                let cost = pricing.compute_cost_micro_usd(
                    price,
                    fi,
                    ch,
                    cw,
                    ov,
                    ot,
                    rec.explicit_cost_micro_usd,
                );

                let prev = prev_stmt.query_row_opt(&[SqlVal::Text(rec.event_uid.clone())], |r| {
                    (
                        r.column_i64(0),
                        r.column_i64(1),
                        r.column_i64(2),
                        r.column_i64(3),
                        r.column_i64(4),
                        r.column_i64(5),
                        r.column_i64(6),
                        r.column_i64(7),
                        r.column_i64(8),
                        r.column_string(9),
                        r.column_string(10),
                        r.column_opt_i64(11),
                        r.column_string(12),
                        r.column_string(13),
                    )
                })?;

                let mut eff_model_id = model_id;
                let mut eff_cost = cost;
                let mut eff_session_id = rec.session_id.as_str();
                let mut eff_is_sub = is_sub;
                let mut eff_sub_type = rec.subagent_type.as_str();

                let is_update = prev.is_some();
                if let Some(ref p) = prev {
                    // Never let a forked conversation DB (missing transcript.jsonl effort suffix)
                    // downgrade an effort-suffixed model name (e.g. gemini-4-neon-high -> gemini-4-neon).
                    let preserve_model =
                        p.0 != model_id && is_more_specific_model(&p.12, model_key);
                    if preserve_model {
                        eff_model_id = p.0;
                        eff_session_id = p.13.as_str();
                        if p.2 == fi && p.3 == ch && p.4 == cw && p.5 == ov && p.6 == ot && p.11 == rec.explicit_cost_micro_usd {
                            eff_cost = p.7;
                        }
                        if p.1 != 0 && is_sub == 0 {
                            eff_is_sub = p.1;
                            eff_sub_type = p.10.as_str();
                        }
                    }
                    if p.0 == eff_model_id
                        && p.1 == eff_is_sub
                        && p.2 == fi
                        && p.3 == ch
                        && p.4 == cw
                        && p.5 == ov
                        && p.6 == ot
                        && p.7 == eff_cost
                        && p.8 == rec.ts_ms
                        && p.9 == rec.provider_tag
                        && p.10 == eff_sub_type
                        && p.11 == rec.explicit_cost_micro_usd
                    {
                        continue;
                    }
                }

                let mut k_state = kinetic_cache
                    .get(&(rec.agent_id, eff_model_id))
                    .cloned()
                    .unwrap_or_default();
                let (timing, upd_state) =
                    evaluate_turn_timing(&rec.timing, fi, ch + cw, ov + ot, &mut k_state);
                // Only fold new turns into online Huber-RLS so mid-stream updates don't double-count.
                if upd_state && !is_update {
                    kinetic_cache.insert((rec.agent_id, eff_model_id), k_state);
                    dirty_kinetics.insert((rec.agent_id, eff_model_id));
                }

                upsert_stmt.bind_all(&[
                    SqlVal::Text(rec.event_uid.clone()),
                    SqlVal::Int(rec.ts_ms),
                    SqlVal::Int(rec.agent_id),
                    SqlVal::Text(eff_session_id.to_owned()),
                    SqlVal::Text(rec.provider_tag.clone()),
                    SqlVal::Int(eff_model_id),
                    SqlVal::Int(eff_is_sub),
                    SqlVal::Text(eff_sub_type.to_owned()),
                    SqlVal::Int(fi),
                    SqlVal::Int(ch),
                    SqlVal::Int(cw),
                    SqlVal::Int(ov),
                    SqlVal::Int(ot),
                    SqlVal::Int(eff_cost),
                    rec.explicit_cost_micro_usd.map(SqlVal::Int).unwrap_or(SqlVal::Null),
                    timing.duration_ms.map(SqlVal::Int).unwrap_or(SqlVal::Null),
                    timing.ttft_ms.map(SqlVal::Int).unwrap_or(SqlVal::Null),
                    timing.tps_x10.map(SqlVal::Int).unwrap_or(SqlVal::Null),
                    SqlVal::Int(i64::from(timing.timing_tier)),
                ])?;
                let _ = upsert_stmt.step()?;

                if is_update {
                    updated += 1;
                } else {
                    inserted += 1;
                }
            }

            let ts = now_ms();
            for (aid, mid) in std::mem::take(&mut dirty_kinetics) {
                if let Some(st) = kinetic_cache.get(&(aid, mid)) {
                    let tj = serde_json::to_string(&st.theta).unwrap_or_else(|_| "[]".to_owned());
                    let cj = serde_json::to_string(&st.cov).unwrap_or_else(|_| "[]".to_owned());
                    kinetic_stmt.bind_all(&[
                        SqlVal::Int(aid),
                        SqlVal::Int(mid),
                        SqlVal::Int(st.sample_count),
                        SqlVal::Text(tj),
                        SqlVal::Text(cj),
                        SqlVal::Int(ts),
                    ])?;
                    let _ = kinetic_stmt.step()?;
                }
            }

            for c in cursors {
                cursor_stmt.bind_all(&[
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
                    SqlVal::Int(if c.updated_ms > 0 { c.updated_ms } else { ts }),
                ])?;
                let _ = cursor_stmt.step()?;
            }
            if inserted > 0 || updated > 0 {
                rev_stmt.bind_all(&[SqlVal::Int(ts)])?;
                let _ = rev_stmt.step()?;
            }
            if let Some(sync_ms) = last_sync_ms {
                meta_stmt.bind_all(&[
                    SqlVal::Text("last_sync_ms".to_owned()),
                    SqlVal::Text(sync_ms.to_string()),
                    SqlVal::Int(sync_ms),
                ])?;
                let _ = meta_stmt.step()?;
            }
            Ok(())
        })();
        if res.is_ok() {
            conn.exec("COMMIT")?;
        } else {
            let _ = conn.exec("ROLLBACK");
            return Err(res.unwrap_err());
        }

        drop(prev_stmt);
        drop(upsert_stmt);
        drop(kinetic_stmt);
        drop(cursor_stmt);
        drop(meta_stmt);
        drop(rev_stmt);

        if inserted > 0 || updated > 0 {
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
        let same_ver =
            self.get_meta("pricing_version").as_deref() == Some(self.pricing.version.as_str());
        let same_hash =
            self.get_meta("pricing_hash").as_deref() == Some(self.pricing.content_hash.as_str());
        if same_ver && same_hash {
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
            let mut upd_model = self
                .conn
                .prepare("UPDATE dim_models SET canonical_name = ?, is_priced = ? WHERE model_id = ?")?;
            for (mid, raw_name) in models {
                let p = self.pricing.resolve(&raw_name);
                upd_model.bind_all(&[
                    SqlVal::Text(p.canonical_name.clone()),
                    SqlVal::Int(i64::from(p.is_priced)),
                    SqlVal::Int(mid),
                ])?;
                let _ = upd_model.step()?;
                price_by_id.insert(mid, p);
            }
            drop(upd_model);

            let mut sel_stmt = self.conn.prepare(
                "SELECT event_uid, model_id, fresh_in, cache_hit, cache_write, out_visible, out_thought, \
                        explicit_cost, cost_micro_usd \
                 FROM usage_events",
            )?;
            let mut upd_stmt = self
                .conn
                .prepare("UPDATE usage_events SET cost_micro_usd = ? WHERE event_uid = ?")?;
            sel_stmt.bind_all(&[])?;
            let mut pending: Vec<(String, i64)> = Vec::new();
            while sel_stmt.step()? {
                let mid = sel_stmt.column_i64(1);
                if let Some(p) = price_by_id.get(&mid) {
                    let fi = sel_stmt.column_i64(2);
                    let ch = sel_stmt.column_i64(3);
                    let cw = sel_stmt.column_i64(4);
                    let ov = sel_stmt.column_i64(5);
                    let ot = sel_stmt.column_i64(6);
                    let exp = sel_stmt.column_opt_i64(7);
                    let old_cost = sel_stmt.column_i64(8);
                    let cost = self.pricing.compute_cost_micro_usd(p, fi, ch, cw, ov, ot, exp);
                    if cost != old_cost {
                        pending.push((sel_stmt.column_string(0), cost));
                    }
                }
            }
            drop(sel_stmt);
            for (uid, cost) in pending {
                upd_stmt.bind_all(&[SqlVal::Int(cost), SqlVal::Text(uid)])?;
                let _ = upd_stmt.step()?;
            }
            drop(upd_stmt);
            self.conn.exec(
                "DELETE FROM dim_models WHERE NOT EXISTS (SELECT 1 FROM usage_events e WHERE e.model_id = dim_models.model_id)",
            )?;
            let ts = now_ms();
            self.set_meta("pricing_version", &self.pricing.version, ts)?;
            self.set_meta("pricing_hash", &self.pricing.content_hash, ts)?;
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

}
