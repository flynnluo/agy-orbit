//! Pi binary/cwd discovery, model catalog probing, mode defaults, and model matching.

use crate::shared::{now_ms, run_cmd_with_timeout};
use crate::types::{ModelInfo, SessionMode, ThinkingLevel, THINKING_LEVELS};
use orbit_agy::paths::{home_dir, proc_env};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

const MODELS_CACHE_TTL_MS: i64 = 5 * 60_000;

pub fn resolve_pi_bin() -> String {
    if let Some(custom) = proc_env("PI_BIN") {
        return custom;
    }
    if let Some(home) = home_dir() {
        for rel in [".local/node/bin/pi", ".local/bin/pi"] {
            let p = home.join(rel);
            if p.is_file() {
                return p.to_string_lossy().into_owned();
            }
        }
    }
    "pi".to_owned()
}

pub fn resolve_default_cwd() -> String {
    if let Some(custom) = proc_env("PI_MCP_DEFAULT_CWD") {
        return custom;
    }
    let home = home_dir();
    if let Ok(cwd) = std::env::current_dir() {
        let is_root = cwd == Path::new("/");
        let is_home = home.as_ref().is_some_and(|h| h == &cwd);
        if !is_root && !is_home {
            return cwd.to_string_lossy().into_owned();
        }
    }
    if let Some(h) = &home {
        let agy = h.join("Antigravity");
        if agy.is_dir() {
            return agy.to_string_lossy().into_owned();
        }
        return h.to_string_lossy().into_owned();
    }
    std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| ".".to_owned())
}

pub fn apply_pi_env(cmd: &mut Command, pi_bin: &str) {
    if let Some(sess_dir) = proc_env("PI_SESSIONS_DIR") {
        if proc_env("PI_CODING_AGENT_SESSION_DIR").is_none() {
            cmd.env("PI_CODING_AGENT_SESSION_DIR", sess_dir);
        }
    }
    let current = proc_env("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".to_owned());
    let mut parts: Vec<String> = current
        .split(':')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if pi_bin.contains('/') {
        if let Some(parent) = Path::new(pi_bin).parent() {
            let pstr = parent.to_string_lossy().into_owned();
            if !pstr.is_empty() && !parts.contains(&pstr) {
                parts.insert(0, pstr);
            }
        }
    }
    if let Some(home) = home_dir() {
        for rel in [".local/node/bin", ".local/bin"] {
            let d = home.join(rel).to_string_lossy().into_owned();
            if !parts.contains(&d) {
                parts.push(d);
            }
        }
    }
    cmd.env("PATH", parts.join(":"));
}

pub fn is_thinking_level(value: &str) -> bool {
    ThinkingLevel::parse(value).is_some()
}

