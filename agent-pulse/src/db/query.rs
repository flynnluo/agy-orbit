//! Read-side dashboard and statusline SQL queries.

use super::*;
use crate::kinetics::{median, percentile_sorted};
use crate::types::{
    agent_label, agent_slug, AvailableAgent, AvailableModel, DashboardPayload, KpiSummary, LogRow,
    QueryParams, SeriesBucket, SourceProbeStatus, StatuslineAgent, StatuslineData, TimeRangePreset,
};

fn strip_family_suffix_once(s: &str) -> &str {
    const SUFFIXES: &[&str] = &[
        "-xhigh", "-high", "-medium", "-low", "-minimal", "-thinking", "-tiered", "-preview",
        "-latest",
    ];
    let lower = s.to_ascii_lowercase();
    for suf in SUFFIXES {
        if lower.ends_with(suf) && s.len() > suf.len() + 2 {
            return &s[..s.len() - suf.len()];
        }
    }
    let bytes = s.as_bytes();
    if bytes.len() > 11 && bytes[bytes.len() - 11] == b'-' {
        let tail = &bytes[bytes.len() - 10..];
        if tail[4] == b'-'
            && tail[7] == b'-'
            && tail
                .iter()
                .enumerate()
                .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
        {
            return &s[..bytes.len() - 11];
        }
    }
    if bytes.len() > 9 && bytes[bytes.len() - 9] == b'-' && bytes[bytes.len() - 8..].iter().all(u8::is_ascii_digit) {
        return &s[..bytes.len() - 9];
    }
    s
}

fn model_family(name: &str) -> String {
    let trimmed = name.trim();
    let mut cur = match trimmed.rfind('/') {
        Some(idx) if idx + 1 < trimmed.len() => &trimmed[idx + 1..],
        _ => trimmed,
    };
    for _ in 0..3 {
        let next = strip_family_suffix_once(cur);
        if next.len() == cur.len() || next.len() < 3 {
            break;
        }
        cur = next;
    }
    cur.to_owned()
}

fn bucket_key_and_label(
    ts_ms: i64,
    tz_offset_min: i32,
    bucket_mode: &str,
    range: TimeRangePreset,
) -> (String, String) {
    if bucket_mode == "hourly" {
        if range == TimeRangePreset::Last24Hours {
            let key = local_day_hour_key(ts_ms, tz_offset_min);
            let label = format!("{}:00", &key[11..13]);
            (key, label)
        } else {
            let key = local_hour_key(ts_ms, tz_offset_min);
            let label = format!("{key}:00");
            (key, label)
        }
    } else {
        let key = local_day_key(ts_ms, tz_offset_min);
        let label = key[5..].to_owned();
        (key, label)
    }
}

