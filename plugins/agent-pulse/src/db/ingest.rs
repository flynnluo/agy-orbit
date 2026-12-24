//! Transactional usage event ingestion and pricing recalculation.

use super::*;
use crate::kinetics::evaluate_turn_timing;
use crate::types::NormalizedUsageRecord;
use std::collections::BTreeSet;

impl PulseDatabase {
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

}
