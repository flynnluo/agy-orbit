//! Shared subprocess helpers: executable lookup, bounded timed/cancellable execution, signals.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub const SIGTERM_CODE: i32 = 15;
pub const SIGKILL_CODE: i32 = 9;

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

pub fn kill_pid(pid: u32, sig: i32) {
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        if pid > 0 {
            unsafe {
                let _ = kill(pid as i32, sig);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, sig);
    }
}

#[derive(Debug, Clone)]
pub struct CmdOutput {
    pub success: bool,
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
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    out
}

pub fn run_cmd_with_timeout(
    cmd: Command,
    timeout_ms: u64,
    max_bytes: usize,
) -> Result<CmdOutput, String> {
    run_cmd_cancellable(cmd, timeout_ms, max_bytes, || false).map_err(|e| e.to_string())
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
        success: status.success(),
        exit_code: status.code(),
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    fn runs_cmd_and_enforces_timeout_and_cancel() {
        let mut ok_cmd = Command::new("/bin/echo");
        ok_cmd.arg("orbit");
        let res = run_cmd_with_timeout(ok_cmd, 2_000, 1024).unwrap();
        assert!(res.success);
        assert_eq!(res.exit_code, Some(0));
        assert_eq!(String::from_utf8_lossy(&res.stdout).trim(), "orbit");

        let mut slow_cmd = Command::new("/bin/sleep");
        slow_cmd.arg("2");
        let err = run_cmd_cancellable(slow_cmd, 80, 1024, || false).unwrap_err();
        assert_eq!(err, CmdError::Timeout(80));

        let flag = Arc::new(AtomicBool::new(false));
        let flag_bg = Arc::clone(&flag);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(40));
            flag_bg.store(true, Ordering::Relaxed);
        });
        let mut cancel_cmd = Command::new("/bin/sleep");
        cancel_cmd.arg("2");
        let err = run_cmd_cancellable(cancel_cmd, 2_000, 1024, || flag.load(Ordering::Relaxed)).unwrap_err();
        assert_eq!(err, CmdError::Cancelled);
    }

    #[test]
    fn which_finds_sh() {
        assert!(which("sh").is_some());
        assert!(which("definitely-not-a-real-binary-xyz").is_none());
    }
}