pub fn split_model_and_thinking(spec: Option<&str>) -> (Option<String>, Option<ThinkingLevel>) {
    let Some(raw) = spec else {
        return (None, None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    if let Some(idx) = trimmed.rfind(':') {
        if idx > 0 {
            if let Some(lvl) = ThinkingLevel::parse(&trimmed[idx + 1..]) {
                return (Some(trimmed[..idx].to_owned()), Some(lvl));
            }
        }
    }
    (Some(trimmed.to_owned()), None)
}

pub fn resolve_mode_defaults(mode: Option<SessionMode>) -> (Option<String>, Option<ThinkingLevel>, Vec<String>) {
    let Some(mode) = mode else {
        return (None, None, Vec::new());
    };
    let prefix = match mode {
        SessionMode::Readonly => "PI_MCP_READONLY",
        SessionMode::Write => "PI_MCP_WRITE",
    };
    let mut warnings = Vec::new();
    let raw_model = proc_env(&format!("{prefix}_MODEL")).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let raw_thinking = proc_env(&format!("{prefix}_THINKING")).map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());

    let (mut model, mut thinking) = split_model_and_thinking(raw_model.as_deref());
    if model.is_none() {
        model = raw_model;
    }
    if let Some(t) = raw_thinking {
        if let Some(lvl) = ThinkingLevel::parse(&t) {
            thinking = Some(lvl);
        } else {
            warnings.push(format!(
                "Ignored invalid {prefix}_THINKING=\"{t}\". Expected one of: {}.",
                THINKING_LEVELS.join(", ")
            ));
        }
    }
    (model, thinking, warnings)
}

fn format_token_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

pub fn extract_thinking_levels_from_map(
    raw_map: Option<&Value>,
    reasoning: Option<bool>,
) -> Vec<ThinkingLevel> {
    if let Some(map) = raw_map.and_then(Value::as_object) {
        let levels: Vec<ThinkingLevel> = THINKING_LEVELS
            .iter()
            .filter_map(|lvl| {
                let v = map.get(*lvl)?;
                (!v.is_null()).then(|| ThinkingLevel::parse(lvl)).flatten()
            })
            .collect();
        if !levels.is_empty() {
            return levels;
        }
    }
    if reasoning == Some(false) {
        return vec![ThinkingLevel::Off];
    }
    Vec::new()
}

pub fn normalize_rpc_model(raw: &Value) -> Option<ModelInfo> {
    let m = raw.as_object()?;
    let provider = m.get("provider").and_then(Value::as_str).unwrap_or("");
    let id = m
        .get("id")
        .and_then(Value::as_str)
        .or_else(|| m.get("modelId").and_then(Value::as_str))
        .unwrap_or("");
    if provider.is_empty() || id.is_empty() {
        return None;
    }
    let name = m
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let reasoning = m
        .get("reasoning")
        .and_then(Value::as_bool)
        .or_else(|| m.get("thinking").and_then(Value::as_bool))
        .unwrap_or(true);
    let images = m
        .get("input")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("image")))
        || m.get("images").and_then(Value::as_bool).unwrap_or(false);
    let ctx_num = m.get("contextWindow").and_then(Value::as_f64).filter(|n| *n > 0.0).map(|n| n.round() as u64);
    let max_num = m.get("maxTokens").and_then(Value::as_f64).filter(|n| *n > 0.0).map(|n| n.round() as u64);
    let levels = extract_thinking_levels_from_map(m.get("thinkingLevelMap"), Some(reasoning));

    Some(ModelInfo {
        provider: provider.to_owned(),
        id: id.to_owned(),
        full_id: format!("{provider}/{id}"),
        name,
        context: ctx_num.map(format_token_count),
        context_window: ctx_num,
        max_out: max_num.map(format_token_count),
        thinking: reasoning,
        images,
        available_thinking_levels: (!levels.is_empty()).then_some(levels),
    })
}

pub fn parse_list_models_output(stdout: &str) -> Vec<ModelInfo> {
    let mut models = Vec::new();
    for line in stdout.lines().map(str::trim).filter(|s| !s.is_empty()) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 2 {
            continue;
        }
        if cols[0].eq_ignore_ascii_case("provider") && cols[1].eq_ignore_ascii_case("model") {
            continue;
        }
        if cols[0].bytes().all(|b| b == b'-') {
            continue;
        }
        let provider = cols[0];
        let id = cols[1];
        let context = cols.get(2).map(|s| (*s).to_owned());
        let max_out = cols.get(3).map(|s| (*s).to_owned());
        let thinking = cols.get(4).is_some_and(|s| s.eq_ignore_ascii_case("yes"));
        let images = cols.get(5).is_some_and(|s| s.eq_ignore_ascii_case("yes"));
        models.push(ModelInfo {
            provider: provider.to_owned(),
            id: id.to_owned(),
            full_id: format!("{provider}/{id}"),
            name: None,
            context,
            context_window: None,
            max_out,
            thinking,
            images,
            available_thinking_levels: (!thinking).then(|| vec![ThinkingLevel::Off]),
        });
    }
    models
}

#[derive(Default)]
struct ModelsCache {
    at_ms: i64,
    models: Vec<ModelInfo>,
    has_thinking_maps: bool,
}

fn cache() -> &'static Mutex<ModelsCache> {
    static CACHE: OnceLock<Mutex<ModelsCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ModelsCache::default()))
}

static MODELS_WARMING: AtomicBool = AtomicBool::new(false);

struct WarmingGuard;
impl Drop for WarmingGuard {
    fn drop(&mut self) {
        MODELS_WARMING.store(false, Ordering::Release);
    }
}

