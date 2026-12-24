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

pub(super) const MAX_META_CACHE_ENTRIES: usize = 500;
pub(super) const MAX_DIR_CACHE_ENTRIES: usize = 200;

pub(super) struct CachedMeta {
    pub(super) mtime_ms: i64,
    pub(super) size: u64,
    pub(super) info: HistoricalSessionInfo,
}

pub(super) struct CachedDirList {
    pub(super) mtime_ms: i64,
    pub(super) files: Vec<String>,
}

pub(super) struct SessionCaches {
    pub(super) meta: HashMap<String, CachedMeta>,
    pub(super) meta_order: VecDeque<String>,
    pub(super) dirs: HashMap<String, CachedDirList>,
    pub(super) dirs_order: VecDeque<String>,
}

pub(super) fn caches() -> &'static Mutex<SessionCaches> {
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

pub(super) fn bounded_insert<V>(map: &mut HashMap<String, V>, order: &mut VecDeque<String>, key: String, val: V, max: usize) {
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

pub(super) fn parse_ts_ms(val: Option<&Value>, fallback: i64) -> i64 {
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


mod discovery;
mod history;

pub use discovery::list_historical_sessions;
pub use history::{load_historical_session, LoadedHistoricalSession};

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
