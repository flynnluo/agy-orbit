//! Manifest parser (`plugins.toml`) and Cargo/JSON version helpers for orbit-cli.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginKind {
    Hook,
    McpApp,
}

impl PluginKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Hook => "hook",
            Self::McpApp => "mcp-app",
        }
    }

    fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "hook" => Ok(Self::Hook),
            "mcp-app" => Ok(Self::McpApp),
            other => Err(format!("invalid plugin kind: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSpec {
    pub id: String,
    pub dir: String,
    pub kind: PluginKind,
    pub has_ui: bool,
    pub preserve_files: Vec<String>,
    pub extra_copy_dirs: Vec<String>,
    pub python_tests: Option<String>,
}

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("orbit-cli lives directly under repository root")
        .to_path_buf()
}

fn unquote(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(|| format!("expected double-quoted string, got: {trimmed}"))?;
    Ok(inner.to_owned())
}

fn parse_bool(raw: &str) -> Result<bool, String> {
    match raw.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!("expected bool, got: {other}")),
    }
}

fn parse_string_array(raw: &str) -> Result<Vec<String>, String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| format!("expected string array, got: {trimmed}"))?;
    let inner = inner.trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for item in inner.split(',') {
        let s = item.trim();
        if s.is_empty() {
            continue;
        }
        out.push(unquote(s)?);
    }
    Ok(out)
}

#[derive(Default)]
struct RawPlugin {
    id: Option<String>,
    dir: Option<String>,
    kind: Option<String>,
    has_ui: Option<bool>,
    preserve_files: Vec<String>,
    extra_copy_dirs: Vec<String>,
    python_tests: Option<String>,
}

impl RawPlugin {
    fn finish(self) -> Result<PluginSpec, String> {
        let id = self.id.ok_or("missing plugin id in plugins.toml")?;
        let dir = self.dir.unwrap_or_else(|| id.clone());
        let kind = PluginKind::parse(self.kind.as_deref().unwrap_or("mcp-app"))?;
        let python_tests = self
            .python_tests
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Ok(PluginSpec {
            id,
            dir,
            kind,
            has_ui: self.has_ui.unwrap_or(false),
            preserve_files: self.preserve_files,
            extra_copy_dirs: self.extra_copy_dirs,
            python_tests,
        })
    }
}

pub fn parse_plugins_toml(content: &str) -> Result<Vec<PluginSpec>, String> {
    let mut specs = Vec::new();
    let mut current: Option<RawPlugin> = None;

    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed == "[[plugin]]" {
            if let Some(prev) = current.take() {
                specs.push(prev.finish()?);
            }
            current = Some(RawPlugin::default());
            continue;
        }
        let Some((key, val)) = trimmed.split_once('=') else {
            return Err(format!("plugins.toml:{}: expected key = value", idx + 1));
        };
        let key = key.trim();
        let val = val.trim();
        let slot = current
            .as_mut()
            .ok_or_else(|| format!("plugins.toml:{}: key '{key}' outside [[plugin]]", idx + 1))?;
        match key {
            "id" => slot.id = Some(unquote(val)?),
            "dir" => slot.dir = Some(unquote(val)?),
            "kind" => slot.kind = Some(unquote(val)?),
            "has_ui" => slot.has_ui = Some(parse_bool(val)?),
            "preserve_files" => slot.preserve_files = parse_string_array(val)?,
            "extra_copy_dirs" => slot.extra_copy_dirs = parse_string_array(val)?,
            "python_tests" => slot.python_tests = Some(unquote(val)?),
            other => return Err(format!("plugins.toml:{}: unknown key '{other}'", idx + 1)),
        }
    }
    if let Some(last) = current.take() {
        specs.push(last.finish()?);
    }
    Ok(specs)
}

pub fn load_plugins(root: &Path) -> Result<Vec<PluginSpec>, String> {
    let path = root.join("plugins.toml");
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    parse_plugins_toml(&raw)
}

pub fn find_plugin<'a>(plugins: &'a [PluginSpec], id: &str) -> Option<&'a PluginSpec> {
    plugins.iter().find(|p| p.id == id)
}

pub fn installed_dir_for(spec: &PluginSpec, allow_override: bool) -> PathBuf {
    if allow_override {
        if let Ok(custom) = std::env::var("AGY_PLUGIN_DIR") {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    let home = std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".gemini/config/plugins").join(&spec.id)
}

pub fn read_cargo_version(cargo_toml: &Path) -> Result<String, String> {
    let raw = fs::read_to_string(cargo_toml)
        .map_err(|e| format!("failed to read {}: {e}", cargo_toml.display()))?;
    parse_cargo_version(&raw)
        .ok_or_else(|| format!("missing [package] version in {}", cargo_toml.display()))
}

pub fn parse_cargo_version(content: &str) -> Option<String> {
    let mut in_package = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_package = trimmed == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("version") {
            if let Some(after_eq) = rest.trim_start().strip_prefix('=') {
                let val = after_eq.trim();
                if let Some(inner) = val.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                    return Some(inner.to_owned());
                }
            }
        }
    }
    None
}

pub fn rewrite_cargo_version(content: &str, new_version: &str) -> Result<String, String> {
    let mut in_package = false;
    let mut replaced = false;
    let mut out = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_package = trimmed == "[package]";
            out.push(line.to_owned());
            continue;
        }
        if in_package && !replaced {
            if let Some(rest) = trimmed.strip_prefix("version") {
                if rest.trim_start().starts_with('=') {
                    out.push(format!("version = \"{new_version}\""));
                    replaced = true;
                    continue;
                }
            }
        }
        out.push(line.to_owned());
    }
    if !replaced {
        return Err("could not find [package] version line in Cargo.toml".to_owned());
    }
    let mut joined = out.join("\n");
    if content.ends_with('\n') {
        joined.push('\n');
    }
    Ok(joined)
}

pub fn read_json_version(json_path: &Path) -> Result<String, String> {
    let raw = fs::read_to_string(json_path)
        .map_err(|e| format!("failed to read {}: {e}", json_path.display()))?;
    let val: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| format!("invalid JSON in {}: {e}", json_path.display()))?;
    val.get("version")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("missing string \"version\" in {}", json_path.display()))
}

pub fn rewrite_json_version(content: &str, new_version: &str) -> Result<String, String> {
    let mut replaced = false;
    let mut out = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim_start();
        if !replaced && trimmed.starts_with("\"version\"") {
            if let Some(colon_pos) = line.find(':') {
                let prefix = &line[..colon_pos + 1];
                let suffix = if line.trim_end().ends_with(',') { "," } else { "" };
                out.push(format!("{prefix} \"{new_version}\"{suffix}"));
                replaced = true;
                continue;
            }
        }
        out.push(line.to_owned());
    }
    if !replaced {
        return Err("could not find top-level \"version\" line in JSON manifest".to_owned());
    }
    let mut joined = out.join("\n");
    if content.ends_with('\n') {
        joined.push('\n');
    }
    Ok(joined)
}
