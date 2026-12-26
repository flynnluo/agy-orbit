//! Configuration loading (v2 snake_case settings.json + core AGY_NUDGE_* env overrides).

use crate::util::default_plugin_root;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipEmptyMode {
    Off,
    NoUiSession,
    Turn,
}

impl SkipEmptyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::NoUiSession => "no_ui_session",
            Self::Turn => "turn",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "false" | "0" | "none" => Some(Self::Off),
            "no_ui_session" | "session" => Some(Self::NoUiSession),
            "turn" | "all" | "true" | "1" => Some(Self::Turn),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actions {
    pub strict1: String,
    pub strict2: String,
    pub soft1: String,
    pub soft2: String,
}

impl Default for Actions {
    fn default() -> Self {
        Self {
            strict1: "随下批 tool call 按 format 输出单行实质进展（句尾无句号；遇关键节点可升格为 > **Label** · 主题）；勿只回文字".to_owned(),
            strict2: "立即随下批 tool call 按 format 输出阶段汇报，勿跳过（2~3 项短句，非末行尾带 \\ 硬换行，无空行）；勿只回文字".to_owned(),
            soft1: "若已汇报则忽略；未汇报则随下批 tool call 按 format 输出单行实质进展（句尾无句号；遇关键节点可升格为 > **Label** · 主题）；勿只回文字".to_owned(),
            soft2: "若已汇报则忽略；未汇报则立即随下批 tool call 按 format 输出阶段汇报，勿跳过（2~3 项短句，非末行尾带 \\ 硬换行，无空行）；勿只回文字".to_owned(),
        }
    }
}

impl Actions {
    pub fn pick(&self, strict: bool, level: u32) -> &str {
        match (strict, level <= 1) {
            (true, true) => &self.strict1,
            (true, false) => &self.strict2,
            (false, true) => &self.soft1,
            (false, false) => &self.soft2,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub calls_threshold: u64,
    pub active_seconds_threshold: u64,
    pub min_calls_for_time: u64,
    pub step_gap_cap_seconds: u64,
    pub max_nudges_per_turn: u32,
    pub max_consecutive_nudges: u32,
    pub skip_empty: SkipEmptyMode,
    pub state_retention_days: u64,
    pub strict_models: Vec<String>,
    pub interactive_tools: Vec<String>,
    pub events_max_bytes: u64,
    pub format_line: String,
    pub format: String,
    pub actions: Actions,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            calls_threshold: 6,
            active_seconds_threshold: 90,
            min_calls_for_time: 2,
            step_gap_cap_seconds: 45,
            max_nudges_per_turn: 4,
            max_consecutive_nudges: 2,
            skip_empty: SkipEmptyMode::NoUiSession,
            state_retention_days: 7,
            strict_models: vec!["gemini".to_owned()],
            interactive_tools: vec!["ask_question".to_owned(), "ask_custom_permission".to_owned()],
            events_max_bytes: 2_097_152,
            format_line: "> <一句自然进展>".to_owned(),
            format: "> **<English Label>** · <短主题>\\\n> &ensp;• Done: <事实>\\\n> &ensp;• Finding: <可选>\\\n> &ensp;• Blocker: <仅阻塞>\\\n> &ensp;• Next: <动作>".to_owned(),
            actions: Actions::default(),
        }
    }
}

impl Config {
    pub fn is_strict_model(&self, model: &str) -> bool {
        let low = model.to_ascii_lowercase();
        !low.is_empty() && self.strict_models.iter().any(|p| low.contains(p))
    }

