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

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = m as u64;
    let d = d as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

#[cfg(test)]
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + if m <= 2 { 1 } else { 0 }, m as u32, d as u32)
}

#[cfg(test)]
pub fn format_iso_utc(epoch: f64) -> String {
    let secs = epoch.floor() as i64;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60
    )
}

fn parse_digits(bytes: &[u8], start: usize, len: usize) -> Option<u32> {
    let slice = bytes.get(start..start + len)?;
    let mut val = 0u32;
    for &b in slice {
        if !b.is_ascii_digit() {
            return None;
        }
        val = val * 10 + (b - b'0') as u32;
    }
    Some(val)
}

pub fn parse_iso_epoch(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || (b[10] != b'T' && b[10] != b't' && b[10] != b' ')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let year = parse_digits(b, 0, 4)? as i64;
    let month = parse_digits(b, 5, 2)?;
    let day = parse_digits(b, 8, 2)?;
    let hour = parse_digits(b, 11, 2)?;
    let minute = parse_digits(b, 14, 2)?;
    let second = parse_digits(b, 17, 2)?;
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let mut idx = 19usize;
    let mut frac = 0.0f64;
    if b.get(idx) == Some(&b'.') {
        idx += 1;
        let frac_start = idx;
        let mut scale = 0.1f64;
        while idx < b.len() && b[idx].is_ascii_digit() {
            if idx - frac_start < 9 {
                frac += (b[idx] - b'0') as f64 * scale;
                scale *= 0.1;
            }
            idx += 1;
        }
        if idx == frac_start {
            return None;
        }
    }
    let offset_sec: i64 = match b.get(idx) {
        None => 0,
        Some(b'Z' | b'z') => {
            idx += 1;
            0
        }
        Some(&sign @ (b'+' | b'-')) => {
            idx += 1;
            let oh = parse_digits(b, idx, 2)?;
            idx += 2;
            if b.get(idx) == Some(&b':') {
                idx += 1;
            }
            let om = parse_digits(b, idx, 2)?;
            idx += 2;
            if oh > 23 || om > 59 {
                return None;
            }
            let total = oh as i64 * 3600 + om as i64 * 60;
            if sign == b'+' {
                total
            } else {
                -total
            }
        }
        Some(_) => return None,
    };
    if idx != b.len() {
        return None;
    }
    let secs = days_from_civil(year, month, day) * 86_400
        + hour as i64 * 3600
        + minute as i64 * 60
        + second as i64
        - offset_sec;
    Some(secs as f64 + frac)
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
    fn parse_iso_epoch_handles_offsets_leap_and_invalid() {
        let z = parse_iso_epoch("2024-02-29T12:00:00.5Z").unwrap();
        let off = parse_iso_epoch("2024-02-29T20:00:00.5+08:00").unwrap();
        let off_compact = parse_iso_epoch("2024-02-29T07:00:00.5-0500").unwrap();
        assert!((z - off).abs() < 1e-6);
        assert!((z - off_compact).abs() < 1e-6);
        assert!(parse_iso_epoch("2025-02-29T00:00:00Z").is_none());
        assert!(parse_iso_epoch("2024-13-01T00:00:00Z").is_none());
        assert!(parse_iso_epoch("2024-01-01T25:00:00Z").is_none());
    }

    #[test]
    fn safe_id_and_rotated_append_and_atomic_write() {
        assert_eq!(safe_id("abc_123-XYZ"), "abc_123-XYZ");
        assert_eq!(safe_id("../escape").len(), 16);
        assert_eq!(safe_id(&"a".repeat(129)).len(), 16);

        let dir = std::env::temp_dir().join(format!("agy-nudge-util-{}-{}", std::process::id(), now_nanos()));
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
