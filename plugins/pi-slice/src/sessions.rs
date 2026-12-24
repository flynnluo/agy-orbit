//! Historical session JSONL discovery, safe path enforcement, caching, and v2 tree loader.

use crate::shared::{add_usage_to_totals, extract_context_tokens, extract_text_from_content, truncate_text, MAX_TOOL_OUTPUT_CHARS};
use crate::types::{
    AssistantBlock, ChatItem, HistoricalSessionInfo, MessageOrigin, SessionStats, ToolItem,
    UsageTotals,
};
use orbit_agy::paths::{home_dir, proc_env};
use orbit_agy::time::{parse_ts_ms_f64, parse_ts_ms_str};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

const MAX_META_CACHE_ENTRIES: usize = 500;
const MAX_DIR_CACHE_ENTRIES: usize = 200;

struct CachedMeta {
    mtime_ms: i64,
    size: u64,
    info: HistoricalSessionInfo,
}

struct CachedDirList {
    mtime_ms: i64,
    files: Vec<String>,
}

struct SessionCaches {
    meta: HashMap<String, CachedMeta>,
    meta_order: VecDeque<String>,
    dirs: HashMap<String, CachedDirList>,
    dirs_order: VecDeque<String>,
}

fn caches() -> &'static Mutex<SessionCaches> {
    static C: OnceLock<Mutex<SessionCaches>> = OnceLock::new();
    C.get_or_init(|| {
        Mutex::new(SessionCaches {
            meta: HashMap::new(),
            meta_order: VecDeque::new(),
            dirs: HashMap::new(),
            dirs_order: VecDeque::new(),
        })
    })
}

fn bounded_insert<V>(map: &mut HashMap<String, V>, order: &mut VecDeque<String>, key: String, val: V, max: usize) {
    order.retain(|k| k != &key);
    order.push_back(key.clone());
    map.insert(key, val);
    while map.len() > max {
        if let Some(old) = order.pop_front() {
            map.remove(&old);
        }
    }
}

pub fn get_sessions_root() -> PathBuf {
    if let Some(d) = proc_env("PI_SESSIONS_DIR") {
        return PathBuf::from(d);
    }
    if let Some(d) = proc_env("PI_CODING_AGENT_SESSION_DIR") {
        return PathBuf::from(d);
    }
    let base = proc_env("PI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".pi")
                .join("agent")
        });
    base.join("sessions")
}

pub fn assert_safe_session_path(file_path: &str) -> Result<String, String> {
    let root = get_sessions_root();
    let resolved_root = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
    let resolved_file = fs::canonicalize(Path::new(file_path))
        .map_err(|e| format!("Session file not found: {e}"))?;
    let root_str = resolved_root.to_string_lossy();
    let file_str = resolved_file.to_string_lossy();
    let prefix = if root_str.ends_with('/') {
        root_str.to_string()
    } else {
        format!("{root_str}/")
    };
    if !file_str.starts_with(&prefix) || !file_str.ends_with(".jsonl") {
        return Err(format!("Session path is outside {} or not a .jsonl file", root.display()));
    }
    Ok(file_str.into_owned())
}

pub fn delete_historical_session_file(file_path: &str) -> Result<(String, &'static str), String> {
    let safe = assert_safe_session_path(file_path)?;
    let method = if Command::new("/usr/bin/trash")
        .arg(&safe)
        .status()
        .is_ok_and(|s| s.success())
    {
        "trash"
    } else if Command::new("trash")
        .arg(&safe)
        .status()
        .is_ok_and(|s| s.success())
    {
        "trash"
    } else {
        fs::remove_file(&safe).map_err(|e| format!("Failed to delete {safe}: {e}"))?;
        "unlink"
    };
    if let Ok(mut g) = caches().lock() {
        g.meta.remove(&safe);
        g.meta.remove(file_path);
        g.meta_order.retain(|k| k != &safe && k != file_path);
    }
    Ok((safe, method))
}

