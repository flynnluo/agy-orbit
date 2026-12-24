//! Registry of plugins managed inside the agy-orbit monorepo.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginKind {
    Hook,
    McpApp,
}

impl PluginKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hook => "hook",
            Self::McpApp => "mcp-app",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PluginSpec {
    pub id: &'static str,
    pub pkg_name: &'static str,
    pub rel_dir: &'static str,
    pub kind: PluginKind,
    pub has_ui: bool,
    pub preserve_files: &'static [&'static str],
    pub extra_copy_dirs: &'static [&'static str],
}

pub const PLUGINS: &[PluginSpec] = &[
    PluginSpec {
        id: "agy-nudge",
        pkg_name: "agy-nudge",
        rel_dir: "plugins/agy-nudge",
        kind: PluginKind::Hook,
        has_ui: false,
        preserve_files: &["settings.json"],
        extra_copy_dirs: &[],
    },
    PluginSpec {
        id: "agent-pulse",
        pkg_name: "agent-pulse",
        rel_dir: "plugins/agent-pulse",
        kind: PluginKind::McpApp,
        has_ui: true,
        preserve_files: &[],
        extra_copy_dirs: &[],
    },
    PluginSpec {
        id: "pi-slice",
        pkg_name: "pi-slice",
        rel_dir: "plugins/pi-slice",
        kind: PluginKind::McpApp,
        has_ui: true,
        preserve_files: &[],
        extra_copy_dirs: &[],
    },
    PluginSpec {
        id: "colab-slide",
        pkg_name: "colab-slide",
        rel_dir: "plugins/colab-slide",
        kind: PluginKind::McpApp,
        has_ui: true,
        preserve_files: &[],
        extra_copy_dirs: &["worker"],
    },
];

pub fn find_plugin(id: &str) -> Option<&'static PluginSpec> {
    PLUGINS.iter().find(|p| p.id == id)
}

pub fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives directly under workspace root")
        .to_path_buf()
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
    home.join(".gemini/config/plugins").join(spec.id)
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
            let rest = rest.trim_start();
            if let Some(after_eq) = rest.strip_prefix('=') {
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
