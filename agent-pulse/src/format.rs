//! Markdown dashboard and single-line statusline formatters.

use crate::types::{DashboardPayload, StatuslineData};

pub fn format_usd(micro_usd: i64) -> String {
    if micro_usd <= 0 {
        return "$0.00".to_owned();
    }
    if micro_usd < 100 {
        return "<$0.0001".to_owned();
    }
    let usd = micro_usd as f64 / 1_000_000.0;
    if usd < 1.0 {
        format!("${usd:.4}")
    } else {
        format!("${usd:.2}")
    }
}

pub fn format_usd_row(micro_usd: i64, unpriced: bool) -> String {
    if unpriced && micro_usd == 0 {
        "Unpriced".to_owned()
    } else if micro_usd == 0 {
        "Free".to_owned()
    } else {
        format_usd(micro_usd)
    }
}

pub fn format_tokens(n: i64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2}B", n as f64 / 1_000_000_000.0)
    } else if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn format_ttft(ms: Option<i64>, estimated: bool) -> String {
    let Some(v) = ms else {
        return "—".to_owned();
    };
    let prefix = if estimated { "≈" } else { "" };
    if v >= 1000 {
        format!("{prefix}{:.2}s", v as f64 / 1000.0)
    } else {
        format!("{prefix}{v}ms")
    }
}

fn format_tps(tps_x10: Option<i64>, estimated: bool) -> String {
    let Some(v) = tps_x10 else {
        return "—".to_owned();
    };
    let prefix = if estimated { "≈" } else { "" };
    format!("{prefix}{:.1} tok/s", v as f64 / 10.0)
}

pub fn format_statusline(data: &StatuslineData) -> String {
    let parts: Vec<String> = data
        .by_agent
        .iter()
        .take(4)
        .map(|a| {
            let name = if a.label == "Antigravity" { "agy" } else { &a.label };
            if a.cost_micro_usd > 0 {
                format!("{name} {}", format_usd(a.cost_micro_usd))
            } else {
                format!("{name} {}r", a.req_count)
            }
        })
        .collect();
    let breakdown = if parts.is_empty() {
        String::new()
    } else {
        format!(" | {}", parts.join(" · "))
    };
    format!(
        "Today {} ({} reqs){breakdown} | Hit {:.1}%",
        format_usd(data.cost_micro_usd),
        data.req_count,
        data.cache_hit_rate_pct
    )
}

pub fn format_dashboard_markdown(d: &DashboardPayload) -> String {
    let k = &d.kpi;
    let mut lines = Vec::new();
    lines.push(format!("### Agent Pulse — `{}`", d.range.as_str()));
    lines.push(String::new());
    lines.push("| Total Cost | Requests | Tokens Processed | Cache Hit Rate | Median TTFT | Median TPS |".to_owned());
    lines.push("| :--- | :--- | :--- | :--- | :--- | :--- |".to_owned());
    let all_native = d.providers.iter().all(|p| p.estimated_share_pct == 0.0);
    let cost_note = if k.unpriced_requests > 0 {
        format!("{} ({} unpriced)", format_usd(k.total_cost_micro_usd), k.unpriced_requests)
    } else {
        format_usd(k.total_cost_micro_usd)
    };
    lines.push(format!(
        "| {cost_note} | {} | {} | {:.1}% | {} | {} |",
        k.total_requests,
        format_tokens(k.tokens_processed),
        k.cache_hit_rate_pct,
        format_ttft(k.median_ttft_ms, !all_native),
        format_tps(k.median_tps_x10, !all_native),
    ));
    lines.push(String::new());
    lines.push(format!(
        "- Fresh Input: {} · Cache Hit: {} · Cache Write: {} · Output: {} (Visible {} / Thinking {})",
        format_tokens(k.fresh_in),
        format_tokens(k.cache_hit),
        format_tokens(k.cache_write),
        format_tokens(k.out_total),
        format_tokens(k.out_visible),
        format_tokens(k.out_thought),
    ));

    if !d.providers.is_empty() {
        lines.push(String::new());
        lines.push("#### Sources".to_owned());
        lines.push("| Source | Reqs | Tokens | Cache Hit | Cost | Med TTFT | Med TPS |".to_owned());
        lines.push("| :--- | ---: | ---: | ---: | ---: | ---: | ---: |".to_owned());
        for p in &d.providers {
            let est = p.estimated_share_pct >= 50.0;
            let c_str = format_usd_row(p.cost_micro_usd, p.unpriced_count == p.req_count);
            lines.push(format!(
                "| {} | {} | {} | {:.1}% | {c_str} | {} | {} |",
                p.label,
                p.req_count,
                format_tokens(p.tokens_processed),
                p.cache_hit_rate_pct,
                format_ttft(p.median_ttft_ms, est),
                format_tps(p.median_tps_x10, est),
            ));
        }
    }

    if !d.models.is_empty() {
        lines.push(String::new());
        lines.push("#### Top Models".to_owned());
        lines.push("| Source | Model | Reqs | Tokens | Cache Hit | Cost | Med TTFT | Med TPS |".to_owned());
        lines.push("| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: |".to_owned());
        for m in d.models.iter().take(12) {
            let est = m.estimated_share_pct >= 50.0;
            let srcs: Vec<&str> = m
                .sources
                .iter()
                .map(|s| if s.slug == "agy" { "agy" } else { &s.label })
                .collect();
            let src_str = if srcs.is_empty() {
                "—".to_owned()
            } else {
                srcs.join("+")
            };
            let c_str = format_usd_row(m.cost_micro_usd, m.unpriced_count == m.req_count);
            lines.push(format!(
                "| {src_str} | `{}` | {} | {} | {:.1}% | {c_str} | {} | {} |",
                m.label,
                m.req_count,
                format_tokens(m.tokens_processed),
                m.cache_hit_rate_pct,
                format_ttft(m.median_ttft_ms, est),
                format_tps(m.median_tps_x10, est),
            ));
        }
    }

    let detected: Vec<String> = d
        .sources
        .iter()
        .map(|s| format!("{}={}({})", s.label, s.status, s.source_count))
        .collect();
    lines.push(String::new());
    lines.push(format!("Sources detected: {}", detected.join(", ")));
    lines.join("\n")
}
