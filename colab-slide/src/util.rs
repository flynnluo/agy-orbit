//! Minimal self-contained primitives for colab-slide (paths, time, FS, sha256, text, proc).

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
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

pub fn now_ms_u64() -> u64 {
    (now_nanos() / 1_000_000) as u64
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

pub fn open_append_mode(path: &Path, mode: Option<u32>) -> io::Result<File> {
    let open = || {
        let mut opts = OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        if let Some(m) = mode {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(m);
        }
        #[cfg(not(unix))]
        let _ = mode;
        opts.open(path)
    };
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

pub fn ensure_dir_mode(path: &Path, mode: u32) -> io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

pub fn append_rotated_mode(path: &Path, bytes: &[u8], max_bytes: u64, mode: Option<u32>) {
    if max_bytes == 0 {
        return;
    }
    let Ok(mut fh) = open_append_mode(path, mode) else {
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
        fh = match open_append_mode(path, mode) {
            Ok(f) => f,
            Err(_) => return,
        };
    }
    let _ = fh.write_all(bytes);
}

pub fn atomic_write_mode(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "path has no parent directory"))?;
    let tmp = parent.join(format!(
        ".{}.{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("tmp"),
        std::process::id(),
        now_nanos()
    ));
    let create_tmp = || {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        opts.open(&tmp)
    };
    let mut created = create_tmp();
    if matches!(&created, Err(e) if e.kind() == ErrorKind::NotFound) {
        fs::create_dir_all(parent)?;
        created = create_tmp();
    }
    let mut f = created?;
    let write_res = (|| -> io::Result<()> {
        f.write_all(bytes)?;
        f.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        Ok(())
    })();
    if let Err(err) = write_res {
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

/// Cross-process advisory exclusive file lock backed by Unix `flock(2)`.
pub struct FileLockGuard {
    #[cfg(unix)]
    file: File,
}

#[cfg(unix)]
mod unix_flock {
    use std::os::raw::c_int;
    pub const LOCK_EX: c_int = 2;
    pub const LOCK_NB: c_int = 4;
    pub const LOCK_UN: c_int = 8;

    extern "C" {
        pub fn flock(fd: c_int, operation: c_int) -> c_int;
    }
}

#[cfg(unix)]
impl Drop for FileLockGuard {
    fn drop(&mut self) {
        use std::os::unix::io::AsRawFd;
        unsafe {
            let _ = unix_flock::flock(self.file.as_raw_fd(), unix_flock::LOCK_UN);
        }
    }
}

#[cfg(unix)]
fn open_lock_file(path: &Path) -> io::Result<File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .open(path)
}

pub fn acquire_file_lock(path: &Path) -> io::Result<FileLockGuard> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let file = open_lock_file(path)?;
        loop {
            let rc = unsafe { unix_flock::flock(file.as_raw_fd(), unix_flock::LOCK_EX) };
            if rc == 0 {
                return Ok(FileLockGuard { file });
            }
            let err = io::Error::last_os_error();
            if err.kind() != ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(FileLockGuard {})
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn try_acquire_file_lock(path: &Path) -> io::Result<Option<FileLockGuard>> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let file = open_lock_file(path)?;
        loop {
            let rc = unsafe {
                unix_flock::flock(file.as_raw_fd(), unix_flock::LOCK_EX | unix_flock::LOCK_NB)
            };
            if rc == 0 {
                return Ok(Some(FileLockGuard { file }));
            }
            let err = io::Error::last_os_error();
            if err.kind() == ErrorKind::Interrupted {
                continue;
            }
            if err.kind() == ErrorKind::WouldBlock {
                return Ok(None);
            }
            return Err(err);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(Some(FileLockGuard {}))
    }
}

const K: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4, 0xab1c_5ed5,
    0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174,
    0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
    0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7, 0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967,
    0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc, 0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85,
    0xa2bf_e8a1, 0xa81a_664b, 0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070,
    0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
];

const H0: [u32; 8] = [
    0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a,
    0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19,
];

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = H0;
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9 + 63) & !63);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() + 8) % 64 != 0 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    let mut w = [0u32; 64];
    for chunk in padded.chunks_exact(64) {
        for (i, slot) in w.iter_mut().take(16).enumerate() {
            let j = i * 4;
            *slot = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut s = String::with_capacity(64);
    for word in h {
        for b in word.to_be_bytes() {
            use std::fmt::Write;
            let _ = write!(&mut s, "{b:02x}");
        }
    }
    s
}

pub fn cap_head_tail<F: FnOnce(usize) -> String>(
    text: &str,
    max_chars: usize,
    head_chars: usize,
    tail_chars: usize,
    marker: F,
) -> String {
    if text.len() <= max_chars {
        return text.to_owned();
    }
    let char_count = text.chars().count();
    if char_count <= max_chars {
        return text.to_owned();
    }
    let dropped = char_count.saturating_sub(head_chars + tail_chars);
    let head: String = text.chars().take(head_chars).collect();
    let tail: String = text.chars().skip(head_chars + dropped).collect();
    format!("{head}{}{tail}", marker(dropped))
}

pub fn safe_slug(raw: &str, fallback: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' || ch == '_' || ch == '-' {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '.' || c == '_');
    let base = if trimmed.is_empty() { fallback } else { trimmed };
    base.chars().take(max_len).collect()
}

const SECRET_KEYS: &[&str] = &[
    "access_token",
    "refresh_token",
    "client_secret",
    "authorization",
    "cookie",
    "token",
];

fn is_token_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_secret_val_char(b: u8) -> bool {
    !matches!(b, b'"' | b'\'' | b' ' | b'\t' | b'&' | b',' | b'\r' | b'\n')
}

fn is_google_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')
}

