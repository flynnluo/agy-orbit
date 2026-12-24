//! Session execution log export to `.ipynb` notebook format.

use super::convert::{source_to_lines, source_to_str, to_nbformat_output};
use super::short_hex;
use crate::types::{abs_expand_path, redact_secrets};
use orbit_agy::fs::atomic_write_mode;
use serde_json::{json, Value};

pub fn export_session_log_from_events(
    name: &str,
    events: &[Value],
    output_path: &str,
    lines: Option<usize>,
    event_type: Option<&str>,
) -> Value {
    let mut filtered: Vec<&Value> = events
        .iter()
        .filter(|e| {
            event_type
                .filter(|t| !t.is_empty())
                .is_none_or(|t| e.get("event_type").and_then(Value::as_str) == Some(t))
        })
        .collect();
    if let Some(lim) = lines.filter(|&l| l > 0 && filtered.len() > l) {
        filtered.drain(0..filtered.len() - lim);
    }

    let out_abs = abs_expand_path(output_path);
    let out_str = out_abs.to_string_lossy().into_owned();
    let lower = out_str.to_ascii_lowercase();

    let content = if lower.ends_with(".jsonl") {
        let mut s = String::new();
        for ev in &filtered {
            if let Ok(line) = serde_json::to_string(ev) {
                s.push_str(&line);
                s.push('\n');
            }
        }
        s
    } else if lower.ends_with(".ipynb") {
        let mut cells = vec![json!({
            "cell_type": "markdown",
            "id": format!("cell-{}", short_hex()),
            "metadata": {},
            "source": source_to_lines(&format!("# Colab Slide Session Log: `{name}`")),
        })];
        for ev in &filtered {
            if ev.get("event_type").and_then(Value::as_str) != Some("execution") {
                continue;
            }
            let outs: Vec<Value> = ev
                .get("outputs")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(to_nbformat_output).collect())
                .unwrap_or_default();
            cells.push(json!({
                "cell_type": "code",
                "id": format!("cell-{}", short_hex()),
                "metadata": {},
                "execution_count": null,
                "source": source_to_lines(ev.get("code").and_then(Value::as_str).unwrap_or("")),
                "outputs": outs,
            }));
        }
        let doc = json!({
            "nbformat": 4,
            "nbformat_minor": 5,
            "metadata": {
                "kernelspec": { "display_name": "Python 3", "language": "python", "name": "python3" },
                "language_info": { "name": "python" },
            },
            "cells": cells,
        });
        let mut s = serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_owned());
        s.push('\n');
        s
    } else if lower.ends_with(".md") {
        let mut parts = vec![format!("# Colab Slide Session Log: `{name}`"), String::new()];
        for ev in &filtered {
            let ts = ev.get("timestamp").and_then(Value::as_str).unwrap_or("");
            let et = ev.get("event_type").and_then(Value::as_str).unwrap_or("event");
            parts.push(format!("## [{ts}] `{et}`"));
            if et == "execution" {
                parts.push("```python".to_owned());
                parts.push(ev.get("code").and_then(Value::as_str).unwrap_or("").trim_end().to_owned());
                parts.push("```".to_owned());
                if let Some(outs) = ev.get("outputs").and_then(Value::as_array) {
                    for out in outs {
                        match out.get("output_type").and_then(Value::as_str) {
                            Some("stream") => {
                                parts.push("```text".to_owned());
                                parts.push(source_to_str(out.get("text")).trim_end().to_owned());
                                parts.push("```".to_owned());
                            }
                            Some("error") => {
                                let tb: String = out
                                    .get("traceback")
                                    .and_then(Value::as_array)
                                    .map(|a| a.iter().filter_map(Value::as_str).collect::<String>())
                                    .unwrap_or_default();
                                let msg = if tb.is_empty() {
                                    format!(
                                        "{}: {}",
                                        out.get("ename").and_then(Value::as_str).unwrap_or("Error"),
                                        out.get("evalue").and_then(Value::as_str).unwrap_or("")
                                    )
                                } else {
                                    tb
                                };
                                parts.push("```text".to_owned());
                                parts.push(msg.trim_end().to_owned());
                                parts.push("```".to_owned());
                            }
                            _ => {}
                        }
                    }
                }
            } else {
                parts.push("```json".to_owned());
                parts.push(serde_json::to_string_pretty(ev).unwrap_or_default());
                parts.push("```".to_owned());
            }
            parts.push(String::new());
        }
        parts.join("\n")
    } else {
        let mut s = String::new();
        for ev in &filtered {
            let ts = ev.get("timestamp").and_then(Value::as_str).unwrap_or("");
            let et = ev.get("event_type").and_then(Value::as_str).unwrap_or("event");
            s.push_str(&format!("[{ts}] {et}: {}\n", serde_json::to_string(ev).unwrap_or_default()));
        }
        s
    };

    if let Err(e) = atomic_write_mode(&out_abs, content.as_bytes(), 0o600) {
        return json!({ "ok": false, "error": redact_secrets(&e.to_string()) });
    }
    json!({ "ok": true, "path": out_str, "count": filtered.len() })
}

