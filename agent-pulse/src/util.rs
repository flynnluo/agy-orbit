//! Minimal self-contained primitives for agent-pulse (paths, time, atomic FS).

use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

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

pub fn now_ms() -> i64 {
    (now_nanos() / 1_000_000) as i64
}

pub fn local_tz_offset_min() -> i32 {
    #[cfg(unix)]
    {
        use std::ffi::{c_char, c_int, c_long};
        #[repr(C)]
        struct CTm {
            tm_sec: c_int,
            tm_min: c_int,
            tm_hour: c_int,
            tm_mday: c_int,
            tm_mon: c_int,
            tm_year: c_int,
            tm_wday: c_int,
            tm_yday: c_int,
            tm_isdst: c_int,
            tm_gmtoff: c_long,
            tm_zone: *const c_char,
        }
        extern "C" {
            fn localtime_r(timep: *const i64, result: *mut CTm) -> *mut CTm;
        }
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let mut tm = CTm {
            tm_sec: 0,
            tm_min: 0,
            tm_hour: 0,
            tm_mday: 0,
            tm_mon: 0,
            tm_year: 0,
            tm_wday: 0,
            tm_yday: 0,
            tm_isdst: 0,
            tm_gmtoff: 0,
            tm_zone: std::ptr::null(),
        };
        let ptr = unsafe { localtime_r(&secs, &mut tm) };
        if ptr.is_null() {
            return 0;
        }
        ((tm.tm_gmtoff / 60) as i32).clamp(-720, 840)
    }
    #[cfg(not(unix))]
    {
        0
    }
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

pub fn parse_ts_ms_f64(raw: f64, infer_seconds: bool) -> Option<i64> {
    if !raw.is_finite() {
        return None;
    }
    let ms = if infer_seconds && raw < 1e12 {
        raw * 1000.0
    } else {
        raw
    };
    Some(ms.round() as i64)
}

pub fn parse_ts_ms_str(raw: &str) -> Option<i64> {
    parse_iso_epoch(raw).map(|sec| (sec * 1000.0).round() as i64)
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
