//! `.ipynb` v4 output and cell conversion, parsing, and canonical serialization.

use super::short_hex;
use serde_json::{json, Map, Value};

pub(super) fn source_to_str(src: Option<&Value>) -> String {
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

pub(super) fn source_to_lines(src: &str) -> Vec<Value> {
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

pub(super) fn nb_outputs_to_ui(outputs: &[Value]) -> Vec<Value> {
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

pub(super) fn ui_outputs_to_nb(outputs: &[Value]) -> Vec<Value> {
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

