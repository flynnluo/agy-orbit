//! Shared helpers for pi-slice: IDs, timestamps, ANSI stripping, usage math, speed metrics, timed commands.

use crate::types::{ChatItem, UsageTotals};
pub use orbit_agy::time::now_ms;
use orbit_agy::time::now_nanos;
use serde_json::Value;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MAX_TOOL_OUTPUT_CHARS: usize = 24_000;
const MIN_STREAM_DECODE_MS: i64 = 300;
const HIDDEN_OUTPUT_BURST_RATIO: f64 = 2.2;

static ID_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn gen_id() -> String {
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = now_nanos() as u64;
    let pid = std::process::id();
    format!("{:08x}-{:04x}-{:04x}-{:012x}", pid, (seq >> 16) & 0xffff, seq & 0xffff, nanos & 0xffff_ffff_ffff)
}

pub fn round_1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn extract_text_from_content(content: Option<&Value>) -> String {
    let Some(content) = content else {
        return String::new();
    };
    if let Some(s) = content.as_str() {
        return s.to_owned();
    }
    let Some(arr) = content.as_array() else {
        return String::new();
    };
    let mut parts = Vec::new();
    for block in arr {
        let Some(obj) = block.as_object() else {
            continue;
        };
        match obj.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = obj.get("text").and_then(Value::as_str) {
                    parts.push(t.to_owned());
                }
            }
            Some("image") => {
                let mime = obj.get("mimeType").and_then(Value::as_str).unwrap_or("image");
                parts.push(format!("[image: {mime}]"));
            }
            _ => {}
        }
    }
    parts.join("\n")
}

pub fn extract_latest_assistant_text(items: &[ChatItem]) -> String {
    for it in items.iter().rev() {
        if it.kind != "assistant" {
            continue;
        }
        if let Some(blocks) = &it.blocks {
            let txt: Vec<&str> = blocks
                .iter()
                .filter(|b| b.block_type == "text")
                .filter_map(|b| b.text.as_deref())
                .filter(|t| !t.trim().is_empty())
                .collect();
            if !txt.is_empty() {
                return txt.join("\n").trim().to_owned();
            }
        }
        if let Some(err) = &it.error_message {
            if !err.is_empty() {
                return format!("Error: {err}");
            }
        }
    }
    String::new()
}

const TOOL_FILE_PATH_KEYS: &[&str] = &["path", "Path", "file_path", "filePath", "file"];

fn looks_like_uri_scheme(s: &str) -> bool {
    if let Some(idx) = s.find("://") {
        let prefix = &s[..idx];
        return !prefix.is_empty()
            && prefix.as_bytes()[0].is_ascii_alphabetic()
            && prefix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'.' || b == b'-');
    }
    false
}

