//! Time window resolution and SQL WHERE clause builders.

use crate::sqlite::SqlVal;
use crate::types::{agent_id_from_slug, QueryParams, TimeRangePreset};
use crate::util::{format_iso_utc, local_tz_offset_min, parse_iso_epoch};

pub const DAY_MS: i64 = 86_400_000;
pub const HOUR_MS: i64 = 3_600_000;

#[derive(Debug, Clone)]
pub struct TimeWindow {
    pub range: TimeRangePreset,
    pub start_ms: i64,
    pub end_ms: i64,
    pub tz_offset_min: i32,
    pub bucket_mode: &'static str,
}

pub(crate) fn local_day_key(ts_ms: i64, tz_offset_min: i32) -> String {
    let shifted_sec = (ts_ms + i64::from(tz_offset_min) * 60_000) as f64 / 1000.0;
    format_iso_utc(shifted_sec)[..10].to_owned()
}

pub(crate) fn local_hour_key(ts_ms: i64, tz_offset_min: i32) -> String {
    let shifted_sec = (ts_ms + i64::from(tz_offset_min) * 60_000) as f64 / 1000.0;
    format_iso_utc(shifted_sec)[11..13].to_owned()
}

pub(crate) fn local_day_hour_key(ts_ms: i64, tz_offset_min: i32) -> String {
    let shifted_sec = (ts_ms + i64::from(tz_offset_min) * 60_000) as f64 / 1000.0;
    let iso = format_iso_utc(shifted_sec);
    format!("{} {}", &iso[..10], &iso[11..13])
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
        TimeRangePreset::Last24Hours => {
            let cur_key = local_day_hour_key(now, tz_offset_min);
            let cur_hour_start = parse_iso_epoch(&format!(
                "{}T{}:00:00Z",
                &cur_key[..10],
                &cur_key[11..13]
            ))
            .map(|s| (s * 1000.0).round() as i64 - tz_ms)
            .unwrap_or(now - (now % HOUR_MS));
            TimeWindow {
                range,
                start_ms: cur_hour_start - 23 * HOUR_MS,
                end_ms: cur_hour_start + HOUR_MS - 1,
                tz_offset_min,
                bucket_mode: "hourly",
            }
        }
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

pub(crate) fn build_where(start_ms: i64, end_ms: i64, params: &QueryParams) -> (String, Vec<SqlVal>) {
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
    if let Some(sid) = params.session_filter.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("e.session_id = ?");
        args.push(SqlVal::Text(sid.to_owned()));
    }
    (parts.join(" AND "), args)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_time_windows_and_filters() {
        let now = parse_iso_epoch("2026-06-15T12:00:00Z").unwrap() as i64 * 1000;
        let q = QueryParams {
            range: Some(TimeRangePreset::SevenDays),
            tz_offset_min: Some(0),
            agent_filter: Some("agy".to_owned()),
            subagent_filter: Some("subagent".to_owned()),
            ..Default::default()
        };
        let win = resolve_time_window(&q, now);
        assert_eq!(win.bucket_mode, "daily");
        assert!(win.end_ms >= win.start_ms);

        let (clause, vals) = build_where(win.start_ms, win.end_ms, &q);
        assert!(clause.contains("agent_id = ?"));
        assert!(clause.contains("is_subagent = 1"));
        assert_eq!(vals.len(), 3);

        let q_sess = QueryParams {
            session_filter: Some("  sess-42  ".to_owned()),
            ..q
        };
        let (sess_clause, sess_vals) = build_where(win.start_ms, win.end_ms, &q_sess);
        assert!(sess_clause.contains("e.session_id = ?"));
        assert_eq!(sess_vals.len(), 4);
        assert!(matches!(sess_vals.last(), Some(SqlVal::Text(s)) if s == "sess-42"));

        let now2 = parse_iso_epoch("2026-06-15T01:45:00Z").unwrap() as i64 * 1000;
        let win24 = resolve_time_window(
            &QueryParams {
                range: Some(TimeRangePreset::Last24Hours),
                tz_offset_min: Some(0),
                ..Default::default()
            },
            now2,
        );
        assert_eq!(win24.bucket_mode, "hourly");
        assert_eq!(win24.end_ms - win24.start_ms + 1, DAY_MS);
        assert_eq!(local_day_hour_key(win24.start_ms, 0), "2026-06-14 02");
        assert_eq!(local_day_hour_key(win24.end_ms, 0), "2026-06-15 01");
    }
}
