//! SSH key discovery (60s TTL cache) and cancellable `colab ssh` subprocess runner.

use orbit_agy::paths::home_dir;
use orbit_agy::proc::{is_executable, run_cmd_cancellable, which, CmdError};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const ED_OR_ECDSA_KEYS: &[&str] = &["id_ed25519.pub", "id_ecdsa.pub"];
const SSH_ENV_TTL: Duration = Duration::from_secs(60);

struct CachedSshEnv {
    ts: Instant,
    val: Value,
}

fn ssh_cache() -> &'static Mutex<Option<CachedSshEnv>> {
    static C: OnceLock<Mutex<Option<CachedSshEnv>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

pub fn sibling_colab_for(py: &str) -> Option<PathBuf> {
    let cand = Path::new(py).parent()?.join("colab");
    is_executable(&cand).then_some(cand)
}

pub fn resolve_colab_bin(explicit: Option<&str>, python_bin: Option<&str>) -> Option<PathBuf> {
    if let Some(s) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(s);
        if is_executable(&p) {
            return Some(p);
        }
    }
    if let Ok(env_bin) = std::env::var("COLAB_BIN") {
        let trimmed = env_bin.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if is_executable(&p) {
                return Some(p);
            }
        }
    }
    if let Some(found) = which("colab") {
        return Some(found);
    }
    if let Some(py) = python_bin {
        if let Some(sib) = sibling_colab_for(py) {
            return Some(sib);
        }
    }
    None
}

pub fn detect_ssh_env(force_refresh: bool) -> Value {
    if !force_refresh {
        if let Ok(g) = ssh_cache().lock() {
            if let Some(ref hit) = *g {
                if hit.ts.elapsed() < SSH_ENV_TTL {
                    return hit.val.clone();
                }
            }
        }
    }

    let ssh_bin = which("ssh");
    let mut found_keys: Vec<String> = Vec::new();
    let mut rsa_only = false;
    if let Some(ssh_dir) = home_dir().map(|h| h.join(".ssh")) {
        if ssh_dir.is_dir() {
            for name in ED_OR_ECDSA_KEYS {
                let p = ssh_dir.join(name);
                if p.is_file() {
                    found_keys.push(p.to_string_lossy().into_owned());
                }
            }
            if found_keys.is_empty()
                && (ssh_dir.join("id_rsa.pub").is_file() || ssh_dir.join("id_rsa").is_file())
            {
                rsa_only = true;
            }
        }
    }

    let usable = ssh_bin.is_some() && !found_keys.is_empty();
    let warning: Option<&str> = if ssh_bin.is_none() {
        Some("Local 'ssh' binary not found on PATH.")
    } else if rsa_only {
        Some(
            "Only RSA key found in ~/.ssh/. Google Colab SSH rejects ssh-rsa; \
             run `ssh-keygen -t ed25519` to enable SSH probes and keep-alive.",
        )
    } else if found_keys.is_empty() {
        Some(
            "No id_ed25519.pub or id_ecdsa.pub found in ~/.ssh/. \
             Run `ssh-keygen -t ed25519` to enable SSH probes and keep-alive.",
        )
    } else {
        None
    };

    let val = json!({
        "sshBin": ssh_bin.map(|p| p.to_string_lossy().into_owned()),
        "keys": found_keys,
        "rsaOnly": rsa_only,
        "usable": usable,
        "warning": warning,
        "maxConcurrent": 5,
    });
    if let Ok(mut g) = ssh_cache().lock() {
        *g = Some(CachedSshEnv {
            ts: Instant::now(),
            val: val.clone(),
        });
    }
    val
}

pub fn classify_ssh_error(stderr_text: &str, returncode: i32) -> &'static str {
    let low = stderr_text.to_ascii_lowercase();
    if low.contains("429") || low.contains("already-active-session") || low.contains("ssh session limit") {
        return "ssh_limit_429";
    }
    if low.contains("unsupported key type") || low.contains("ssh-rsa") {
        return "rsa_unsupported";
    }
    if low.contains("no ssh public key found") || low.contains("missing pubkey") {
        return "missing_key";
    }
    if low.contains("401") || low.contains("authentication failed") {
        return "auth";
    }
    if low.contains("404") || low.contains("not found") || low.contains("does not expose") {
        return "not_found";
    }
    if low.contains("502") || low.contains("unreachable") {
        return "bad_gateway";
    }
    if returncode == 0 { "ok" } else { "error" }
}

