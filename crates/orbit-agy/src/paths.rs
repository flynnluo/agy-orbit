//! Shared Antigravity environment, plugin path, and transcript resolution helpers.

use crate::fs::meta_ino_len;
use std::fs;
use std::path::{Path, PathBuf};

pub const SURFACE_DIRS: &[&str] = &["antigravity", "antigravity-cli", "antigravity-ide"];
pub const TRANSCRIPT_REL: &str = ".system_generated/logs/transcript.jsonl";

pub fn proc_env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|s| !s.is_empty())
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|s| !s.is_empty()).map(PathBuf::from)
}

pub fn default_plugin_root(env_get: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    if let Some(root) = env_get("PLUGIN_ROOT") {
        return PathBuf::from(root);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            if bin_dir.file_name().and_then(|n| n.to_str()) == Some("bin") {
                if let Some(root) = bin_dir.parent() {
                    return root.to_path_buf();
                }
            }
        }
    }
    PathBuf::from(".")
}

pub fn default_plugin_data(plugin_id: &str, env_get: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    if let Some(pd) = env_get("PLUGIN_DATA") {
        return PathBuf::from(pd);
    }
    home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".gemini/antigravity/plugin_data")
        .join(plugin_id)
}

pub fn resolve_transcript(
    transcript_path: Option<&str>,
    artifact_dir: Option<&str>,
    conversation_id: Option<&str>,
    home: Option<&Path>,
) -> Option<(PathBuf, u64, u64)> {
    let check = |p: PathBuf| -> Option<(PathBuf, u64, u64)> {
        let meta = fs::metadata(&p).ok()?;
        if !meta.is_file() {
            return None;
        }
        let (ino, len) = meta_ino_len(&meta);
        Some((p, ino, len))
    };

    if let Some(tp) = transcript_path.filter(|s| !s.is_empty()) {
        if let Some(found) = check(PathBuf::from(tp)) {
            return Some(found);
        }
    }
    if let Some(adp) = artifact_dir.filter(|s| !s.is_empty()) {
        if let Some(found) = check(Path::new(adp).join(TRANSCRIPT_REL)) {
            return Some(found);
        }
    }
    if let Some(cid) = conversation_id.filter(|s| !s.is_empty()) {
        if !cid.contains('/') && !cid.contains('\\') && !cid.contains("..") {
            let base = match home {
                Some(h) => h.join(".gemini"),
                None => home_dir()?.join(".gemini"),
            };
            for surface in SURFACE_DIRS {
                if let Some(found) =
                    check(base.join(surface).join("brain").join(cid).join(TRANSCRIPT_REL))
                {
                    return Some(found);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::now_nanos;

    #[test]
    fn default_plugin_data_prefers_env_override() {
        let env = |k: &str| (k == "PLUGIN_DATA").then(|| "/custom/data".to_owned());
        assert_eq!(default_plugin_data("agy-nudge", &env), PathBuf::from("/custom/data"));

        let empty = |_: &str| None;
        let fallback = default_plugin_data("agy-nudge", &empty);
        assert!(fallback.ends_with(".gemini/antigravity/plugin_data/agy-nudge"));
    }

    #[test]
    fn resolve_transcript_respects_precedence_and_blocks_traversal() {
        let dir = std::env::temp_dir().join(format!(
            "orbit-agy-paths-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        let explicit = dir.join("explicit.jsonl");
        let adp = dir.join("adp");
        let adp_log = adp.join(TRANSCRIPT_REL);
        let conv_log = dir.join(".gemini/antigravity-ide/brain/c1").join(TRANSCRIPT_REL);
        fs::create_dir_all(adp_log.parent().unwrap()).unwrap();
        fs::create_dir_all(conv_log.parent().unwrap()).unwrap();
        fs::write(&explicit, "1\n").unwrap();
        fs::write(&adp_log, "12\n").unwrap();
        fs::write(&conv_log, "123\n").unwrap();

        let (p1, _, l1) =
            resolve_transcript(explicit.to_str(), adp.to_str(), Some("c1"), Some(&dir)).unwrap();
        assert_eq!(p1, explicit);
        assert_eq!(l1, 2);

        let (p2, _, l2) = resolve_transcript(None, adp.to_str(), Some("c1"), Some(&dir)).unwrap();
        assert_eq!(p2, adp_log);
        assert_eq!(l2, 3);

        let (p3, _, l3) = resolve_transcript(None, None, Some("c1"), Some(&dir)).unwrap();
        assert_eq!(p3, conv_log);
        assert_eq!(l3, 4);

        assert!(resolve_transcript(None, None, Some("../escape"), Some(&dir)).is_none());
        assert!(resolve_transcript(None, None, Some("a/b"), Some(&dir)).is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
