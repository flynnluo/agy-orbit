//! Read-side dashboard and statusline SQL queries.

use super::*;
use crate::kinetics::median;
use crate::types::{
    agent_label, agent_slug, AvailableAgent, AvailableModel, DashboardPayload, KpiSummary, LogRow,
    QueryParams, SeriesBucket, SourceProbeStatus, StatuslineAgent, StatuslineData,
    TimeRangePreset,
};

fn log_order_by(sort_by: Option<&str>, sort_dir: Option<&str>) -> String {
    let dir = if sort_dir == Some("asc") { "ASC" } else { "DESC" };
    match sort_by {
        None | Some("") | Some("time") => format!("e.ts_ms {dir}"),
        Some("app") => format!("e.agent_id {dir}, e.ts_ms DESC"),
        Some("provider") => format!("e.provider_tag {dir}, e.ts_ms DESC"),
        Some("model") => format!("m.canonical_name {dir}, e.ts_ms DESC"),
        Some("hitRate") => format!(
            "(e.fresh_in + e.cache_hit + e.cache_write) = 0 ASC, \
             (CASE WHEN (e.fresh_in + e.cache_hit + e.cache_write) > 0 \
              THEN CAST(e.cache_hit AS REAL) / (e.fresh_in + e.cache_hit + e.cache_write) \
              ELSE 0.0 END) {dir}, e.ts_ms DESC"
        ),
        Some("speed") => format!("e.tps_x10 IS NULL ASC, e.tps_x10 {dir}, e.ts_ms DESC"),
        Some("ttft") => format!("e.ttft_ms IS NULL ASC, e.ttft_ms {dir}, e.ts_ms DESC"),
        Some("cacheHit") => format!("e.cache_hit {dir}, e.ts_ms DESC"),
        Some("cost") => format!("e.cost_micro_usd {dir}, e.ts_ms DESC"),
        Some("freshIn") => format!("e.fresh_in {dir}, e.ts_ms DESC"),
        Some("output") => format!("(e.out_visible + e.out_thought) {dir}, e.ts_ms DESC"),
        Some("thinking") => format!("e.out_thought {dir}, e.ts_ms DESC"),
        Some("cacheWrite") => format!("e.cache_write {dir}, e.ts_ms DESC"),
        Some("totalTime") => format!("e.duration_ms IS NULL ASC, e.duration_ms {dir}, e.ts_ms DESC"),
        _ => "e.ts_ms DESC".to_owned(),
    }
}

impl PulseDatabase {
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
            "{data_rev}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{page}|{page_size}|{:?}|{:?}",
            win.range.as_str(),
            win.start_ms,
            win.end_ms,
            win.tz_offset_min,
            params.agent_filter.as_deref().unwrap_or("all"),
            params.subagent_filter.as_deref().unwrap_or("all"),
            params.model_filter.as_deref().unwrap_or("").trim(),
            params.session_filter.as_deref().unwrap_or("").trim(),
            params.sort_by.as_deref().unwrap_or(""),
            params.sort_dir.as_deref().unwrap_or(""),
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
        let mut stmt = self.conn.prepare(&format!(
            "SELECT e.agent_id, e.provider_tag, m.canonical_name, m.is_priced, e.ts_ms,
                    e.fresh_in, e.cache_hit, e.cache_write, e.out_visible, e.out_thought,
                    e.cost_micro_usd, e.explicit_cost, e.ttft_ms, e.tps_x10, e.timing_tier
             FROM usage_events e
             JOIN dim_models m ON m.model_id = e.model_id
             WHERE {where_sql}"
        ))?;
        stmt.bind_all(&where_args)?;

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
        let mut row_count = 0usize;

        while stmt.step()? {
            row_count += 1;
            let aid = stmt.column_i64(0);
            let ptag = stmt.column_string(1);
            let cname = stmt.column_string(2);
            let is_priced = stmt.column_i64(3);
            let ts_ms = stmt.column_i64(4);
            let rfi = stmt.column_i64(5);
            let rch = stmt.column_i64(6);
            let rcw = stmt.column_i64(7);
            let rov = stmt.column_i64(8);
            let rot = stmt.column_i64(9);
            let rcost = stmt.column_i64(10);
            let exp = stmt.column_opt_i64(11);
            let ttft = stmt.column_opt_i64(12);
            let tps = stmt.column_opt_i64(13);
            let tier = stmt.column_i64(14);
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
        drop(stmt);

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
        let model_params = QueryParams {
            model_filter: None,
            ..params.clone()
        };
        let (model_where_sql, model_where_args) =
            build_where(win.start_ms, win.end_ms, &model_params);
        let available_model_counts: Vec<AvailableModel> = self
            .conn
            .prepare(&format!(
                "SELECT m.canonical_name, COUNT(*) AS cnt \
                 FROM usage_events e \
                 JOIN dim_models m ON m.model_id = e.model_id \
                 WHERE {model_where_sql} \
                 GROUP BY m.canonical_name \
                 ORDER BY cnt DESC, m.canonical_name ASC"
            ))?
            .query_map(&model_where_args, |r| AvailableModel {
                name: r.column_string(0),
                req_count: r.column_i64(1).max(0) as usize,
            })?;
        let available_models: Vec<String> = available_model_counts
            .iter()
            .map(|m| m.name.clone())
            .collect();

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
            let order_by = log_order_by(params.sort_by.as_deref(), params.sort_dir.as_deref());
            logs = self
                .conn
                .prepare(&format!(
                    "SELECT e.event_uid, e.ts_ms, e.agent_id, e.session_id, e.provider_tag,
                            m.raw_name, m.canonical_name, m.is_priced,
                            e.is_subagent, e.subagent_type,
                            e.fresh_in, e.cache_hit, e.cache_write, e.out_visible, e.out_thought,
                            e.cost_micro_usd, e.explicit_cost, e.duration_ms, e.ttft_ms, e.tps_x10, e.timing_tier
                     FROM usage_events e
                     JOIN dim_models m ON m.model_id = e.model_id
                     WHERE {log_sql}
                     ORDER BY {order_by}
                     LIMIT ? OFFSET ?"
                ))?
                .query_map(&log_args, |r| {
                    let aid = r.column_i64(2);
                    let exp = r.column_opt_i64(16);
                    let is_priced = exp.is_some() || r.column_i64(7) == 1;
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
                        session_id: r.column_string(3),
                        provider_tag: r.column_string(4),
                        raw_model: r.column_string(5),
                        canonical_model: r.column_string(6),
                        is_priced,
                        is_subagent: r.column_i64(8) == 1,
                        subagent_type: r.column_string(9),
                        fresh_in: r.column_i64(10),
                        cache_hit: r.column_i64(11),
                        cache_write: r.column_i64(12),
                        out_visible: r.column_i64(13),
                        out_thought: r.column_i64(14),
                        cost_micro_usd: r.column_i64(15),
                        cost_source: cost_source.to_owned(),
                        duration_ms: r.column_opt_i64(17),
                        ttft_ms: r.column_opt_i64(18),
                        tps_x10: r.column_opt_i64(19),
                        timing_tier: r.column_i64(20).clamp(1, 3) as u8,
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
            available_model_counts,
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

}