pub fn get_cached_models() -> Option<Vec<ModelInfo>> {
    let guard = cache().lock().ok()?;
    if guard.has_thinking_maps && !guard.models.is_empty() && now_ms() - guard.at_ms < MODELS_CACHE_TTL_MS {
        return Some(guard.models.clone());
    }
    None
}

pub fn get_cached_models_any() -> Option<Vec<ModelInfo>> {
    let guard = cache().lock().ok()?;
    if !guard.models.is_empty() && now_ms() - guard.at_ms < MODELS_CACHE_TTL_MS {
        return Some(guard.models.clone());
    }
    None
}

pub fn trigger_models_warmup_async<F>(on_done: F)
where
    F: FnOnce(Vec<ModelInfo>) + Send + 'static,
{
    if get_cached_models().is_some() {
        return;
    }
    if MODELS_WARMING.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = thread::Builder::new()
        .name("pi-models-warmup".to_owned())
        .spawn(move || {
            let _guard = WarmingGuard;
            let models = list_models_offline(false);
            if !models.is_empty() {
                on_done(models);
            }
        });
    if spawned.is_err() {
        MODELS_WARMING.store(false, Ordering::Release);
    }
}

pub fn update_models_cache(models: &[ModelInfo]) {
    if models.is_empty() {
        return;
    }
    let has_thinking_maps = models
        .iter()
        .any(|m| m.available_thinking_levels.as_ref().is_some_and(|l| !l.is_empty()));
    if let Ok(mut guard) = cache().lock() {
        guard.at_ms = now_ms();
        guard.models = models.to_vec();
        guard.has_thinking_maps = has_thinking_maps;
    }
}

fn probe_models_via_rpc() -> Vec<ModelInfo> {
    let pi_bin = resolve_pi_bin();
    let cwd = resolve_default_cwd();
    let mut cmd = Command::new(&pi_bin);
    cmd.args(["--mode", "rpc", "--no-session"])
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    apply_pi_env(&mut cmd, &pi_bin);

    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "{}", json!({"id":"probe-models","type":"get_available_models"}));
        let _ = stdin.flush();
        // Keep stdin open on a helper? Wait until response arrives or drop after recv.
        let stdout = child.stdout.take();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut found = Vec::new();
            if let Some(out) = stdout {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Ok(rec) = serde_json::from_str::<Value>(line.trim()) {
                        if rec.get("type").and_then(Value::as_str) == Some("response")
                            && rec.get("id").and_then(Value::as_str) == Some("probe-models")
                        {
                            if rec.get("success").and_then(Value::as_bool) == Some(true) {
                                if let Some(arr) = rec.get("data").and_then(|d| d.get("models")).and_then(Value::as_array) {
                                    found = arr.iter().filter_map(normalize_rpc_model).collect();
                                }
                            }
                            break;
                        }
                    }
                }
            }
            let _ = tx.send(found);
        });
        let models = rx.recv_timeout(Duration::from_secs(8)).unwrap_or_default();
        drop(stdin);
        let deadline = std::time::Instant::now() + Duration::from_millis(400);
        loop {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break;
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        return models;
    }
    let _ = child.kill();
    let _ = child.wait();
    Vec::new()
}

pub fn list_models_offline(force: bool) -> Vec<ModelInfo> {
    if !force {
        if let Some(hit) = get_cached_models() {
            return hit;
        }
    }
    let rpc = probe_models_via_rpc();
    if !rpc.is_empty() {
        update_models_cache(&rpc);
        return rpc;
    }
    let pi_bin = resolve_pi_bin();
    let mut cmd = Command::new(&pi_bin);
    cmd.args(["--offline", "--list-models"]);
    apply_pi_env(&mut cmd, &pi_bin);
    if let Ok(out) = run_cmd_with_timeout(cmd, 15_000, 2 * 1024 * 1024) {
        if out.success {
            let parsed = parse_list_models_output(&String::from_utf8_lossy(&out.stdout));
            if !parsed.is_empty() {
                update_models_cache(&parsed);
                return parsed;
            }
        }
    }
    cache().lock().map(|g| g.models.clone()).unwrap_or_default()
}

pub enum ModelMatch {
    Exact { provider: String, model_id: String },
    Id { provider: String, model_id: String },
    Substring { provider: String, model_id: String },
    Ambiguous(Vec<String>),
    None,
}