fn parse_ts_ms(val: Option<&Value>, fallback: i64) -> i64 {
    match val {
        Some(Value::Number(n)) => n
            .as_f64()
            .and_then(|v| (v > 0.0).then_some(v))
            .and_then(|v| parse_ts_ms_f64(v, false))
            .unwrap_or(fallback),
        Some(Value::String(s)) => parse_ts_ms_str(s).unwrap_or(fallback),
        _ => fallback,
    }
}

struct ParsedBranch {
    session_id: String,
    cwd: String,
    session_timestamp: i64,
    active_branch: Vec<Value>,
    usage_totals: UsageTotals,
}

fn read_active_branch(file_path: &str, default_ts: i64, collect_usage: bool) -> Result<ParsedBranch, String> {
    let file = File::open(file_path).map_err(|e| format!("open failed: {e}"))?;
    let mut session_id = String::new();
    let mut cwd = String::new();
    let mut session_timestamp = default_ts;
    let mut entries: Vec<Value> = Vec::new();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let mut leaf_idx: Option<usize> = None;
    let mut usage_totals = UsageTotals::default();

    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(obj) = rec.as_object() else {
            continue;
        };
        match obj.get("type").and_then(Value::as_str) {
            Some("session") => {
                if let Some(id) = obj.get("id").and_then(Value::as_str) {
                    session_id = id.to_owned();
                }
                if let Some(c) = obj.get("cwd").and_then(Value::as_str) {
                    cwd = c.to_owned();
                }
                session_timestamp = parse_ts_ms(obj.get("timestamp"), session_timestamp);
            }
            Some("usage") => {
                if collect_usage {
                    add_usage_to_totals(&mut usage_totals, obj.get("usage"));
                }
            }
            _ => {
                let idx = entries.len();
                if let Some(id) = obj.get("id").and_then(Value::as_str) {
                    by_id.insert(id.to_owned(), idx);
                }
                entries.push(rec);
                leaf_idx = Some(idx);
            }
        }
    }

    let active_branch = match leaf_idx {
        Some(li)
            if entries[li].get("id").and_then(Value::as_str).is_some()
                && entries[li].as_object().is_some_and(|o| o.contains_key("parentId")) =>
        {
            let mut branch = Vec::new();
            let mut seen = HashSet::new();
            let mut cur = Some(li);
            while let Some(idx) = cur {
                let rec = &entries[idx];
                let id = rec.get("id").and_then(Value::as_str).unwrap_or("");
                if !id.is_empty() && !seen.insert(id.to_owned()) {
                    break;
                }
                branch.push(rec.clone());
                let pid = rec.get("parentId").and_then(Value::as_str);
                cur = pid.and_then(|p| by_id.get(p).copied());
            }
            branch.reverse();
            branch
        }
        _ => entries,
    };

    Ok(ParsedBranch {
        session_id,
        cwd,
        session_timestamp,
        active_branch,
        usage_totals,
    })
}

fn infer_session_id(file_path: &str) -> String {
    if let Some(idx) = file_path.rfind('_') {
        if let Some(stem) = file_path[idx + 1..].strip_suffix(".jsonl") {
            if !stem.is_empty() && !stem.contains('/') {
                return stem.to_owned();
            }
        }
    }
    file_path.to_owned()
}

