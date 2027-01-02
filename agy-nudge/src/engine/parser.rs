//! Fast byte-level transcript prefix filter, hollow reply check, and chunk parser.

use super::types::{EventKind, ParsedEvent, RawTranscriptLine, MARKER_PREFIX};
use crate::config::Config;

const HOLLOW_PREFIXES: &[&str] = &[
    "正在等待",
    "等待",
    "继续等待",
    "准备",
    "正在准备",
    "稍等",
    "waiting for",
    "waiting on",
    "continuing",
];

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn read_simple_str(b: &[u8], i: usize) -> Option<(&[u8], usize)> {
    if b.get(i) != Some(&b'"') {
        return None;
    }
    let start = i + 1;
    let mut j = start;
    while j < b.len() {
        match b[j] {
            b'\\' => return None,
            b'"' => return Some((&b[start..j], j + 1)),
            _ => j += 1,
        }
    }
    None
}

/// Fast O(1) prefix check: returns `true` only when a top-level simple `"type"` field
/// is known irrelevant (`GENERIC`, etc.) before any `"content"`, `"tool_calls"`, or nested container.
pub(crate) fn is_irrelevant_type_prefix(line: &[u8]) -> bool {
    let mut i = skip_ws(line, 0);
    if line.get(i) != Some(&b'{') {
        return false;
    }
    i += 1;
    loop {
        i = skip_ws(line, i);
        let Some((key, next)) = read_simple_str(line, i) else {
            return false;
        };
        i = skip_ws(line, next);
        if line.get(i) != Some(&b':') {
            return false;
        }
        i = skip_ws(line, i + 1);
        if key == b"type" {
            let Some((val, _)) = read_simple_str(line, i) else {
                return false;
            };
            return !matches!(
                val,
                b"USER_INPUT" | b"CHECKPOINT" | b"SYSTEM_MESSAGE" | b"PLANNER_RESPONSE"
            );
        }
        if key == b"content" || key == b"tool_calls" {
            return false;
        }
        match line.get(i).copied() {
            Some(b'"') => {
                let Some((_, end)) = read_simple_str(line, i) else {
                    return false;
                };
                i = end;
            }
            Some(b'{' | b'[') | None => return false,
            Some(_) => {
                while i < line.len()
                    && matches!(
                        line[i],
                        b'0'..=b'9'
                            | b'-'
                            | b'.'
                            | b'e'
                            | b'E'
                            | b'+'
                            | b't'
                            | b'r'
                            | b'u'
                            | b'f'
                            | b'a'
                            | b'l'
                            | b's'
                            | b'n'
                    )
                {
                    i += 1;
                }
            }
        }
        i = skip_ws(line, i);
        if line.get(i) == Some(&b',') {
            i += 1;
        } else {
            return false;
        }
    }
}

/// Telemetry-only detector for short hollow transitional replies (does not block anchor reset).
pub(crate) fn is_hollow_reply(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.contains('\n') {
        return false;
    }
    let mut s = trimmed;
    loop {
        let prev = s;
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix('>') {
            s = rest;
            continue;
        }
        if let Some(rest) = s.strip_prefix("\\(") {
            if let Some(end) = rest.find("\\)") {
                s = &rest[end + 2..];
                continue;
            }
        }
        if let Some(rest) = s.strip_prefix(['*', '_', '·']) {
            s = rest;
            continue;
        }
        if s == prev {
            break;
        }
    }
    let cleaned = s.trim_end_matches(['*', '_', '。', '.', ' ']).trim();
    if cleaned.is_empty() || cleaned.chars().count() > 48 {
        return false;
    }
    let low = cleaned.to_ascii_lowercase();
    HOLLOW_PREFIXES
        .iter()
        .any(|p| cleaned.starts_with(p) || low.starts_with(p))
}