    pub fn is_interactive_tool(&self, name: &str) -> bool {
        let low = name.trim().to_ascii_lowercase();
        !low.is_empty() && self.interactive_tools.iter().any(|t| t == &low)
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

fn parse_u64_str(raw: &str, min: u64) -> Option<u64> {
    raw.trim().parse::<u64>().ok().filter(|&v| v >= min)
}

fn apply_action(target: &mut String, val: Option<&Value>) {
    if let Some(s) = val.and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        *target = s.to_owned();
    }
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
            if let Some(v) = map.get("calls_threshold").and_then(|v| parse_u64_val(v, 1)) {
                cfg.calls_threshold = v;
            }
            if let Some(v) = map.get("active_seconds_threshold").and_then(|v| parse_u64_val(v, 1)) {
                cfg.active_seconds_threshold = v;
            }
            if let Some(v) = map.get("min_calls_for_time").and_then(|v| parse_u64_val(v, 1)) {
                cfg.min_calls_for_time = v;
            }
            if let Some(v) = map.get("step_gap_cap_seconds").and_then(|v| parse_u64_val(v, 1)) {
                cfg.step_gap_cap_seconds = v;
            }
            if let Some(v) = map.get("max_nudges_per_turn").and_then(|v| parse_u64_val(v, 0)) {
                cfg.max_nudges_per_turn = v.min(u32::MAX as u64) as u32;
            }
            if let Some(v) = map.get("max_consecutive_nudges").and_then(|v| parse_u64_val(v, 1)) {
                cfg.max_consecutive_nudges = v.min(u32::MAX as u64) as u32;
            }
            if let Some(mode) = map.get("skip_empty").and_then(Value::as_str).and_then(SkipEmptyMode::parse) {
                cfg.skip_empty = mode;
            }
            if let Some(v) = map.get("state_retention_days").and_then(|v| parse_u64_val(v, 1)) {
                cfg.state_retention_days = v;
            }
            if let Some(v) = map.get("events_max_bytes").and_then(|v| parse_u64_val(v, 0)) {
                cfg.events_max_bytes = v;
            }
            if let Some(arr) = map.get("strict_models").and_then(Value::as_array) {
                let models: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
                if !models.is_empty() {
                    cfg.strict_models = models;
                }
            }
            if let Some(arr) = map.get("interactive_tools").and_then(Value::as_array) {
                cfg.interactive_tools = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            if let Some(s) = map.get("format_line").and_then(Value::as_str) {
                cfg.format_line = s.trim().to_owned();
            }
            if let Some(s) = map.get("format").and_then(Value::as_str) {
                cfg.format = s.trim().to_owned();
            }
                if let Some(Value::Object(acts)) = map.get("actions") {
                    apply_action(&mut cfg.actions.strict1, acts.get("strict1"));
                    apply_action(&mut cfg.actions.strict2, acts.get("strict2"));
                    apply_action(&mut cfg.actions.soft1, acts.get("soft1"));
                    apply_action(&mut cfg.actions.soft2, acts.get("soft2"));
                }
            }
            Ok(_) => {
                err_msg = Some(format!("settings.json must be a JSON object: {}", settings_path.display()));
            }
            Err(err) => {
                err_msg = Some(format!("invalid settings.json ({}): {err}", settings_path.display()));
            }
        },
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            err_msg = Some(format!("failed to read settings.json ({}): {err}", settings_path.display()));
        }
        Err(_) => {}
    }

    if let Some(v) = env_get("AGY_NUDGE_CALLS").and_then(|s| parse_u64_str(&s, 1)) {
        cfg.calls_threshold = v;
    }
    if let Some(v) = env_get("AGY_NUDGE_SECONDS").and_then(|s| parse_u64_str(&s, 1)) {
        cfg.active_seconds_threshold = v;
    }
    if let Some(v) = env_get("AGY_NUDGE_MAX").and_then(|s| parse_u64_str(&s, 0)) {
        cfg.max_nudges_per_turn = v.min(u32::MAX as u64) as u32;
    }
    if let Some(v) = env_get("AGY_NUDGE_CONSECUTIVE").and_then(|s| parse_u64_str(&s, 1)) {
        cfg.max_consecutive_nudges = v.min(u32::MAX as u64) as u32;
    }
    if let Some(mode) = env_get("AGY_NUDGE_SKIP_EMPTY").and_then(|s| SkipEmptyMode::parse(&s)) {
        cfg.skip_empty = mode;
    }
    (cfg, err_msg)
}

#[cfg(test)]
pub fn load_config(plugin_root: Option<&Path>, env_get: &dyn Fn(&str) -> Option<String>) -> Config {
    load_config_with_error(plugin_root, env_get).0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::now_nanos;

    #[test]
    fn shipped_settings_match_defaults() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin");
        let cfg = load_config(Some(&root), &|_| None);
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn env_overrides_and_invalid_fallbacks() {
        let dir = std::env::temp_dir().join(format!(
            "agy-nudge-cfg-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("settings.json"),
            r#"{"calls_threshold":0,"active_seconds_threshold":120,"max_consecutive_nudges":3,"skip_empty":"turn","strict_models":["Gemini","custom"],"interactive_tools":[],"format_line":"  ","format":"  ","actions":{"strict1":"  ","soft2":"custom soft2"}}"#,
        )
        .unwrap();
        let env = |k: &str| match k {
            "AGY_NUDGE_CALLS" => Some("4".to_owned()),
            "AGY_NUDGE_SECONDS" => Some("-1".to_owned()),
            "AGY_NUDGE_CONSECUTIVE" => Some("5".to_owned()),
            "AGY_NUDGE_SKIP_EMPTY" => Some("invalid".to_owned()),
            _ => None,
        };
        let cfg = load_config(Some(&dir), &env);
        assert_eq!(cfg.calls_threshold, 4);
        assert_eq!(cfg.active_seconds_threshold, 120);
        assert_eq!(cfg.max_consecutive_nudges, 5);
        assert_eq!(cfg.skip_empty, SkipEmptyMode::Turn);
        assert_eq!(cfg.strict_models, vec!["gemini", "custom"]);
        assert!(cfg.interactive_tools.is_empty());
        assert_eq!(cfg.format_line, "");
        assert_eq!(cfg.format, "");
        assert_eq!(cfg.actions.strict1, Actions::default().strict1);
        assert_eq!(cfg.actions.soft2, "custom soft2");
        let _ = fs::remove_dir_all(&dir);
    }
}
