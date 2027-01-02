//! Configuration loading (sparse v2 settings.json + AGY_NUDGE_DISABLE).

use crate::util::default_plugin_root;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::Path;

pub const STEP_GAP_CAP_SECONDS: f64 = 60.0;
pub const STATE_RETENTION_DAYS: u64 = 7;
pub const EVENTS_MAX_BYTES: u64 = 2_097_152;
pub const RESET_TOOLS: &[&str] = &["ask_question", "ask_custom_permission"];
pub const META_TOOLS: &[&str] = &[
    "update_steps",
    "update_focus",
    "enter_plan_mode",
    "exit_plan_mode",
    "manage_task",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub enabled: bool,
    pub calls_threshold: u64,
    pub active_seconds_threshold: u64,
    pub min_calls_for_time: u64,
    pub max_llm_nudges_per_turn: u32,
    pub consec_ignored_cap: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            calls_threshold: 7,
            active_seconds_threshold: 105,
            min_calls_for_time: 3,
            max_llm_nudges_per_turn: 4,
            consec_ignored_cap: 2,
        }
    }
}

impl Config {
    pub fn is_reset_tool(name: &str) -> bool {
        let low = name.trim().to_ascii_lowercase();
        !low.is_empty() && RESET_TOOLS.iter().any(|&t| t == low)
    }

    pub fn is_meta_tool(name: &str) -> bool {
        let low = name.trim().to_ascii_lowercase();
        !low.is_empty() && META_TOOLS.iter().any(|&t| t == low)
    }
}

fn parse_u64_val(val: &Value, min: u64) -> Option<u64> {
    let parsed = match val {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }?;
    (parsed >= min).then_some(parsed)
}

fn is_truthy(raw: &str) -> bool {
    matches!(raw.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
}

pub fn load_config_with_error(
    plugin_root: Option<&Path>,
    env_get: &dyn Fn(&str) -> Option<String>,
) -> (Config, Option<String>) {
    let root_buf;
    let root = match plugin_root {
        Some(p) => p,
        None => {
            root_buf = default_plugin_root(env_get);
            &root_buf
        }
    };

    let mut cfg = Config::default();
    let mut err_msg = None;
    let settings_path = root.join("settings.json");

    match fs::read_to_string(&settings_path) {
        Ok(raw) => match serde_json::from_str::<Value>(&raw) {
            Ok(Value::Object(map)) => {
                // Unknown / legacy v1 keys (format, actions, strict_models, etc.) are silently ignored.
                if let Some(b) = map.get("enabled").and_then(Value::as_bool) {
                    cfg.enabled = b;
                }
                if let Some(v) = map.get("calls_threshold").and_then(|v| parse_u64_val(v, 1)) {
                    cfg.calls_threshold = v;
                }
                if let Some(v) = map.get("active_seconds_threshold").and_then(|v| parse_u64_val(v, 1)) {
                    cfg.active_seconds_threshold = v;
                }
                if let Some(v) = map.get("min_calls_for_time").and_then(|v| parse_u64_val(v, 1)) {
                    cfg.min_calls_for_time = v;
                }
                if let Some(v) = map.get("max_llm_nudges_per_turn").and_then(|v| parse_u64_val(v, 0)) {
                    cfg.max_llm_nudges_per_turn = v.min(u32::MAX as u64) as u32;
                }
                if let Some(v) = map.get("consec_ignored_cap").and_then(|v| parse_u64_val(v, 1)) {
                    cfg.consec_ignored_cap = v.min(u32::MAX as u64) as u32;
                }
            }
            Ok(_) => {
                err_msg = Some(format!(
                    "settings.json must be a JSON object: {}",
                    settings_path.display()
                ));
            }
            Err(err) => {
                err_msg = Some(format!(
                    "invalid settings.json ({}): {err}",
                    settings_path.display()
                ));
            }
        },
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            err_msg = Some(format!(
                "failed to read settings.json ({}): {err}",
                settings_path.display()
            ));
        }
        Err(_) => {}
    }

    if env_get("AGY_NUDGE_DISABLE").is_some_and(|v| is_truthy(&v)) {
        cfg.enabled = false;
    }

    (cfg, err_msg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::now_nanos;

    #[test]
    fn shipped_settings_match_defaults() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin");
        let (cfg, err) = load_config_with_error(Some(&root), &|_| None);
        assert!(err.is_none());
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn legacy_keys_ignored_and_env_disable() {
        let dir = std::env::temp_dir().join(format!(
            "agy-nudge-cfg-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("settings.json"),
            r#"{"calls_threshold":8,"active_seconds_threshold":120,"format":"legacy","format_line":"legacy","actions":{"strict1":"old"},"strict_models":["gemini"],"skip_empty":"no_ui_session","max_llm_nudges_per_turn":0,"consec_ignored_cap":0,"max_fallback_bars_per_turn":2}"#,
        )
        .unwrap();
        let (cfg, err) = load_config_with_error(Some(&dir), &|k| {
            (k == "AGY_NUDGE_DISABLE").then(|| "1".to_owned())
        });
        assert!(err.is_none());
        assert!(!cfg.enabled);
        assert_eq!(cfg.calls_threshold, 8);
        assert_eq!(cfg.active_seconds_threshold, 120);
        assert_eq!(cfg.max_llm_nudges_per_turn, 0);
        assert_eq!(cfg.consec_ignored_cap, Config::default().consec_ignored_cap);
        assert!(!Config::is_reset_tool("EXIT_PLAN_MODE"));
        assert!(Config::is_reset_tool("ask_question"));
        assert!(Config::is_meta_tool("update_steps"));
        assert!(Config::is_meta_tool("EXIT_PLAN_MODE"));
        assert!(!Config::is_meta_tool("run_command"));
        let _ = fs::remove_dir_all(&dir);
    }
}