pub struct SshCmdOpts<'a> {
    pub session_name: &'a str,
    pub remote_cmd: &'a str,
    pub auth_provider: &'a str,
    pub config_path: Option<&'a str>,
    pub public_api: Option<bool>,
    pub colab_bin: Option<&'a str>,
    pub python_bin: Option<&'a str>,
    pub timeout_ms: u64,
}

pub fn run_ssh_command(opts: SshCmdOpts<'_>) -> Value {
    let env_info = detect_ssh_env(false);
    if env_info.get("usable").and_then(Value::as_bool) != Some(true) {
        let rsa = env_info.get("rsaOnly").and_then(Value::as_bool) == Some(true);
        let warn = env_info
            .get("warning")
            .and_then(Value::as_str)
            .unwrap_or("SSH is not available locally.");
        return json!({
            "ok": false,
            "errorKind": if rsa { "rsa_unsupported" } else { "missing_key" },
            "error": warn,
            "stdout": "",
            "stderr": "",
        });
    }

    let Some(binary) = resolve_colab_bin(opts.colab_bin, opts.python_bin) else {
        return json!({
            "ok": false,
            "errorKind": "missing_colab_bin",
            "error": "colab CLI binary not found (set COLAB_BIN or add colab to PATH).",
            "stdout": "",
            "stderr": "",
        });
    };

    let mut cmd = Command::new(binary);
    if let Some(cfg) = opts.config_path.filter(|s| !s.is_empty()) {
        cmd.args(["--config", cfg]);
    }
    if !opts.auth_provider.is_empty() {
        cmd.args(["--auth", opts.auth_provider]);
    }
    match opts.public_api {
        Some(true) => {
            cmd.arg("--public-api");
        }
        Some(false) => {
            cmd.arg("--no-public-api");
        }
        None => {}
    }
    cmd.args(["ssh", "-s", opts.session_name, "--", opts.remote_cmd]);

    match run_cmd_cancellable(cmd, opts.timeout_ms, 4 * 1024 * 1024, || false) {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
            let rc = out.exit_code.unwrap_or(-1);
            if rc == 0 {
                json!({ "ok": true, "errorKind": "ok", "stdout": stdout, "stderr": stderr })
            } else {
                let err_src = if !stderr.trim().is_empty() {
                    stderr.trim()
                } else {
                    stdout.trim()
                };
                let capped: String = err_src.chars().take(400).collect();
                let err_msg = if capped.is_empty() {
                    format!("SSH exited with code {rc}")
                } else {
                    capped
                };
                json!({
                    "ok": false,
                    "errorKind": classify_ssh_error(err_src, rc),
                    "returncode": rc,
                    "error": err_msg,
                    "stdout": stdout,
                    "stderr": stderr,
                })
            }
        }
        Err(CmdError::Timeout(ms)) => json!({
            "ok": false,
            "errorKind": "timeout",
            "error": format!("SSH command timed out after {}s.", (ms / 1000).max(1)),
            "stdout": "",
            "stderr": "",
        }),
        Err(err) => json!({
            "ok": false,
            "errorKind": "error",
            "error": err.to_string(),
            "stdout": "",
            "stderr": "",
        }),
    }
}

pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_owned();
    }
    if s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/' | b':' | b'@')) {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_ssh_errors_and_quotes_shell_args() {
        assert_eq!(classify_ssh_error("HTTP 429 ssh session limit", 1), "ssh_limit_429");
        assert_eq!(classify_ssh_error("unsupported key type ssh-rsa", 1), "rsa_unsupported");
        assert_eq!(classify_ssh_error("401 authentication failed", 1), "auth");
        assert_eq!(classify_ssh_error("", 0), "ok");
        assert_eq!(shell_quote("/content/dir"), "/content/dir");
        assert_eq!(shell_quote("/content/my dir's"), "'/content/my dir'\"'\"'s'");
    }
}