fn build_empty_buckets(
    start_ms: i64,
    end_ms: i64,
    tz_offset_min: i32,
    bucket_mode: &str,
    range: TimeRangePreset,
) -> BTreeMap<String, SeriesBucket> {
    let mut bucket_map = BTreeMap::new();
    if bucket_mode == "hourly" {
        if range == TimeRangePreset::Last24Hours {
            for i in 0..24 {
                let (key, label) =
                    bucket_key_and_label(start_ms + i * HOUR_MS, tz_offset_min, bucket_mode, range);
                bucket_map.entry(key.clone()).or_insert_with(|| SeriesBucket {
                    label,
                    bucket_key: key,
                    fresh_in: 0,
                    cache_hit: 0,
                    cache_write: 0,
                    out_total: 0,
                    cost_micro_usd: 0,
                    req_count: 0,
                });
            }
        } else {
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
        }
    } else if range != TimeRangePreset::All {
        let mut t = start_ms;
        while t <= end_ms {
            let key = local_day_key(t, tz_offset_min);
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
    bucket_map
}

fn query_prev_period(
    conn: &Connection,
    win: &window::TimeWindow,
    now: i64,
    params: &QueryParams,
    include_series: bool,
) -> Result<(Option<KpiSummary>, Option<String>, bool, Vec<SeriesBucket>), SqliteError> {
    let (p_start, p_end, kpi_cutoff_end, label) = match win.range {
        TimeRangePreset::Today => {
            let elapsed = (now - win.start_ms).clamp(0, DAY_MS - 1);
            let ps = win.start_ms - DAY_MS;
            let pe = win.start_ms - 1;
            (ps, pe, ps + elapsed, "Yesterday")
        }
        TimeRangePreset::Last24Hours => {
            let ps = win.start_ms - DAY_MS;
            let pe = win.start_ms - 1;
            (ps, pe, pe, "Prior 24h")
        }
        TimeRangePreset::Yesterday => {
            let ps = win.start_ms - DAY_MS;
            let pe = win.start_ms - 1;
            (ps, pe, pe, "Prior day")
        }
        TimeRangePreset::SevenDays => {
            let span = 7 * DAY_MS;
            let ps = win.start_ms - span;
            let pe = win.start_ms - 1;
            (ps, pe, pe, "Prior 7 days")
        }
        TimeRangePreset::ThirtyDays => {
            let span = 30 * DAY_MS;
            let ps = win.start_ms - span;
            let pe = win.start_ms - 1;
            (ps, pe, pe, "Prior 30 days")
        }
        TimeRangePreset::All => return Ok((None, None, false, Vec::new())),
    };

    let (where_sql, where_args) = build_where(p_start, p_end, params);
    let mut stmt = conn.prepare(&format!(
        "SELECT e.ts_ms, e.fresh_in, e.cache_hit, e.cache_write, e.out_visible, e.out_thought,
                e.cost_micro_usd, e.explicit_cost, m.is_priced, e.ttft_ms, e.tps_x10, e.timing_tier
         FROM usage_events e
         JOIN dim_models m ON m.model_id = e.model_id
         WHERE {where_sql}"
    ))?;
    stmt.bind_all(&where_args)?;

    let mut bucket_map = if include_series {
        build_empty_buckets(p_start, p_end, win.tz_offset_min, win.bucket_mode, win.range)
    } else {
        BTreeMap::new()
    };
    let (mut fi, mut ch, mut cw, mut ov, mut ot, mut total_cost) = (0i64, 0i64, 0i64, 0i64, 0i64, 0i64);
    let (mut unpriced_reqs, mut row_count, mut any_prev_row) = (0usize, 0usize, false);
    let (mut timed_cnt, mut est_cnt) = (0usize, 0usize);
    let mut all_ttft = Vec::new();
    let mut all_tps = Vec::new();
    let mut paid_costs = Vec::new();
    let mut paid_cost_sum = 0i128;

    while stmt.step()? {
        any_prev_row = true;
        let ts_ms = stmt.column_i64(0);
        let rfi = stmt.column_i64(1);
        let rch = stmt.column_i64(2);
        let rcw = stmt.column_i64(3);
        let rov = stmt.column_i64(4);
        let rot = stmt.column_i64(5);
        let rcost = stmt.column_i64(6);
        let exp = stmt.column_opt_i64(7);
        let is_priced = stmt.column_i64(8);
        let ttft = stmt.column_opt_i64(9);
        let tps = stmt.column_opt_i64(10);
        let tier = stmt.column_i64(11);

        if include_series {
            let (b_key, b_label) =
                bucket_key_and_label(ts_ms, win.tz_offset_min, win.bucket_mode, win.range);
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
        }

        if ts_ms <= kpi_cutoff_end {
            row_count += 1;
            fi += rfi;
            ch += rch;
            cw += rcw;
            ov += rov;
            ot += rot;
            total_cost += rcost;
            unpriced_reqs += usize::from(exp.is_none() && is_priced == 0);
            if rcost > 0 {
                paid_costs.push(rcost);
                paid_cost_sum += i128::from(rcost);
            }
            if let Some(t) = ttft {
                all_ttft.push(t);
            }
            if let Some(p) = tps {
                all_tps.push(p);
            }
            if ttft.is_some() || tps.is_some() {
                timed_cnt += 1;
                if tier != 1 {
                    est_cnt += 1;
                }
            }
        }
    }
    drop(stmt);

    let prev_series: Vec<SeriesBucket> = if include_series {
        bucket_map.into_values().collect()
    } else {
        Vec::new()
    };
    if row_count == 0 {
        return if any_prev_row {
            Ok((None, Some(label.to_owned()), true, prev_series))
        } else {
            Ok((None, None, false, Vec::new()))
        };
    }
    let input_total = fi + ch + cw;
    let out_total = ov + ot;
    all_ttft.sort_unstable();
    all_tps.sort_unstable();
    let paid_count = paid_costs.len();
    let prev_kpi = KpiSummary {
        total_cost_micro_usd: total_cost,
        total_requests: row_count,
        paid_requests: paid_count,
        median_cost_micro_usd: median(&mut paid_costs),
        mean_paid_cost_micro_usd: (paid_count > 0)
            .then(|| (paid_cost_sum / paid_count as i128) as i64),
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
        estimated_share_pct: if timed_cnt > 0 {
            (est_cnt as f64 / timed_cnt as f64) * 100.0
        } else {
            0.0
        },
        median_ttft_ms: median(&mut all_ttft),
        p90_ttft_ms: percentile_sorted(&all_ttft, 90.0),
        median_tps_x10: median(&mut all_tps),
        p90_tps_x10: percentile_sorted(&all_tps, 90.0),
    };
    Ok((Some(prev_kpi), Some(label.to_owned()), any_prev_row, prev_series))
}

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

        let now = now_ms();
        let win = resolve_time_window(params, now);
        let tab = params.tab.as_deref().unwrap_or("logs").to_owned();
        let page = params.page.unwrap_or(1).max(1);
        let page_size = params.page_size.unwrap_or(30).clamp(1, 200);
        let split_models = params.split_models_by_source.unwrap_or(false);
        let include_prev_series = params.include_prev_series.unwrap_or(true);
        let cache_key = format!(
            "{data_rev}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{include_prev_series}|{page}|{page_size}|{:?}|{:?}",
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
            hit.generated_ms = now;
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

        let mut bucket_map =
            build_empty_buckets(win.start_ms, win.end_ms, win.tz_offset_min, win.bucket_mode, win.range);

        let mut prov_acc: HashMap<String, AggAcc> = HashMap::new();
        let mut mod_acc: HashMap<String, AggAcc> = HashMap::new();
        let mut fam_group_acc: HashMap<String, AggAcc> = HashMap::new();
        let mut all_ttft = Vec::new();
        let mut all_tps = Vec::new();
        let mut paid_costs = Vec::new();
        let mut paid_cost_sum = 0i128;
        let (mut fi, mut ch, mut cw, mut ov, mut ot, mut total_cost) = (0i64, 0i64, 0i64, 0i64, 0i64, 0i64);
        let mut unpriced_reqs = 0usize;
        let mut row_count = 0usize;
        let (mut timed_cnt, mut est_cnt) = (0usize, 0usize);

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
            if rcost > 0 {
                paid_costs.push(rcost);
                paid_cost_sum += i128::from(rcost);
            }
            if ttft.is_some() || tps.is_some() {
                timed_cnt += 1;
                if tier != 1 {
                    est_cnt += 1;
                }
            }

            let (b_key, b_label) =
                bucket_key_and_label(ts_ms, win.tz_offset_min, win.bucket_mode, win.range);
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

            let fam = model_family(&cname);
            fam_group_acc
                .entry(fam.clone())
                .or_insert_with(|| AggAcc::new(fam, None))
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

        let has_model_filter = params
            .model_filter
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        let model_counts_from_acc = if !has_model_filter {
            let mut m: HashMap<String, usize> = HashMap::new();
            for acc in mod_acc.values() {
                *m.entry(acc.label().to_owned()).or_insert(0) += acc.req_count();
            }
            let mut list: Vec<AvailableModel> = m
                .into_iter()
                .map(|(name, req_count)| AvailableModel { name, req_count })
                .collect();
            list.sort_by(|a, b| b.req_count.cmp(&a.req_count).then_with(|| a.name.cmp(&b.name)));
            Some(list)
        } else {
            None
        };

        let providers = to_agg_rows(prov_acc);
        let models = to_agg_rows(mod_acc);
        let family_rows = to_agg_rows(fam_group_acc);
        let input_total = fi + ch + cw;
        let out_total = ov + ot;
        let med_ttft = median(&mut all_ttft);
        let p90_ttft = percentile_sorted(&all_ttft, 90.0);
        let med_tps = median(&mut all_tps);
        let p90_tps = percentile_sorted(&all_tps, 90.0);
        let paid_count = paid_costs.len();
        let kpi = KpiSummary {
            total_cost_micro_usd: total_cost,
            total_requests: row_count,
            paid_requests: paid_count,
            median_cost_micro_usd: median(&mut paid_costs),
            mean_paid_cost_micro_usd: (paid_count > 0)
                .then(|| (paid_cost_sum / paid_count as i128) as i64),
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
            estimated_share_pct: if timed_cnt > 0 {
                (est_cnt as f64 / timed_cnt as f64) * 100.0
            } else {
                0.0
            },
            median_ttft_ms: med_ttft,
            p90_ttft_ms: p90_ttft,
            median_tps_x10: med_tps,
            p90_tps_x10: p90_tps,
        };
        let (prev_kpi, prev_label, has_prev_data, prev_series) =
            query_prev_period(&self.conn, &win, now, params, include_prev_series)?;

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

        let (available_model_counts, family_siblings) = if let Some(list) = model_counts_from_acc {
            (list, Vec::new())
        } else {
            let model_params = QueryParams {
                model_filter: None,
                ..params.clone()
            };
            let (model_where_sql, model_where_args) =
                build_where(win.start_ms, win.end_ms, &model_params);
            let list: Vec<AvailableModel> = self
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

            let active_model = params.model_filter.as_deref().map(str::trim).unwrap_or("");
            let target_fam = model_family(active_model);
            let mut fam_acc: HashMap<String, AggAcc> = HashMap::new();
            let mut fstmt = self.conn.prepare(&format!(
                "SELECT e.agent_id, e.provider_tag, m.canonical_name, m.is_priced,
                        e.fresh_in, e.cache_hit, e.cache_write, e.out_visible, e.out_thought,
                        e.cost_micro_usd, e.explicit_cost, e.ttft_ms, e.tps_x10, e.timing_tier
                 FROM usage_events e
                 JOIN dim_models m ON m.model_id = e.model_id
                 WHERE {model_where_sql}"
            ))?;
            fstmt.bind_all(&model_where_args)?;
            while fstmt.step()? {
                let cname = fstmt.column_string(2);
                if model_family(&cname) != target_fam {
                    continue;
                }
                let aid = fstmt.column_i64(0);
                let ptag = fstmt.column_string(1);
                let is_priced = fstmt.column_i64(3);
                let rfi = fstmt.column_i64(4);
                let rch = fstmt.column_i64(5);
                let rcw = fstmt.column_i64(6);
                let rov = fstmt.column_i64(7);
                let rot = fstmt.column_i64(8);
                let rcost = fstmt.column_i64(9);
                let exp = fstmt.column_opt_i64(10);
                let ttft = fstmt.column_opt_i64(11);
                let tps = fstmt.column_opt_i64(12);
                let tier = fstmt.column_i64(13);
                let is_unp = usize::from(exp.is_none() && is_priced == 0);
                fam_acc
                    .entry(cname.clone())
                    .or_insert_with(|| AggAcc::new(cname, None))
                    .push(aid, &ptag, rfi, rch, rcw, rov, rot, rcost, is_unp, ttft, tps, tier);
            }
            drop(fstmt);
            (list, to_agg_rows(fam_acc))
        };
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
            prev_kpi,
            prev_label,
            series: bucket_map.into_values().collect(),
            has_prev_data,
            prev_series,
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
            family_rows,
            family_siblings,
            sources,
            last_sync_ms,
            data_rev,
            pricing_version,
            pricing_sources: Vec::new(),
            pricing_update: None,
            prefs,
        };
        self.query_cache.insert(cache_key, data_rev, payload.clone());
        Ok(payload)
    }

}
