//! Pure-Rust `.ipynb` v4 parser/serializer, SHA-256 optimistic lock, and session log export.

mod convert;
mod export;

pub use convert::{parse_ipynb_text, serialize_ipynb, to_nbformat_output};
pub use export::export_session_log_from_events;

use crate::types::{abs_expand_path, redact_secrets};
use orbit_agy::fs::atomic_write_mode;
use orbit_agy::sha256::sha256_hex;
use orbit_agy::time::now_nanos;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

static CELL_SEQ: AtomicU64 = AtomicU64::new(1);

pub(super) fn short_hex() -> String {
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
