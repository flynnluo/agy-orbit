//! Fast byte-level transcript prefix filter and chunk parser.

use super::types::{EventKind, ParsedEvent, RawTranscriptLineSeed};
use crate::config::Config;
use serde::de::DeserializeSeed;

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
            return !matches!(val, b"USER_INPUT" | b"CHECKPOINT" | b"SYSTEM_MESSAGE" | b"PLANNER_RESPONSE");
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
                    && matches!(line[i], b'0'..=b'9' | b'-' | b'.' | b'e' | b'E' | b'+' | b't' | b'r' | b'u' | b'f' | b'a' | b'l' | b's' | b'n')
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

pub(crate) fn parse_events(chunk: &[u8], cfg: &Config) -> Vec<ParsedEvent> {
    let mut out = Vec::new();
    for line in chunk.split(|&b| b == b'\n') {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if is_irrelevant_type_prefix(line) {
            continue;
        }
        let mut de = serde_json::Deserializer::from_slice(line);
        let Ok(raw) = RawTranscriptLineSeed(cfg).deserialize(&mut de) else {
            continue;
        };
        let kind = match raw.kind_tag {
            1 => EventKind::Boundary,
            2 if raw.content.has_marker => EventKind::Nudge,
            3 => EventKind::Planner {
                has_content: raw.content.has_text,
                has_interactive: raw.has_interactive,
            },
            _ => continue,
        };
        out.push(ParsedEvent { step: raw.step_index, ts: raw.ts, kind });
    }
    out
}