pub(crate) fn parse_events(chunk: &[u8]) -> Vec<ParsedEvent> {
    let mut out = Vec::new();
    for line in chunk.split(|&b| b == b'\n') {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if is_irrelevant_type_prefix(line) {
            continue;
        }
        let Ok(raw) = serde_json::from_slice::<RawTranscriptLine<'_>>(line) else {
            continue;
        };
        let kind_str = raw.kind.as_deref().unwrap_or("");
        let content_str = raw.content.as_deref().unwrap_or("");
        let kind = match kind_str {
            "SYSTEM_MESSAGE"
                if raw.step_index == Some(0)
                    && raw.source.as_deref() == Some("SYSTEM")
                    && content_str.contains("sender=") =>
            {
                EventKind::SubagentInit
            }
            "USER_INPUT" => EventKind::UserInput {
                explicit: raw.source.as_deref().is_none_or(|s| s == "USER_EXPLICIT"),
            },
            "CHECKPOINT" => EventKind::Checkpoint,
            "SYSTEM_MESSAGE" if content_str.contains(MARKER_PREFIX) => EventKind::Nudge,
            "PLANNER_RESPONSE" => {
                let has_content = !content_str.trim().is_empty();
                let is_hollow = has_content && is_hollow_reply(content_str);
                let mut has_reset_tool = false;
                let mut meta_count = 0usize;
                let mut work_tools = Vec::new();
                for tc in &raw.tool_calls {
                    let Some(name) = tc.name.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    if Config::is_reset_tool(name) {
                        has_reset_tool = true;
                    } else if Config::is_meta_tool(name) {
                        meta_count += 1;
                    } else if work_tools.len() < 16 {
                        work_tools.push(name.to_owned());
                    }
                }
                let meta_only =
                    !has_content && !has_reset_tool && meta_count > 0 && work_tools.is_empty();
                EventKind::Planner {
                    has_content,
                    is_hollow,
                    has_reset_tool,
                    meta_only,
                    work_tools,
                }
            }
            _ => continue,
        };
        out.push(ParsedEvent {
            step: raw.step_index,
            kind,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_skip_handles_generic_and_adversarial_lines() {
        let big = format!(
            r#"{{"step_index":2,"type":"GENERIC","content":"{}"}}"#,
            "x\\\"".repeat(5000)
        );
        assert!(is_irrelevant_type_prefix(big.as_bytes()));
        assert!(!is_irrelevant_type_prefix(
            br#"{"step_index":1,"type":"PLANNER_RESPONSE","content":""}"#
        ));
        assert!(!is_irrelevant_type_prefix(
            br#"{"content":"x","type":"GENERIC"}"#
        ));
        assert!(!is_irrelevant_type_prefix(
            br#"{"step_index":1,"type":"GEN\u0045RIC"}"#
        ));
    }

    #[test]
    fn hollow_reply_and_marker_filtering() {
        assert!(is_hollow_reply(
            r#"\(\color{#3B7691}{\rule[-1.5pt]{2.5pt}{10pt}}\) *正在等待 make check 完成*"#
        ));
        assert!(is_hollow_reply("> 正在等待结果"));
        assert!(is_hollow_reply("Waiting for build to complete"));
        assert!(!is_hollow_reply("已完成状态机排查，下一步修复 replay.rs 的 anchor_inv"));
        assert!(!is_hollow_reply("正在等待\n第二行有实质内容"));

        let fallback_line = br#"{"step_index":5,"type":"SYSTEM_MESSAGE","content":""}"#;
        assert!(parse_events(fallback_line).is_empty());

        let prose_line =
            br#"{"step_index":5,"type":"SYSTEM_MESSAGE","content":"Run [agy-nudge status]"}"#;
        assert!(parse_events(prose_line).is_empty());

        let nudge_line =
            br#"{"step_index":5,"type":"SYSTEM_MESSAGE","content":"[agy-nudge] 10 silent calls (155s)"}"#;
        assert!(matches!(
            parse_events(nudge_line).as_slice(),
            [ParsedEvent {
                kind: EventKind::Nudge,
                ..
            }]
        ));
    }
}
