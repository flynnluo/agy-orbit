//! Incremental LF-safe JSONL scanner with byte-offset cursors, rotation detection, and needle pre-filtering.

use crate::util::meta_ino_len;
use serde_json::Value;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Instant, UNIX_EPOCH};

const READ_CHUNK_BYTES: usize = 256 * 1024;
const MAX_SINGLE_LINE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct FileMeta {
    pub inode: String,
    pub size: u64,
    pub mtime_ms: i64,
}

pub fn stat_file_meta(path: &Path) -> Option<FileMeta> {
    let meta = fs::metadata(path).ok()?;
    let (ino, size) = meta_ino_len(&meta);
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Some(FileMeta {
        inode: ino.to_string(),
        size,
        mtime_ms,
    })
}

pub struct IncrementalJsonlResult {
    pub new_offset: u64,
    pub inode: String,
    pub size: u64,
    pub mtime_ms: i64,
    pub reset: bool,
    pub unchanged: bool,
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    if needle.len() > haystack.len() {
        return false;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

pub fn scan_jsonl_incremental<F>(
    path: &Path,
    prev_inode: &str,
    prev_offset: u64,
    needles: &[&[u8]],
    deadline: Instant,
    mut on_line: F,
) -> Option<IncrementalJsonlResult>
where
    F: FnMut(&serde_json::Map<String, Value>),
{
    let meta = stat_file_meta(path)?;
    let rotated = (prev_inode != "0" && prev_inode != meta.inode) || meta.size < prev_offset;
    let mut offset = if rotated { 0 } else { prev_offset };

    if !rotated && meta.size == prev_offset {
        return Some(IncrementalJsonlResult {
            new_offset: offset,
            inode: meta.inode,
            size: meta.size,
            mtime_ms: meta.mtime_ms,
            reset: false,
            unchanged: true,
        });
    }

    let mut file = File::open(path).ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;

    let mut consumed = offset;
    let mut pending: Vec<u8> = Vec::new();
    let mut skipping_oversized = false;
    let mut buf = vec![0u8; READ_CHUNK_BYTES];

    while offset < meta.size {
        if Instant::now() > deadline {
            break;
        }
        let to_read = READ_CHUNK_BYTES.min((meta.size - offset) as usize);
        let n = loop {
            match file.read(&mut buf[..to_read]) {
                Ok(n) => break n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return None,
            }
        };
        if n == 0 {
            break;
        }
        let chunk = &buf[..n];
        offset += n as u64;

        let mut pos = 0usize;
        while pos < chunk.len() {
            let Some(rel_nl) = chunk[pos..].iter().position(|&b| b == b'\n') else {
                if !skipping_oversized {
                    let tail = &chunk[pos..];
                    if pending.len() + tail.len() > MAX_SINGLE_LINE_BYTES {
                        pending.clear();
                        skipping_oversized = true;
                    } else {
                        pending.extend_from_slice(tail);
                    }
                }
                break;
            };
            let nl = pos + rel_nl;
            let seg = &chunk[pos..nl];
            let line_end_offset = offset - n as u64 + nl as u64 + 1;
            pos = nl + 1;

            if skipping_oversized {
                skipping_oversized = false;
                consumed = line_end_offset;
                continue;
            }

            let line_slice: &[u8] = if !pending.is_empty() {
                if pending.len() + seg.len() > MAX_SINGLE_LINE_BYTES {
                    pending.clear();
                    consumed = line_end_offset;
                    continue;
                }
                pending.extend_from_slice(seg);
                &pending
            } else {
                seg
            };

            consumed = line_end_offset;
            let trimmed = line_slice.strip_suffix(b"\r").unwrap_or(line_slice);
            if !trimmed.is_empty() {
                let matched = needles.is_empty() || needles.iter().any(|nd| contains_bytes(trimmed, nd));
                if matched {
                    if let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(trimmed) {
                        on_line(&map);
                    }
                }
            }
            if !pending.is_empty() {
                pending.clear();
            }
        }
    }

    Some(IncrementalJsonlResult {
        new_offset: consumed,
        inode: meta.inode,
        size: meta.size,
        mtime_ms: meta.mtime_ms,
        reset: rotated,
        unchanged: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::now_nanos;
    use std::io::Write;
    use std::time::Duration;

    #[test]
    fn handles_partial_line_needles_and_truncation() {
        let path = std::env::temp_dir().join(format!("pulse-jsonl-{}-{}.jsonl", std::process::id(), now_nanos()));
        fs::write(&path, "{\"type\":\"skip\"}\n{\"type\":\"usage\",\"v\":1}\n{\"partial\":true").unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut seen = Vec::new();
        let r1 = scan_jsonl_incremental(&path, "0", 0, &[b"\"usage\""], deadline, |obj| {
            seen.push(obj.get("v").and_then(Value::as_i64).unwrap_or(0));
        })
        .unwrap();
        assert_eq!(seen, vec![1]);
        assert!(!r1.unchanged);

        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(f, ",\"type\":\"usage\",\"v\":2}}").unwrap();
        drop(f);

        let r2 = scan_jsonl_incremental(&path, &r1.inode, r1.new_offset, &[b"\"usage\""], deadline, |obj| {
            seen.push(obj.get("v").and_then(Value::as_i64).unwrap_or(0));
        })
        .unwrap();
        assert_eq!(seen, vec![1, 2]);
        assert!(!r2.reset);

        fs::write(&path, "{\"type\":\"usage\",\"v\":3}\n").unwrap();
        let r3 = scan_jsonl_incremental(&path, &r2.inode, r2.new_offset, &[b"\"usage\""], deadline, |obj| {
            seen.push(obj.get("v").and_then(Value::as_i64).unwrap_or(0));
        })
        .unwrap();
        assert!(r3.reset);
        assert_eq!(seen, vec![1, 2, 3]);

        let _ = fs::remove_file(&path);
    }
}