pub fn resolve_model_match(spec: &str, available: &[ModelInfo]) -> ModelMatch {
    let cleaned = spec.trim();
    if cleaned.is_empty() {
        return ModelMatch::None;
    }
    if let Some(slash) = cleaned.find('/') {
        if slash > 0 {
            let provider = &cleaned[..slash];
            let model_id = &cleaned[slash + 1..];
            if let Some(exact) = available.iter().find(|m| m.provider == provider && m.id == model_id) {
                return ModelMatch::Exact {
                    provider: exact.provider.clone(),
                    model_id: exact.id.clone(),
                };
            }
            return ModelMatch::Exact {
                provider: provider.to_owned(),
                model_id: model_id.to_owned(),
            };
        }
    }
    let by_id: Vec<&ModelInfo> = available.iter().filter(|m| m.id == cleaned).collect();
    if by_id.len() == 1 {
        return ModelMatch::Id {
            provider: by_id[0].provider.clone(),
            model_id: by_id[0].id.clone(),
        };
    }
    if by_id.len() > 1 {
        return ModelMatch::Ambiguous(by_id.iter().map(|m| m.full_id.clone()).collect());
    }
    let needle = cleaned.to_ascii_lowercase();
    let partial: Vec<&ModelInfo> = available
        .iter()
        .filter(|m| m.full_id.to_ascii_lowercase().contains(&needle))
        .collect();
    if partial.len() == 1 {
        return ModelMatch::Substring {
            provider: partial[0].provider.clone(),
            model_id: partial[0].id.clone(),
        };
    }
    if partial.len() > 1 {
        return ModelMatch::Ambiguous(partial.iter().map(|m| m.full_id.clone()).collect());
    }
    ModelMatch::None
}

pub fn format_model_name(raw: Option<&Value>) -> Option<String> {
    let raw = raw?;
    if let Some(s) = raw.as_str() {
        return Some(s.to_owned());
    }
    let obj = raw.as_object()?;
    let provider = obj.get("provider").and_then(Value::as_str);
    let id = obj.get("id").and_then(Value::as_str).or_else(|| obj.get("modelId").and_then(Value::as_str));
    match (provider, id) {
        (Some(p), Some(i)) => Some(format!("{p}/{i}")),
        (None, Some(i)) => Some(i.to_owned()),
        (Some(p), None) => Some(p.to_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_model_and_thinking_suffix() {
        assert_eq!(
            split_model_and_thinking(Some("anthropic/claude-sonnet:high")),
            (Some("anthropic/claude-sonnet".to_owned()), Some(ThinkingLevel::High))
        );
        assert_eq!(
            split_model_and_thinking(Some("openai/gpt-5:unknown")),
            (Some("openai/gpt-5:unknown".to_owned()), None)
        );
        assert_eq!(split_model_and_thinking(Some("   ")), (None, None));
    }

    #[test]
    fn parses_list_models_table() {
        let out = "provider model ctx max thinking images\n--------\nanthropic claude-4 200K 64K yes yes\nopenai gpt-5 128K 16K no no\n";
        let list = parse_list_models_output(out);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].full_id, "anthropic/claude-4");
        assert!(list[0].thinking && list[0].images);
        assert_eq!(list[1].available_thinking_levels, Some(vec![ThinkingLevel::Off]));
    }

    #[test]
    fn normalizes_and_matches_rpc_models() {
        let raw = json!({
            "provider": "google",
            "id": "gemini-pro",
            "name": "Gemini Pro",
            "reasoning": true,
            "input": ["text", "image"],
            "contextWindow": 1000000,
            "maxTokens": 65536,
            "thinkingLevelMap": {"low": true, "high": true, "max": null}
        });
        let m = normalize_rpc_model(&raw).unwrap();
        assert_eq!(m.context.as_deref(), Some("1.0M"));
        assert_eq!(m.available_thinking_levels, Some(vec![ThinkingLevel::Low, ThinkingLevel::High]));
        assert!(matches!(resolve_model_match("gemini-pro", &[m.clone()]), ModelMatch::Id { .. }));
        assert!(matches!(resolve_model_match("google/gemini-pro", &[m]), ModelMatch::Exact { .. }));
    }
}