fn scan_session_meta(file_path: &str, mtime_ms: i64, size: u64) -> Option<HistoricalSessionInfo> {
    if let Ok(mut g) = caches().lock() {
        if let Some(hit) = g.meta.get(file_path) {
            if hit.mtime_ms == mtime_ms && hit.size == size {
                let info = hit.info.clone();
                g.meta_order.retain(|k| k != file_path);
                g.meta_order.push_back(file_path.to_owned());
                return Some(info);
            }
        }
    }

    let parsed = read_active_branch(file_path, mtime_ms, false).ok()?;
    let mut session_id = parsed.session_id;
    let mut session_name = None;
    let mut model = None;
    let mut thinking_level = None;
    let mut first_user = String::new();
    let mut message_count = 0u64;

    for rec in &parsed.active_branch {
        let Some(obj) = rec.as_object() else {
            continue;
        };
        match obj.get("type").and_then(Value::as_str) {
            Some("session_info") => {
                session_name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            Some("model_change") => {
                if let (Some(p), Some(m)) = (
                    obj.get("provider").and_then(Value::as_str),
                    obj.get("modelId").and_then(Value::as_str),
                ) {
                    model = Some(format!("{p}/{m}"));
                }
            }
            Some("thinking_level_change") => {
                if let Some(lvl) = obj.get("thinkingLevel").and_then(Value::as_str) {
                    thinking_level = Some(lvl.to_owned());
                }
            }
            Some("message") => {
                let Some(msg) = obj.get("message").and_then(Value::as_object) else {
                    continue;
                };
                match msg.get("role").and_then(Value::as_str) {
                    Some("user") => {
                        message_count += 1;
                        if first_user.is_empty() {
                            let text = extract_text_from_content(msg.get("content"));
                            let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
                            if !clean.is_empty() {
                                first_user = clean.chars().take(120).collect();
                            }
                        }
                    }
                    Some("assistant") => {
                        message_count += 1;
                        if model.is_none() {
                            if let (Some(p), Some(m)) = (
                                msg.get("provider").and_then(Value::as_str),
                                msg.get("model").and_then(Value::as_str),
                            ) {
                                model = Some(format!("{p}/{m}"));
                            }
                        }
                        if thinking_level.is_none() {
                            if let Some(lvl) = msg.get("thinkingLevel").and_then(Value::as_str) {
                                thinking_level = Some(lvl.to_owned());
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    if session_id.is_empty() {
        session_id = infer_session_id(file_path);
    }
    let title = session_name
        .clone()
        .or_else(|| (!first_user.is_empty()).then_some(first_user))
        .unwrap_or_else(|| session_id.chars().take(16).collect());

    let info = HistoricalSessionInfo {
        file_path: file_path.to_owned(),
        session_id,
        cwd: parsed.cwd,
        timestamp: parsed.session_timestamp,
        mtime_ms,
        size,
        session_name,
        title,
        model,
        thinking_level,
        message_count,
        active_session_key: None,
    };

    if let Ok(mut g) = caches().lock() {
        let SessionCaches { meta, meta_order, .. } = &mut *g;
        bounded_insert(
            meta,
            meta_order,
            file_path.to_owned(),
            CachedMeta { mtime_ms, size, info: info.clone() },
            MAX_META_CACHE_ENTRIES,
        );
    }
    Some(info)
}

fn file_mtime_size(path: &Path) -> Option<(i64, u64)> {
    let m = fs::metadata(path).ok()?;
    let mtime_ms = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64);
    Some((mtime_ms, m.len()))
}

pub fn list_historical_sessions(
    limit: usize,
    active_by_file: &HashMap<String, String>,
) -> Vec<HistoricalSessionInfo> {
    let root = get_sessions_root();
    let Ok(rd) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut candidates: Vec<(String, i64, u64)> = Vec::new();

    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = ent.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        if meta.is_file() && name.ends_with(".jsonl") {
            candidates.push((path.to_string_lossy().into_owned(), mtime_ms, meta.len()));
            continue;
        }
        if !meta.is_dir() {
            continue;
        }
        let dir_key = path.to_string_lossy().into_owned();
        let files = {
            let cached = caches().lock().ok().and_then(|mut g| {
                if let Some(hit) = g.dirs.get(&dir_key) {
                    if hit.mtime_ms == mtime_ms {
                        let fs = hit.files.clone();
                        g.dirs_order.retain(|k| k != &dir_key);
                        g.dirs_order.push_back(dir_key.clone());
                        return Some(fs);
                    }
                }
                None
            });
            match cached {
                Some(fs) => fs,
                None => {
                    let Ok(sub_rd) = fs::read_dir(&path) else {
                        continue;
                    };
                    let list: Vec<String> = sub_rd
                        .flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .filter(|f| !f.starts_with('.') && f.ends_with(".jsonl"))
                        .collect();
                    if let Ok(mut g) = caches().lock() {
                        let SessionCaches { dirs, dirs_order, .. } = &mut *g;
                        bounded_insert(
                            dirs,
                            dirs_order,
                            dir_key.clone(),
                            CachedDirList { mtime_ms, files: list.clone() },
                            MAX_DIR_CACHE_ENTRIES,
                        );
                    }
                    list
                }
            }
        };
        for f in files {
            let full = path.join(f);
            if let Some((fm, fs_sz)) = file_mtime_size(&full) {
                if full.is_file() {
                    candidates.push((full.to_string_lossy().into_owned(), fm, fs_sz));
                }
            }
        }
    }

    candidates.sort_by(|a, b| b.1.cmp(&a.1));
    let cap = limit.clamp(1, 200);
    let mut out = Vec::new();
    for (fp, mtime_ms, size) in candidates.into_iter().take(cap) {
        if let Some(mut info) = scan_session_meta(&fp, mtime_ms, size) {
            info.active_session_key = active_by_file.get(&info.file_path).cloned();
            out.push(info);
        }
    }
    out
}

pub struct LoadedHistoricalSession {
    pub meta: HistoricalSessionInfo,
    pub items: Vec<ChatItem>,
    pub stats: SessionStats,
    pub context_tokens: u64,
    pub total_items: usize,
    pub truncated: bool,
}

pub fn load_historical_session(file_path: &str, max_items: usize) -> Result<LoadedHistoricalSession, String> {
    let safe_path = assert_safe_session_path(file_path)?;
    let (mtime_ms, size) = file_mtime_size(Path::new(&safe_path)).ok_or("stat failed")?;
    let parsed = read_active_branch(&safe_path, mtime_ms, true)?;

    let mut session_id = parsed.session_id;
    let mut usage_totals = parsed.usage_totals;
    let mut session_name = None;
    let mut model = None;
    let mut thinking_level = None;
    let mut first_user = String::new();
    let mut context_tokens = 0u64;

    let mut items: Vec<ChatItem> = Vec::new();
    let mut tool_idx_by_id: HashMap<String, usize> = HashMap::new();
    let mut turn_count = 0u64;
    let mut tool_count = 0u64;
    let mut tool_errors = 0u64;
    let mut msg_count = 0u64;
    let mut seq = 0u64;

    for rec in &parsed.active_branch {
        let Some(obj) = rec.as_object() else {
            continue;
        };
        let entry_ts = parse_ts_ms(obj.get("timestamp"), parsed.session_timestamp);
        match obj.get("type").and_then(Value::as_str) {
            Some("session_info") => {
                session_name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            Some("model_change") => {
                if let (Some(p), Some(m)) = (
                    obj.get("provider").and_then(Value::as_str),
                    obj.get("modelId").and_then(Value::as_str),
                ) {
                    model = Some(format!("{p}/{m}"));
                }
            }
            Some("thinking_level_change") => {
                if let Some(lvl) = obj.get("thinkingLevel").and_then(Value::as_str) {
                    thinking_level = Some(lvl.to_owned());
                }
            }
            Some("compaction") => {
                add_usage_to_totals(&mut usage_totals, obj.get("usage"));
                context_tokens = obj
                    .get("estimatedTokensAfter")
                    .and_then(Value::as_f64)
                    .filter(|n| *n >= 0.0)
                    .map_or(0, |n| n.round() as u64);
                seq += 1;
                items.push(ChatItem {
                    id: obj.get("id").and_then(Value::as_str).map_or_else(|| format!("cmp-{seq}"), str::to_owned),
                    kind: "compaction".to_owned(),
                    timestamp: entry_ts,
                    origin: None,
                    streaming: None,
                    text: obj.get("summary").and_then(Value::as_str).map(str::to_owned),
                    images: None,
                    blocks: None,
                    tool: None,
                    model: None,
                    thinking_level: None,
                    stop_reason: None,
                    usage: None,
                    error_message: None,
                    meta: Some(serde_json::json!({
                        "tokensBefore": obj.get("tokensBefore"),
                        "estimatedTokensAfter": obj.get("estimatedTokensAfter")
                    })),
                });
            }
            Some("branch_summary") => {
                add_usage_to_totals(&mut usage_totals, obj.get("usage"));
                seq += 1;
                items.push(ChatItem {
                    id: obj.get("id").and_then(Value::as_str).map_or_else(|| format!("bs-{seq}"), str::to_owned),
                    kind: "notice".to_owned(),
                    timestamp: entry_ts,
                    origin: None,
                    streaming: None,
                    text: Some(obj.get("summary").and_then(Value::as_str).unwrap_or("Branch summary").to_owned()),
                    images: None,
                    blocks: None,
                    tool: None,
                    model: None,
                    thinking_level: None,
                    stop_reason: None,
                    usage: None,
                    error_message: None,
                    meta: Some(serde_json::json!({"kind": "branch_summary"})),
                });
            }
            Some("custom_message") => {
                if obj.get("display").and_then(Value::as_bool) == Some(false) {
                    continue;
                }
                seq += 1;
                items.push(ChatItem {
                    id: obj.get("id").and_then(Value::as_str).map_or_else(|| format!("cm-{seq}"), str::to_owned),
                    kind: "notice".to_owned(),
                    timestamp: entry_ts,
                    origin: None,
                    streaming: None,
                    text: Some(extract_text_from_content(obj.get("content"))),
                    images: None,
                    blocks: None,
                    tool: None,
                    model: None,
                    thinking_level: None,
                    stop_reason: None,
                    usage: None,
                    error_message: None,
                    meta: Some(serde_json::json!({"customType": obj.get("customType")})),
                });
            }
            Some("message") => {
                let Some(msg) = obj.get("message").and_then(Value::as_object) else {
                    continue;
                };
                let msg_ts = parse_ts_ms(msg.get("timestamp"), entry_ts);
                match msg.get("role").and_then(Value::as_str) {
                    Some("user") => {
                        let text = extract_text_from_content(msg.get("content"));
                        if first_user.is_empty() && !text.trim().is_empty() {
                            first_user = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
                        }
                        msg_count += 1;
                        seq += 1;
                        items.push(ChatItem {
                            id: obj.get("id").and_then(Value::as_str).map_or_else(|| format!("u-{seq}"), str::to_owned),
                            kind: "user".to_owned(),
                            timestamp: msg_ts,
                            origin: Some(MessageOrigin::System),
                            streaming: None,
                            text: Some(text),
                            images: None,
                            blocks: None,
                            tool: None,
                            model: None,
                            thinking_level: None,
                            stop_reason: None,
                            usage: None,
                            error_message: None,
                            meta: None,
                        });
                    }
                    Some("assistant") => {
                        msg_count += 1;
                        turn_count += 1;
                        add_usage_to_totals(&mut usage_totals, msg.get("usage"));
                        let mctx = extract_context_tokens(msg.get("usage"));
                        if mctx > 0 {
                            context_tokens = mctx;
                        }
                        if let (Some(p), Some(m)) = (
                            msg.get("provider").and_then(Value::as_str),
                            msg.get("model").and_then(Value::as_str),
                        ) {
                            model = Some(format!("{p}/{m}"));
                        }
                        if let Some(lvl) = msg.get("thinkingLevel").and_then(Value::as_str) {
                            thinking_level = Some(lvl.to_owned());
                        }
                        let mut blocks = Vec::new();
                        let mut created_tool_ids = Vec::new();
                        if let Some(content) = msg.get("content").and_then(Value::as_array) {
                            for (idx, raw_bl) in content.iter().enumerate() {
                                let Some(b) = raw_bl.as_object() else {
                                    continue;
                                };
                                match b.get("type").and_then(Value::as_str) {
                                    Some("text") => {
                                        if let Some(t) = b.get("text").and_then(Value::as_str) {
                                            blocks.push(AssistantBlock {
                                                block_type: "text".to_owned(),
                                                content_index: idx as i64,
                                                text: Some(t.to_owned()),
                                                thinking: None,
                                                tool_call_id: None,
                                                tool_name: None,
                                                args_text: None,
                                                args: None,
                                            });
                                        }
                                    }
                                    Some("thinking") => {
                                        if let Some(th) = b.get("thinking").and_then(Value::as_str) {
                                            blocks.push(AssistantBlock {
                                                block_type: "thinking".to_owned(),
                                                content_index: idx as i64,
                                                text: None,
                                                thinking: Some(th.to_owned()),
                                                tool_call_id: None,
                                                tool_name: None,
                                                args_text: None,
                                                args: None,
                                            });
                                        }
                                    }
                                    Some("toolCall") => {
                                        let tc_id = b.get("id").and_then(Value::as_str).map_or_else(|| format!("tc-{seq}-{idx}"), str::to_owned);
                                        let tc_name = b.get("name").and_then(Value::as_str).unwrap_or("tool").to_owned();
                                        let args = b.get("arguments").cloned();
                                        blocks.push(AssistantBlock {
                                            block_type: "toolCall".to_owned(),
                                            content_index: idx as i64,
                                            text: None,
                                            thinking: None,
                                            tool_call_id: Some(tc_id.clone()),
                                            tool_name: Some(tc_name.clone()),
                                            args_text: None,
                                            args: args.clone(),
                                        });
                                        created_tool_ids.push(tc_id.clone());
                                        tool_count += 1;
                                        let titem = ChatItem {
                                            id: format!("tool-{tc_id}"),
                                            kind: "tool".to_owned(),
                                            timestamp: msg_ts,
                                            origin: None,
                                            streaming: None,
                                            text: None,
                                            images: None,
                                            blocks: None,
                                            tool: Some(ToolItem {
                                                tool_call_id: tc_id.clone(),
                                                tool_name: tc_name,
                                                args,
                                                status: "done".to_owned(),
                                                output_text: String::new(),
                                                truncated: None,
                                                duration_ms: None,
                                                started_at: msg_ts,
                                                ended_at: None,
                                            }),
                                            model: None,
                                            thinking_level: None,
                                            stop_reason: None,
                                            usage: None,
                                            error_message: None,
                                            meta: None,
                                        };
                                        tool_idx_by_id.insert(tc_id, items.len());
                                        items.push(titem);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        seq += 1;
                        let assistant_item = ChatItem {
                            id: obj.get("id").and_then(Value::as_str).map_or_else(|| format!("a-{seq}"), str::to_owned),
                            kind: "assistant".to_owned(),
                            timestamp: msg_ts,
                            origin: None,
                            streaming: None,
                            text: None,
                            images: None,
                            blocks: Some(blocks),
                            tool: None,
                            model: model.clone(),
                            thinking_level: thinking_level.clone(),
                            stop_reason: msg.get("stopReason").and_then(Value::as_str).map(str::to_owned),
                            usage: None,
                            error_message: msg.get("errorMessage").and_then(Value::as_str).map(str::to_owned),
                            meta: None,
                        };
                        if let Some(first_pos) = created_tool_ids.iter().filter_map(|id| tool_idx_by_id.get(id).copied()).min() {
                            items.insert(first_pos, assistant_item);
                            for v in tool_idx_by_id.values_mut() {
                                if *v >= first_pos {
                                    *v += 1;
                                }
                            }
                        } else {
                            items.push(assistant_item);
                        }
                    }
                    Some("toolResult") => {
                        seq += 1;
                        let tc_id = msg.get("toolCallId").and_then(Value::as_str).map_or_else(|| format!("tr-{seq}"), str::to_owned);
                        let tc_name = msg.get("toolName").and_then(Value::as_str).unwrap_or("tool").to_owned();
                        let is_err = msg.get("isError").and_then(Value::as_bool).unwrap_or(false);
                        if is_err {
                            tool_errors += 1;
                        }
                        let (out_txt, truncated) = truncate_text(&extract_text_from_content(msg.get("content")), MAX_TOOL_OUTPUT_CHARS);
                        if let Some(&pos) = tool_idx_by_id.get(&tc_id) {
                            if let Some(tool) = items[pos].tool.as_mut() {
                                tool.status = if is_err { "error" } else { "done" }.to_owned();
                                tool.output_text = out_txt;
                                tool.truncated = Some(truncated);
                                tool.ended_at = Some(msg_ts);
                            }
                        } else {
                            tool_count += 1;
                            let pos = items.len();
                            items.push(ChatItem {
                                id: format!("tool-{tc_id}"),
                                kind: "tool".to_owned(),
                                timestamp: msg_ts,
                                origin: None,
                                streaming: None,
                                text: None,
                                images: None,
                                blocks: None,
                                tool: Some(ToolItem {
                                    tool_call_id: tc_id.clone(),
                                    tool_name: tc_name,
                                    args: None,
                                    status: if is_err { "error" } else { "done" }.to_owned(),
                                    output_text: out_txt,
                                    truncated: Some(truncated),
                                    duration_ms: None,
                                    started_at: msg_ts,
                                    ended_at: Some(msg_ts),
                                }),
                                model: None,
                                thinking_level: None,
                                stop_reason: None,
                                usage: None,
                                error_message: None,
                                meta: None,
                            });
                            tool_idx_by_id.insert(tc_id, pos);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    if session_id.is_empty() {
        session_id = infer_session_id(&safe_path);
    }
    let total_items = items.len();
    let truncated = total_items > max_items;
    let sliced = if truncated {
        items.split_off(total_items - max_items)
    } else {
        items
    };
    let title = session_name
        .clone()
        .or_else(|| (!first_user.is_empty()).then_some(first_user))
        .unwrap_or_else(|| session_id.chars().take(16).collect());

    Ok(LoadedHistoricalSession {
        meta: HistoricalSessionInfo {
            file_path: safe_path,
            session_id,
            cwd: parsed.cwd,
            timestamp: parsed.session_timestamp,
            mtime_ms,
            size,
            session_name,
            title,
            model,
            thinking_level,
            message_count: msg_count,
            active_session_key: None,
        },
        items: sliced,
        stats: SessionStats {
            input: usage_totals.input,
            output: usage_totals.output,
            cache_read: usage_totals.cache_read,
            cache_write: usage_totals.cache_write,
            total_tokens: usage_totals.total_tokens,
            cost_total: usage_totals.cost_total,
            turn_count,
            tool_count,
            tool_errors,
            ..Default::default()
        },
        context_tokens,
        total_items,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_agy::time::now_nanos;
    use serde_json::json;

    #[test]
    fn loads_v2_tree_branch_and_rejects_traversal() {
        let dir = std::env::temp_dir().join(format!("pi-slice-sess-{}-{}", std::process::id(), now_nanos()));
        let sub = dir.join("proj");
        fs::create_dir_all(&sub).unwrap();
        let file = sub.join("2026_abc123.jsonl");
        let content = [
            json!({"type":"session","id":"s1","cwd":"/tmp/proj","timestamp":"2026-12-20T00:00:00Z"}),
            json!({"type":"message","id":"u1","parentId":null,"message":{"role":"user","content":"first"}}),
            json!({"type":"message","id":"a-dead","parentId":"u1","message":{"role":"assistant","content":[{"type":"text","text":"dead branch"}]}}),
            json!({"type":"message","id":"a-live","parentId":"u1","message":{"role":"assistant","provider":"anthropic","model":"claude-4","content":[{"type":"text","text":"live"},{"type":"toolCall","id":"tc1","name":"read","arguments":{"path":"a.rs"}}],"usage":{"input":100,"output":20,"totalTokens":120}}}),
            json!({"type":"message","id":"tr1","parentId":"a-live","message":{"role":"toolResult","toolCallId":"tc1","toolName":"read","content":"fn main() {}","isError":false}}),
        ]
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n");
        fs::write(&file, format!("{content}\n")).unwrap();

        std::env::set_var("PI_SESSIONS_DIR", &dir);
        let list = list_historical_sessions(20, &HashMap::new());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].message_count, 2);

        let loaded = load_historical_session(file.to_str().unwrap(), 50).unwrap();
        assert_eq!(loaded.items.len(), 3); // user, assistant (inserted before tool), tool
        assert_eq!(loaded.items[1].kind, "assistant");
        assert_eq!(loaded.items[2].kind, "tool");
        assert_eq!(loaded.items[2].tool.as_ref().unwrap().output_text, "fn main() {}");

        let traversal = dir.join("../etc/passwd.jsonl");
        assert!(assert_safe_session_path(traversal.to_str().unwrap()).is_err());

        std::env::remove_var("PI_SESSIONS_DIR");
        let _ = fs::remove_dir_all(&dir);
    }
}
