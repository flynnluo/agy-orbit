//! Minimal self-contained primitives for agy-nudge (paths, time, atomic FS).

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

pub const SURFACE_DIRS: &[&str] = &["antigravity", "antigravity-cli", "antigravity-ide"];
pub const TRANSCRIPT_REL: &str = ".system_generated/logs/transcript.jsonl";

pub fn proc_env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|s| !s.is_empty())
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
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

pub fn meta_ino_len(meta: &fs::Metadata) -> (u64, u64) {
    #[cfg(unix)]
    let ino = meta.ino();
    #[cfg(not(unix))]
    let ino = 0;
    (ino, meta.len())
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

pub fn now_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

pub fn fnv1a_hex(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in text.as_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

pub fn safe_id(raw: &str) -> String {
    if (1..=128).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        raw.to_owned()
    } else {
        fnv1a_hex(raw)
    }
}

fn open_append(path: &Path) -> io::Result<File> {
    let open = || OpenOptions::new().create(true).append(true).open(path);
    match open() {
        Ok(f) => Ok(f),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            open()
        }
        Err(e) => Err(e),
    }
}

pub fn append_rotated(path: &Path, bytes: &[u8], max_bytes: u64) {
    if max_bytes == 0 {
        return;
    }
    let Ok(mut fh) = open_append(path) else {
        return;
    };
    if fh
        .metadata()
        .is_ok_and(|m| m.len() > 0 && m.len().saturating_add(bytes.len() as u64) > max_bytes)
    {
        drop(fh);
        let mut bak = path.as_os_str().to_os_string();
        bak.push(".1");
        let _ = fs::rename(path, PathBuf::from(bak));
        fh = match open_append(path) {
            Ok(f) => f,
            Err(_) => return,
        };
    }
    let _ = fh.write_all(bytes);
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "path has no parent directory"))?;
    let tmp = parent.join(format!(
        ".{}.{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("tmp"),
        std::process::id(),
        now_nanos()
    ));
    let create_tmp = || OpenOptions::new().write(true).create_new(true).open(&tmp);
    let mut created = create_tmp();
    if matches!(&created, Err(e) if e.kind() == ErrorKind::NotFound) {
        fs::create_dir_all(parent)?;
        created = create_tmp();
    }
    let mut f = created?;
    if let Err(err) = f.write_all(bytes) {
        drop(f);
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    drop(f);
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_id_and_rotated_append_and_atomic_write() {
        assert_eq!(safe_id("abc_123-XYZ"), "abc_123-XYZ");
        assert_eq!(safe_id("../escape").len(), 16);
        assert_eq!(safe_id(&"a".repeat(129)).len(), 16);

        let dir = std::env::temp_dir().join(format!(
            "agy-nudge-util-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        let log = dir.join("events.jsonl");
        append_rotated(&log, b"12345678\n", 10);
        append_rotated(&log, b"abcdef\n", 10);
        assert_eq!(fs::read(dir.join("events.jsonl.1")).unwrap(), b"12345678\n");
        assert_eq!(fs::read(&log).unwrap(), b"abcdef\n");

        let st = dir.join("state/s.json");
        atomic_write(&st, b"{}").unwrap();
        assert_eq!(fs::read(&st).unwrap(), b"{}");
        let _ = fs::remove_dir_all(&dir);
    }
}
