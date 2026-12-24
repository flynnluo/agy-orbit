//! Shared constants, candidate normalization, and stream text helpers for Colab Slide.

pub use orbit_agy::time::now_ms_u64 as now_ms;
use serde_json::{json, Map, Value};

pub const APP_NAME: &str = "colab-slide";
pub const APP_DISPLAY_NAME: &str = "Colab Slide";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_URI: &str = "ui://colab-slide/app.html";

pub const GPU_OPTIONS: &[&str] = &["A100", "H100", "L4", "G4", "T4"];
pub const TPU_OPTIONS: &[&str] = &["v6e1", "v5e1"];

pub const MAX_STREAM_TEXT_CHARS: usize = 256 * 1024;
const STREAM_HEAD_CHARS: usize = 64 * 1024;
const STREAM_TAIL_CHARS: usize = 192 * 1024;

pub fn normalize_candidates(raw: Option<&Value>) -> Vec<Value> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let high_mem = obj.get("highMem").and_then(Value::as_bool) == Some(true);
        if let Some(gpu) = obj
            .get("gpu")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let mut m = Map::new();
            m.insert("gpu".to_owned(), json!(gpu.to_uppercase()));
            if high_mem {
                m.insert("highMem".to_owned(), json!(true));
            }
            out.push(Value::Object(m));
        } else if let Some(tpu) = obj
            .get("tpu")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let mut m = Map::new();
            m.insert("tpu".to_owned(), json!(tpu.to_lowercase()));
            if high_mem {
                m.insert("highMem".to_owned(), json!(true));
            }
            out.push(Value::Object(m));
        } else if obj.get("cpu").and_then(Value::as_bool) == Some(true) {
            let mut m = Map::new();
            m.insert("cpu".to_owned(), json!(true));
            if high_mem {
                m.insert("highMem".to_owned(), json!(true));
            }
            out.push(Value::Object(m));
        }
    }
    out
}

pub fn collapse_carriage_returns(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    let normalized = text.replace("\r\n", "\n");
    if !normalized.contains('\r') {
        return normalized;
    }
    let mut lines: Vec<String> = Vec::new();
    for line in normalized.split('\n') {
        if !line.contains('\r') {
            lines.push(line.to_owned());
            continue;
        }
        let ends_with_cr = line.ends_with('\r');
        let core = if ends_with_cr {
            &line[..line.len() - 1]
        } else {
            line
        };
        let collapsed = match core.rfind('\r') {
            Some(idx) => &core[idx + 1..],
            None => core,
        };
        if ends_with_cr {
            lines.push(format!("{collapsed}\r"));
        } else {
            lines.push(collapsed.to_owned());
        }
    }
    lines.join("\n")
}

pub fn cap_stream_text(text: &str) -> String {
    let char_count = text.chars().count();
    if char_count <= MAX_STREAM_TEXT_CHARS {
        return text.to_owned();
    }
    let head_end = text
        .char_indices()
        .nth(STREAM_HEAD_CHARS)
        .map(|(i, _)| i)
        .unwrap_or(text.len());
    let tail_start = text
        .char_indices()
        .nth(char_count - STREAM_TAIL_CHARS)
        .map(|(i, _)| i)
        .unwrap_or(0);
    let dropped = char_count - STREAM_HEAD_CHARS - STREAM_TAIL_CHARS;
    format!(
        "{}\n... [truncated {dropped} chars] ...\n{}",
        &text[..head_end],
        &text[tail_start..]
    )
}

pub fn append_exec_output(outputs: &mut Vec<Value>, entry: Value) {
    let is_stream = entry.get("type").and_then(Value::as_str) == Some("stream");
    if !is_stream {
        outputs.push(entry);
        return;
    }
    let channel = entry
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("stdout")
        .to_owned();
    let chunk = entry
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();

    let can_merge = outputs.last().is_some_and(|prev| {
        prev.get("type").and_then(Value::as_str) == Some("stream")
            && prev.get("name").and_then(Value::as_str).unwrap_or("stdout") == channel
    });

    if can_merge {
        if let Some(prev) = outputs.last_mut().and_then(Value::as_object_mut) {
            let existing = prev.get("text").and_then(Value::as_str).unwrap_or("");
            let merged = cap_stream_text(&collapse_carriage_returns(&format!("{existing}{chunk}")));
            prev.insert("text".to_owned(), json!(merged));
            return;
        }
    }

    let mut created = match entry {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    created.insert("type".to_owned(), json!("stream"));
    created.insert("name".to_owned(), json!(channel));
    created.insert(
        "text".to_owned(),
        json!(cap_stream_text(&collapse_carriage_returns(&chunk))),
    );
    outputs.push(Value::Object(created));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_candidates_matching_ts_rules() {
        let raw = json!([
            { "gpu": " a100 ", "highMem": true },
            { "tpu": "V6E1" },
            { "cpu": true, "highMem": false },
            { "invalid": true }
        ]);
        let norm = normalize_candidates(Some(&raw));
        assert_eq!(
            norm,
            vec![
                json!({ "gpu": "A100", "highMem": true }),
                json!({ "tpu": "v6e1" }),
                json!({ "cpu": true })
            ]
        );
    }

    #[test]
    fn collapses_carriage_returns_and_preserves_trailing_cr() {
        assert_eq!(collapse_carriage_returns("a\r\nb\r\n"), "a\nb\n");
        assert_eq!(collapse_carriage_returns("10%\r50%\r100%\n"), "100%\n");
        assert_eq!(collapse_carriage_returns("step 1\rstep 2\r"), "step 2\r");
    }

    #[test]
    fn caps_long_stream_text_safely() {
        let input = "é".repeat(MAX_STREAM_TEXT_CHARS + 500);
        let out = cap_stream_text(&input);
        assert!(out.contains("[truncated 500 chars]"));
        assert!(out.chars().count() < input.chars().count());
    }

    #[test]
    fn appends_and_merges_stream_outputs() {
        let mut outs = Vec::new();
        append_exec_output(&mut outs, json!({ "type": "stream", "name": "stdout", "text": "10%" }));
        append_exec_output(&mut outs, json!({ "type": "stream", "name": "stdout", "text": "\r90%\n" }));
        append_exec_output(&mut outs, json!({ "type": "stream", "name": "stderr", "text": "warn\n" }));
        append_exec_output(&mut outs, json!({ "type": "error", "ename": "E", "evalue": "boom" }));
        assert_eq!(outs.len(), 3);
        assert_eq!(outs[0]["text"], "90%\n");
        assert_eq!(outs[1]["name"], "stderr");
        assert_eq!(outs[2]["type"], "error");
    }
}
