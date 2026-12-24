//! Shared hashing, safe IDs, atomic file writes, and size-rotated append logs.

use crate::time::now_nanos;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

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
        && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        raw.to_owned()
    } else {
        fnv1a_hex(raw)
    }
}

pub fn meta_ino_len(meta: &fs::Metadata) -> (u64, u64) {
    #[cfg(unix)]
    let ino = meta.ino();
    #[cfg(not(unix))]
    let ino = 0;
    (ino, meta.len())
}

pub fn open_append_lazy(path: &Path) -> io::Result<File> {
    open_append_mode(path, None)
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

pub fn append_rotated(path: &Path, bytes: &[u8], max_bytes: u64) {
    append_rotated_mode(path, bytes, max_bytes, None);
}

pub fn append_rotated_mode(path: &Path, bytes: &[u8], max_bytes: u64, mode: Option<u32>) {
    if max_bytes == 0 {
        return;
    }
    let Ok(mut fh) = open_append_mode(path, mode) else {
        return;
    };
    if fh.metadata().is_ok_and(|m| m.len().saturating_add(bytes.len() as u64) > max_bytes && m.len() > 0) {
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

pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic_write_impl(path, bytes, None, false)
}

pub fn atomic_write_mode(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    atomic_write_impl(path, bytes, Some(mode), true)
}

fn atomic_write_impl(path: &Path, bytes: &[u8], mode: Option<u32>, fsync: bool) -> io::Result<()> {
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
        if let Some(m) = mode {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(m);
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
        if fsync {
            f.sync_all()?;
        }
        #[cfg(unix)]
        if let Some(m) = mode {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(m))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "orbit-agy-fs-{tag}-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fnv1a_and_safe_id_behave_deterministically() {
        assert_eq!(fnv1a_hex(""), "cbf29ce484222325");
        assert_eq!(fnv1a_hex("abc").len(), 16);
        assert_eq!(safe_id("conv_123-abc"), "conv_123-abc");
        let unsafe_id = safe_id("../evil/path");
        assert_eq!(unsafe_id, fnv1a_hex("../evil/path"));
        assert!(!unsafe_id.contains('/'));
        let long = "a".repeat(129);
        assert_eq!(safe_id(&long), fnv1a_hex(&long));
    }

    #[test]
    fn atomic_write_creates_parents_and_overwrites() {
        let dir = temp_dir("atomic");
        let target = dir.join("nested/state.json");
        atomic_write(&target, br#"{"v":1}"#).unwrap();
        assert_eq!(fs::read(&target).unwrap(), br#"{"v":1}"#);
        atomic_write(&target, br#"{"v":2}"#).unwrap();
        assert_eq!(fs::read(&target).unwrap(), br#"{"v":2}"#);
        let leftovers: Vec<_> = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(leftovers, vec!["state.json"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_rotated_rolls_over_to_dot_one() {
        let dir = temp_dir("rotate");
        let log = dir.join("logs/events.jsonl");
        append_rotated(&log, b"first-line\n", 10);
        append_rotated(&log, b"second-line\n", 10);
        assert_eq!(fs::read_to_string(dir.join("logs/events.jsonl.1")).unwrap(), "first-line\n");
        assert_eq!(fs::read_to_string(&log).unwrap(), "second-line\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_mode_applies_private_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("mode");
        let sub = dir.join("secret");
        ensure_dir_mode(&sub, 0o700).unwrap();
        let target = sub.join("token.json");
        atomic_write_mode(&target, b"{}", 0o600).unwrap();
        assert_eq!(fs::metadata(&sub).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = fs::remove_dir_all(&dir);
    }
}
