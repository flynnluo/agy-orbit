//! Nudge message formatter.

use super::AnchorKind;
use crate::config::Config;
use serde_json::{json, Value};

pub(crate) fn render_nudge(
    cfg: &Config,
    level: u32,
    strict: bool,
    trigger: &str,
    anchor_kind: AnchorKind,
    calls: u64,
    active_sec: f64,
) -> Value {
    let status = if level >= 2 {
        "仍未汇报"
    } else if anchor_kind == AnchorKind::Content {
        "再次静默"
    } else {
        "无可见进展"
    };
    let mode = if strict { "strict" } else { "soft" };
    let mut text = format!(
        "[agy-nudge]\nlevel: {}/{}\nmode: {mode}\ntrigger: {trigger}\nanchor: {}\ncalls: {calls}\nactive_s: {}\nstatus: {status}",
        level,
        cfg.max_consecutive_nudges,
        anchor_kind.as_str(),
        active_sec.round() as u64,
    );
    let fmt_tpl = if level <= 1 { &cfg.format_line } else { &cfg.format };
    if !fmt_tpl.is_empty() {
        text.push_str("\nformat:\n");
        text.push_str(fmt_tpl);
        text.push_str("\naction: ");
        text.push_str(cfg.actions.pick(strict, level));
    } else {
        text.push_str("\naction: ");
        let raw_action = cfg.actions.pick(strict, level);
        let fallback = if level <= 1 { "按规则单行" } else { "按规则阶段短分行" };
        let replaced = raw_action.replace("按 format ", fallback);
        text.push_str(&replaced.replace("按 format", fallback));
    }
    json!({ "injectSteps": [{ "systemMessage": { "systemMessage": text } }] })
}

