//! Pure-Rust `.ipynb` v4 parser/serializer, SHA-256 optimistic lock, and session log export.

use crate::types::{abs_expand_path, redact_secrets};
use orbit_agy::fs::atomic_write_mode;
use orbit_agy::sha256::sha256_hex;
use orbit_agy::time::now_nanos;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

static CELL_SEQ: AtomicU64 = AtomicU64::new(1);

fn short_hex() -> String {
    let seq = CELL_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = (now_nanos() & 0xffff_ffff) as u32;
    format!("{:04x}{:04x}", nanos & 0xffff, seq & 0xffff)
}

fn mtime_ms(path: &Path) -> u64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn source_to_str(src: Option<&Value>) -> String {
    match src {
        Some(Value::Array(arr)) => arr
            .iter()
            .map(|x| x.as_str().map(str::to_owned).unwrap_or_else(|| x.to_string()))
            .collect::<String>(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn source_to_lines(src: &str) -> Vec<Value> {
    if src.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in src.char_indices() {
        if ch == '\n' {
            lines.push(Value::String(src[start..=idx].to_owned()));
            start = idx + 1;
        }
    }
    if start < src.len() {
        lines.push(Value::String(src[start..].to_owned()));
    }
    lines
}

pub fn to_nbformat_output(out: &Value) -> Option<Value> {
    let obj = out.as_object()?;
    let otype = obj.get("output_type").and_then(Value::as_str).unwrap_or("");
    if otype == "stream" {
        return Some(json!({
            "output_type": "stream",
            "name": obj.get("name").and_then(Value::as_str).unwrap_or("stdout"),
            "text": source_to_lines(&source_to_str(obj.get("text"))),
        }));
    }
    if otype == "error" {
        return Some(json!({
            "output_type": "error",
            "ename": obj.get("ename").and_then(Value::as_str).unwrap_or("Error"),
            "evalue": obj.get("evalue").and_then(Value::as_str).unwrap_or(""),
            "traceback": obj.get("traceback").cloned().unwrap_or_else(|| json!([])),
        }));
    }
    if let Some(data) = obj.get("data").filter(|v| v.is_object()) {
        let kind = if matches!(otype, "display_data" | "execute_result") {
            otype
        } else {
            "display_data"
        };
        let mut node = json!({
            "output_type": kind,
            "data": data,
            "metadata": obj.get("metadata").cloned().unwrap_or_else(|| json!({})),
        });
        if kind == "execute_result" {
            node["execution_count"] = obj.get("execution_count").cloned().unwrap_or(Value::Null);
        }
        return Some(node);
    }
    None
}

fn nb_outputs_to_ui(outputs: &[Value]) -> Vec<Value> {
    let mut ui = Vec::new();
    for o in outputs {
        let Some(obj) = o.as_object() else {
            continue;
        };
        let otype = obj
            .get("output_type")
            .or_else(|| obj.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if otype == "stream" {
            ui.push(json!({
                "type": "stream",
                "name": obj.get("name").and_then(Value::as_str).unwrap_or("stdout"),
                "text": source_to_str(obj.get("text")),
            }));
        } else if otype == "error" {
            let tb: Vec<Value> = obj
                .get("traceback")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|x| Value::String(x.as_str().map(str::to_owned).unwrap_or_else(|| x.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            ui.push(json!({
                "type": "error",
                "ename": obj.get("ename").and_then(Value::as_str).unwrap_or("Error"),
                "evalue": obj.get("evalue").and_then(Value::as_str).unwrap_or(""),
                "traceback": tb,
            }));
        } else if let Some(data) = obj.get("data").and_then(Value::as_object) {
            let mut entry = Map::new();
            entry.insert("type".to_owned(), json!("display_data"));
            if let Some(tp) = data.get("text/plain") {
                entry.insert("text".to_owned(), json!(source_to_str(Some(tp))));
            }
            for mime in ["image/png", "image/jpeg"] {
                if let Some(img) = data.get(mime) {
                    let clean = source_to_str(Some(img)).trim().to_owned();
                    if !clean.is_empty() {
                        entry.insert("imageMime".to_owned(), json!(mime));
                        entry.insert("imageData".to_owned(), json!(clean));
                        break;
                    }
                }
            }
            if entry.contains_key("text") || entry.contains_key("imageData") {
                ui.push(Value::Object(entry));
            }
        } else if otype == "display_data" {
            ui.push(o.clone());
        }
    }
    ui
}

fn ui_outputs_to_nb(outputs: &[Value]) -> Vec<Value> {
    let mut nb_outs = Vec::new();
    for o in outputs {
        let Some(obj) = o.as_object() else {
            continue;
        };
        let otype = obj
            .get("type")
            .or_else(|| obj.get("output_type"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if otype == "stream" {
            nb_outs.push(json!({
                "output_type": "stream",
                "name": obj.get("name").and_then(Value::as_str).unwrap_or("stdout"),
                "text": source_to_lines(&source_to_str(obj.get("text"))),
            }));
        } else if otype == "error" {
            let tb: Vec<Value> = obj
                .get("traceback")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|x| Value::String(x.as_str().map(str::to_owned).unwrap_or_else(|| x.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            nb_outs.push(json!({
                "output_type": "error",
                "ename": obj.get("ename").and_then(Value::as_str).unwrap_or("Error"),
                "evalue": obj.get("evalue").and_then(Value::as_str).unwrap_or(""),
                "traceback": tb,
            }));
        } else if otype == "display_data" {
            let mut data = Map::new();
            if let Some(t) = obj.get("text").filter(|v| !v.is_null()) {
                data.insert("text/plain".to_owned(), Value::Array(source_to_lines(&source_to_str(Some(t)))));
            }
            if let (Some(mime), Some(img)) = (
                obj.get("imageMime").and_then(Value::as_str),
                obj.get("imageData").and_then(Value::as_str),
            ) {
                data.insert(mime.to_owned(), json!(img));
            }
            if !data.is_empty() {
                nb_outs.push(json!({
                    "output_type": "display_data",
                    "data": Value::Object(data),
                    "metadata": {},
                }));
            }
        } else if obj.contains_key("output_type") {
            nb_outs.push(o.clone());
        }
    }
    nb_outs
}

pub fn parse_ipynb_text(raw_text: &str) -> Result<Value, String> {
    let doc: Value = serde_json::from_str(raw_text).map_err(|e| format!("Invalid notebook JSON: {e}"))?;
    let obj = doc.as_object().ok_or("Invalid notebook JSON root.")?;
    let cells_raw = obj.get("cells").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut cells = Vec::with_capacity(cells_raw.len());
    for raw in &cells_raw {
        let Some(c) = raw.as_object() else {
            continue;
        };
        let raw_type = c
            .get("cell_type")
            .or_else(|| c.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("code");
        let ctype = if matches!(raw_type, "code" | "markdown" | "raw") {
            raw_type
        } else {
            "code"
        };
        let cid = c
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("cell-{}", short_hex()));
        let meta = c.get("metadata").filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}));
        let collapsed = meta
            .get("colab_slide_collapsed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut cell = Map::new();
        cell.insert("id".to_owned(), json!(cid));
        cell.insert("type".to_owned(), json!(ctype));
        cell.insert("source".to_owned(), json!(source_to_str(c.get("source"))));
        cell.insert("metadata".to_owned(), meta);
        cell.insert("collapsed".to_owned(), json!(collapsed));
        if ctype == "code" {
            let ec = c
                .get("execution_count")
                .or_else(|| c.get("executionCount"))
                .and_then(Value::as_i64);
            cell.insert("executionCount".to_owned(), ec.map(Value::from).unwrap_or(Value::Null));
            let outs = c.get("outputs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            cell.insert("outputs".to_owned(), Value::Array(nb_outputs_to_ui(outs)));
        }
        cells.push(Value::Object(cell));
    }
    Ok(json!({
        "nbformat": obj.get("nbformat").and_then(Value::as_i64).unwrap_or(4),
        "nbformatMinor": obj.get("nbformat_minor").and_then(Value::as_i64).unwrap_or(5),
        "metadata": obj.get("metadata").filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({})),
        "cells": cells,
    }))
}

pub fn serialize_ipynb(nb: &Value) -> String {
    let empty_arr = Vec::new();
    let cells_raw = nb.get("cells").and_then(Value::as_array).unwrap_or(&empty_arr);
    let mut cells_out = Vec::with_capacity(cells_raw.len());
    for c in cells_raw {
        let Some(obj) = c.as_object() else {
            continue;
        };
        let raw_type = obj.get("type").and_then(Value::as_str).unwrap_or("code");
        let ctype = if matches!(raw_type, "code" | "markdown" | "raw") {
            raw_type
        } else {
            "code"
        };
        let mut meta = obj.get("metadata").and_then(Value::as_object).cloned().unwrap_or_default();
        if obj.get("collapsed").and_then(Value::as_bool) == Some(true) {
            meta.insert("colab_slide_collapsed".to_owned(), json!(true));
        } else {
            meta.remove("colab_slide_collapsed");
        }
        let cid = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("cell-{}", short_hex()));
        let mut node = Map::new();
        node.insert("cell_type".to_owned(), json!(ctype));
        node.insert("id".to_owned(), json!(cid));
        node.insert("metadata".to_owned(), Value::Object(meta));
        node.insert("source".to_owned(), Value::Array(source_to_lines(&source_to_str(obj.get("source")))));
        if ctype == "code" {
            let ec = obj.get("executionCount").and_then(Value::as_i64);
            node.insert("execution_count".to_owned(), ec.map(Value::from).unwrap_or(Value::Null));
            let outs = obj.get("outputs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            node.insert("outputs".to_owned(), Value::Array(ui_outputs_to_nb(outs)));
        }
        cells_out.push(Value::Object(node));
    }
    let metadata = nb.get("metadata").filter(|v| v.is_object()).cloned().unwrap_or_else(|| {
        json!({
            "kernelspec": { "display_name": "Python 3", "language": "python", "name": "python3" },
            "language_info": { "name": "python" },
        })
    });
    let doc = json!({
        "nbformat": 4,
        "nbformat_minor": 5,
        "metadata": metadata,
        "cells": cells_out,
    });
    let mut s = serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_owned());
    s.push('\n');
    s
}

pub fn default_scratch_nb(session_name: &str) -> Value {
    json!({
        "nbformat": 4,
        "nbformatMinor": 5,
        "metadata": {
            "kernelspec": { "display_name": "Python 3", "language": "python", "name": "python3" },
            "language_info": { "name": "python" },
        },
        "cells": [
            {
                "id": format!("cell-{}", short_hex()),
                "type": "markdown",
                "source": format!("# Colab Slide · `{session_name}`\n\nEdit cells, run individually, or bind any local/remote `.ipynb` file."),
                "metadata": {},
                "collapsed": false,
            },
            {
                "id": format!("cell-{}", short_hex()),
                "type": "code",
                "source": "import sys, platform\nprint(sys.version)\nprint(platform.platform())",
                "metadata": {},
                "collapsed": false,
                "executionCount": null,
                "outputs": [],
            },
        ],
    })
}

pub fn read_local_notebook(path: &str, create_if_missing: bool, session_name: &str) -> Value {
    let abs_path = abs_expand_path(path);
    let abs_str = abs_path.to_string_lossy().into_owned();
    if !abs_path.is_file() {
        if create_if_missing {
            let nb = default_scratch_nb(session_name);
            let text = serialize_ipynb(&nb);
            if let Err(e) = atomic_write_mode(&abs_path, text.as_bytes(), 0o600) {
                return json!({ "ok": false, "error": redact_secrets(&e.to_string()) });
            }
            return json!({
                "ok": true,
                "location": "local",
                "path": abs_str,
                "hash": sha256_hex(text.as_bytes()),
                "mtimeMs": mtime_ms(&abs_path),
                "notebook": nb,
            });
        }
        return json!({ "ok": false, "error": format!("Notebook file not found: {abs_str}") });
    }
    match fs::read_to_string(&abs_path) {
        Ok(raw) => match parse_ipynb_text(&raw) {
            Ok(nb) => json!({
                "ok": true,
                "location": "local",
                "path": abs_str,
                "hash": sha256_hex(raw.as_bytes()),
                "mtimeMs": mtime_ms(&abs_path),
                "notebook": nb,
            }),
            Err(e) => json!({ "ok": false, "error": redact_secrets(&e) }),
        },
        Err(e) => json!({ "ok": false, "error": redact_secrets(&e.to_string()) }),
    }
}

pub fn write_local_notebook(
    path: &str,
    notebook: &Value,
    expected_hash: Option<&str>,
    force: bool,
) -> Value {
    let abs_path = abs_expand_path(path);
    let abs_str = abs_path.to_string_lossy().into_owned();
    if !force {
        if let Some(exp) = expected_hash.filter(|s| !s.is_empty()) {
            if abs_path.is_file() {
                if let Ok(disk_raw) = fs::read_to_string(&abs_path) {
                    let disk_hash = sha256_hex(disk_raw.as_bytes());
                    if disk_hash != exp {
                        let disk_nb = parse_ipynb_text(&disk_raw).unwrap_or(Value::Null);
                        return json!({
                            "ok": false,
                            "conflict": true,
                            "location": "local",
                            "path": abs_str,
                            "diskHash": disk_hash,
                            "diskMtimeMs": mtime_ms(&abs_path),
                            "diskNotebook": disk_nb,
                            "error": "Notebook changed on disk since last load.",
                        });
                    }
                }
            }
        }
    }
    let text = serialize_ipynb(notebook);
    if let Err(e) = atomic_write_mode(&abs_path, text.as_bytes(), 0o600) {
        return json!({ "ok": false, "error": redact_secrets(&e.to_string()) });
    }
    json!({
        "ok": true,
        "location": "local",
        "path": abs_str,
        "hash": sha256_hex(text.as_bytes()),
        "mtimeMs": mtime_ms(&abs_path),
    })
}

pub fn extract_title(src: &str, fallback_idx: usize) -> String {
    for line in src.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix('#') {
            let rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix("@title") {
                if after.starts_with(char::is_whitespace) {
                    let title = after.trim();
                    if !title.is_empty() {
                        return title.to_owned();
                    }
                }
            }
        }
    }
    format!("cell-{}", fallback_idx + 1)
}

pub fn apply_cell_outputs_and_write(
    raw_ipynb_path: &Path,
    cell_outputs: &[Value],
) -> Result<String, String> {
    let raw = fs::read_to_string(raw_ipynb_path).map_err(|e| e.to_string())?;
    let mut doc: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if let Some(cells) = doc.get_mut("cells").and_then(Value::as_array_mut) {
        for item in cell_outputs {
            let Some(idx) = item.get("cellIndex").and_then(Value::as_u64).map(|i| i as usize) else {
                continue;
            };
            let Some(cell) = cells.get_mut(idx).and_then(Value::as_object_mut) else {
                continue;
            };
            let outs: Vec<Value> = item
                .get("outputs")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(to_nbformat_output).collect())
                .unwrap_or_default();
            cell.insert("outputs".to_owned(), Value::Array(outs));
        }
    }
    let stem = raw_ipynb_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("notebook");
    let out_path = raw_ipynb_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("{stem}_output.ipynb"));
    let mut text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
    text.push('\n');
    atomic_write_mode(&out_path, text.as_bytes(), 0o600).map_err(|e| e.to_string())?;
    Ok(out_path.to_string_lossy().into_owned())
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optimistic_lock_detects_external_edits() {
        let dir = std::env::temp_dir().join(format!(
            "colab-slide-nb-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        let path = dir.join("demo.ipynb");
        let p_str = path.to_string_lossy().into_owned();

        let opened = read_local_notebook(&p_str, true, "s1");
        assert_eq!(opened["ok"], true);
        let h1 = opened["hash"].as_str().unwrap().to_owned();

        // Simulate external edit
        fs::write(&path, r#"{"nbformat":4,"nbformat_minor":5,"metadata":{},"cells":[]}"#).unwrap();

        let conflict = write_local_notebook(&p_str, &opened["notebook"], Some(&h1), false);
        assert_eq!(conflict["ok"], false);
        assert_eq!(conflict["conflict"], true);

        let forced = write_local_notebook(&p_str, &opened["notebook"], Some(&h1), true);
        assert_eq!(forced["ok"], true);

        assert_eq!(extract_title("# @title Train Step\nprint(1)", 0), "Train Step");
        assert_eq!(extract_title("print(1)", 2), "cell-3");

        let _ = fs::remove_dir_all(&dir);
    }
}