fn match_secret_key(lower: &[u8], pos: usize) -> Option<usize> {
    if pos > 0 && is_token_ident_char(lower[pos - 1]) {
        return None;
    }
    for &key in SECRET_KEYS {
        let kb = key.as_bytes();
        if lower.len() >= pos + kb.len() && &lower[pos..pos + kb.len()] == kb {
            return Some(kb.len());
        }
    }
    None
}

fn redact_kv_secrets(text: &str) -> String {
    let bytes = text.as_bytes();
    let lower: Vec<u8> = bytes.iter().map(u8::to_ascii_lowercase).collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut copied = 0usize;
    while i < bytes.len() {
        if let Some(klen) = match_secret_key(&lower, i) {
            let mut j = i + klen;
            if matches!(bytes.get(j), Some(b'"' | b'\'')) {
                j += 1;
            }
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if matches!(bytes.get(j), Some(b':' | b'=')) {
                j += 1;
                while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                    j += 1;
                }
                if matches!(bytes.get(j), Some(b'"' | b'\'')) {
                    j += 1;
                }
                let val_start = j;
                if lower.len() >= j + 7 && &lower[j..j + 7] == b"bearer " {
                    j += 7;
                    while j < bytes.len() && bytes[j] == b' ' {
                        j += 1;
                    }
                }
                let token_start = j;
                while j < bytes.len() && is_secret_val_char(bytes[j]) {
                    j += 1;
                }
                if j - token_start >= 6 {
                    out.push_str(&text[copied..val_start]);
                    out.push_str("REDACTED");
                    copied = j;
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.push_str(&text[copied..]);
    out
}

fn redact_google_tokens(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut copied = 0usize;
    while i < bytes.len() {
        let matched_prefix = if bytes[i..].starts_with(b"ya29.") {
            Some(5usize)
        } else if bytes[i..].starts_with(b"1//") {
            Some(3usize)
        } else {
            None
        };
        if let Some(plen) = matched_prefix {
            if i == 0 || !is_token_ident_char(bytes[i - 1]) {
                let mut j = i + plen;
                while j < bytes.len() && is_google_token_char(bytes[j]) {
                    j += 1;
                }
                if j - (i + plen) >= 10 {
                    out.push_str(&text[copied..i]);
                    out.push_str("REDACTED");
                    copied = j;
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
    out.push_str(&text[copied..]);
    out
}

pub fn redact_secrets(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    redact_google_tokens(&redact_kv_secrets(text))
}

pub fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .map(|m| (m.permissions().mode() & 0o111) != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn which(bin: &str) -> Option<PathBuf> {
    let trimmed = bin.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path_env = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_env) {
        let cand = dir.join(trimmed);
        if is_executable(&cand) {
            return Some(cand);
        }
    }
    None
}

#[derive(Debug, Clone)]
pub struct CmdOutput {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmdError {
    Timeout(u64),
    Cancelled,
    Io(String),
}

impl std::fmt::Display for CmdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Timeout(ms) => write!(f, "command timed out after {ms}ms"),
            Self::Cancelled => write!(f, "command cancelled"),
            Self::Io(msg) => write!(f, "{msg}"),
        }
    }
}

fn read_bounded<R: Read>(mut reader: R, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let keep = max_bytes.saturating_sub(out.len()).min(n);
                if keep > 0 {
                    out.extend_from_slice(&buf[..keep]);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    out
}

pub fn run_cmd_cancellable<F: Fn() -> bool>(
    mut cmd: Command,
    timeout_ms: u64,
    max_bytes: usize,
    should_cancel: F,
) -> Result<CmdOutput, CmdError> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| CmdError::Io(format!("spawn failed: {e}")))?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let out_h = thread::spawn(move || stdout_pipe.map_or_else(Vec::new, |p| read_bounded(p, max_bytes)));
    let err_h = thread::spawn(move || stderr_pipe.map_or_else(Vec::new, |p| read_bounded(p, max_bytes)));

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if should_cancel() {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_h.join();
                    let _ = err_h.join();
                    return Err(CmdError::Cancelled);
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_h.join();
                    let _ = err_h.join();
                    return Err(CmdError::Timeout(timeout_ms));
                }
                thread::sleep(Duration::from_millis(12));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_h.join();
                let _ = err_h.join();
                return Err(CmdError::Io(format!("wait failed: {e}")));
            }
        }
    };

    let stdout = out_h.join().unwrap_or_default();
    let stderr = err_h.join().unwrap_or_default();
    Ok(CmdOutput {
        exit_code: status.code(),
        stdout,
        stderr,
    })
}