pub fn extract_tool_file_path(args: Option<&Value>) -> Option<String> {
    let obj = args?.as_object()?;
    for key in TOOL_FILE_PATH_KEYS {
        if let Some(val) = obj.get(*key).and_then(Value::as_str) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && !looks_like_uri_scheme(trimmed) {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

pub fn resolve_posix_path(base_dir: &str, raw_path: &str) -> String {
    let input = raw_path.trim();
    if input.is_empty() {
        return base_dir.to_owned();
    }
    let joined = if input.starts_with('/') {
        input.to_owned()
    } else {
        format!("{}/{input}", base_dir.trim_end_matches('/'))
    };
    let is_abs = joined.starts_with('/');
    let mut resolved: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if let Some(last) = resolved.last() {
                if *last != ".." {
                    resolved.pop();
                    continue;
                }
            }
            if !is_abs {
                resolved.push("..");
            }
            continue;
        }
        resolved.push(seg);
    }
    let out = resolved.join("/");
    if is_abs {
        format!("/{out}")
    } else if out.is_empty() {
        ".".to_owned()
    } else {
        out
    }
}

pub struct TurnSpeed {
    pub decode_ms: i64,
    pub e2e_ms: i64,
    pub decode_tps: f64,
    pub e2e_tps: f64,
    pub ttft_ms: Option<i64>,
}

pub fn compute_turn_speed(
    output_tokens: f64,
    est_streamed_tokens: f64,
    started_at: i64,
    first_token_at: Option<i64>,
    request_at: Option<i64>,
    ended_at: i64,
) -> TurnSpeed {
    let e2e_base = request_at.map_or(started_at, |r| r.min(started_at));
    let e2e_ms = (ended_at - e2e_base).max(1);
    let full_gen_ms = (ended_at - started_at).max(1);
    let raw_decode_ms = first_token_at.map_or(0, |f| ended_at - f);

    let is_burst = first_token_at.is_none() || raw_decode_ms < MIN_STREAM_DECODE_MS;
    let has_hidden_burst = if est_streamed_tokens > 0.0 {
        output_tokens > est_streamed_tokens * HIDDEN_OUTPUT_BURST_RATIO
    } else {
        output_tokens > 0.0
    };
    let decode_ms = if is_burst || has_hidden_burst {
        full_gen_ms
    } else {
        raw_decode_ms
    };
    let ttft_base = request_at.unwrap_or(started_at);
    let ttft_ms = first_token_at.map(|f| (f - ttft_base).max(0));

    TurnSpeed {
        decode_ms,
        e2e_ms,
        decode_tps: round_1(output_tokens / (decode_ms as f64 / 1000.0)),
        e2e_tps: round_1(output_tokens / (e2e_ms as f64 / 1000.0)),
        ttft_ms,
    }
}

pub fn add_usage_to_totals(target: &mut UsageTotals, raw: Option<&Value>) {
    let Some(obj) = raw.and_then(Value::as_object) else {
        return;
    };
    if let Some(n) = obj.get("input").and_then(Value::as_f64) {
        target.input += n;
    }
    if let Some(n) = obj.get("output").and_then(Value::as_f64) {
        target.output += n;
    }
    if let Some(n) = obj.get("cacheRead").and_then(Value::as_f64) {
        target.cache_read += n;
    }
    if let Some(n) = obj.get("cacheWrite").and_then(Value::as_f64) {
        target.cache_write += n;
    }
    if let Some(n) = obj.get("totalTokens").and_then(Value::as_f64) {
        target.total_tokens += n;
    }
    match obj.get("cost") {
        Some(Value::Number(n)) => {
            if let Some(c) = n.as_f64() {
                target.cost_total += c;
            }
        }
        Some(Value::Object(cobj)) => {
            if let Some(c) = cobj.get("total").and_then(Value::as_f64) {
                target.cost_total += c;
            }
        }
        _ => {}
    }
}

pub fn diff_usage(end: &UsageTotals, start: &UsageTotals) -> UsageTotals {
    UsageTotals {
        input: (end.input - start.input).max(0.0),
        output: (end.output - start.output).max(0.0),
        cache_read: (end.cache_read - start.cache_read).max(0.0),
        cache_write: (end.cache_write - start.cache_write).max(0.0),
        total_tokens: (end.total_tokens - start.total_tokens).max(0.0),
        cost_total: (end.cost_total - start.cost_total).max(0.0),
    }
}

pub fn truncate_text(text: &str, limit: usize) -> (String, bool) {
    let char_count = text.chars().count();
    if char_count <= limit {
        return (text.to_owned(), false);
    }
    let head: String = text.chars().take(limit).collect();
    let dropped = char_count - limit;
    (format!("{head}\n... [truncated {dropped} chars]"), true)
}

pub fn strip_ansi(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'[') {
            i += 2;
            while i < bytes.len() && matches!(bytes[i], 0x30..=0x3f) {
                i += 1;
            }
            while i < bytes.len() && matches!(bytes[i], 0x20..=0x2f) {
                i += 1;
            }
            if i < bytes.len() && matches!(bytes[i], 0x40..=0x7e) {
                i += 1;
            }
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn estimate_delta_tokens(text: &str) -> f64 {
    let mut ascii = 0.0f64;
    let mut non_ascii = 0.0f64;
    for ch in text.chars() {
        if (ch as u32) < 128 {
            ascii += 1.0;
        } else {
            non_ascii += 1.0;
        }
    }
    ascii / 4.0 + non_ascii / 1.5
}

pub fn extract_context_tokens(raw: Option<&Value>) -> u64 {
    let Some(obj) = raw.and_then(Value::as_object) else {
        return 0;
    };
    let num = |k: &str| obj.get(k).and_then(Value::as_f64).unwrap_or(0.0).max(0.0);
    let prompt_side = num("input") + num("cacheRead") + num("cacheWrite");
    if prompt_side > 0.0 {
        return prompt_side.round() as u64;
    }
    num("totalTokens").round() as u64
}

pub fn extract_result_text(result: Option<&Value>) -> String {
    let Some(r) = result else {
        return String::new();
    };
    if let Some(obj) = r.as_object() {
        let from_content = extract_text_from_content(obj.get("content"));
        if !from_content.is_empty() {
            return from_content;
        }
    }
    serde_json::to_string_pretty(r).unwrap_or_else(|_| r.to_string())
}

pub struct CmdOutput {
    pub success: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

fn read_bounded<R: Read>(mut reader: R, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let keep = max_bytes.saturating_sub(out.len()).min(n);
                if keep > 0 {
                    out.extend_from_slice(&buf[..keep]);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    out
}

pub fn run_cmd_with_timeout(
    mut cmd: Command,
    timeout_ms: u64,
    max_bytes: usize,
) -> Result<CmdOutput, String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("spawn failed: {e}"))?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_h = thread::spawn(move || stdout_pipe.map_or_else(Vec::new, |p| read_bounded(p, max_bytes)));
    let err_h = thread::spawn(move || stderr_pipe.map_or_else(Vec::new, |p| read_bounded(p, max_bytes)));

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_h.join();
                    let _ = err_h.join();
                    return Err(format!("command timed out after {timeout_ms}ms"));
                }
                thread::sleep(Duration::from_millis(12));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_h.join();
                let _ = err_h.join();
                return Err(format!("wait failed: {e}"));
            }
        }
    };

    let stdout = out_h.join().unwrap_or_default();
    let stderr = err_h.join().unwrap_or_default();
    Ok(CmdOutput {
        success: status.success(),
        stdout,
        stderr,
    })
}

pub fn kill_pid(pid: u32, sig: i32) {
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        if pid > 0 {
            unsafe {
                let _ = kill(pid as i32, sig);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, sig);
    }
}

pub const SIGTERM_CODE: i32 = 15;
pub const SIGKILL_CODE: i32 = 9;
