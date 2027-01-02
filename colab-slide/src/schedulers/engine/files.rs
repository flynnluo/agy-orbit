//! Remote/local notebook I/O, directory tar-pack downloads, file operations, and log export.

use super::RuntimeEngine;
use crate::notebook::{
    export_session_log_from_events, parse_ipynb_text, read_local_notebook, write_local_notebook,
};
use crate::schedulers::short_id;
use crate::ssh::{detect_ssh_env, run_ssh_command, shell_quote, SshCmdOpts};
use crate::types::{abs_expand_path, now_ms, redact_secrets};
use crate::util::atomic_write_mode;
use crate::util::sha256_hex;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::Path;

impl RuntimeEngine {
    pub fn notebook_open(&self, session_name: &str, location: &str, path: Option<&str>) -> Value {
        let save_binding = |loc: &str, p: &str, hash: &str, mtime: u64| {
            let all = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.bindings.insert(
                    session_name.to_owned(),
                    json!({ "location": loc, "path": p, "hash": hash, "mtimeMs": mtime }),
                );
                st.bindings.clone()
            };
            self.store.save_bindings(&all);
        };

        if location == "remote" {
            let Some(rp) = path.filter(|s| !s.is_empty()) else {
                return json!({ "ok": false, "error": "Remote notebook path is required." });
            };
            let res = self.read_remote_notebook(session_name, rp);
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                save_binding(
                    "remote",
                    res.get("path").and_then(Value::as_str).unwrap_or(rp),
                    res.get("hash").and_then(Value::as_str).unwrap_or(""),
                    res.get("mtimeMs").and_then(Value::as_u64).unwrap_or_else(now_ms),
                );
            }
            return res;
        }
        if location == "local" {
            if let Some(lp) = path.filter(|s| !s.is_empty()) {
                let res = read_local_notebook(lp, false, session_name);
                if res.get("ok").and_then(Value::as_bool) == Some(true) {
                    save_binding(
                        "local",
                        res.get("path").and_then(Value::as_str).unwrap_or(lp),
                        res.get("hash").and_then(Value::as_str).unwrap_or(""),
                        res.get("mtimeMs").and_then(Value::as_u64).unwrap_or_else(now_ms),
                    );
                }
                return res;
            }
        }
        let existing = self.state.lock().ok().and_then(|g| g.bindings.get(session_name).cloned());
        if let Some(ref b) = existing {
            let loc = b.get("location").and_then(Value::as_str).unwrap_or("");
            let p = b.get("path").and_then(Value::as_str).unwrap_or("");
            if loc == "local" && !p.is_empty() && Path::new(p).is_file() {
                return read_local_notebook(p, false, session_name);
            }
            if loc == "remote" && !p.is_empty() {
                return self.read_remote_notebook(session_name, p);
            }
        }
        let scratch = self.store.scratch_notebook_path(session_name);
        let res = read_local_notebook(&scratch.to_string_lossy(), true, session_name);
        if res.get("ok").and_then(Value::as_bool) == Some(true) {
            save_binding(
                "local",
                res.get("path").and_then(Value::as_str).unwrap_or(""),
                res.get("hash").and_then(Value::as_str).unwrap_or(""),
                res.get("mtimeMs").and_then(Value::as_u64).unwrap_or_else(now_ms),
            );
        }
        res
    }

    pub fn notebook_save(
        &self,
        session_name: &str,
        location: &str,
        path: &str,
        notebook: &Value,
        expected_hash: Option<&str>,
        force: bool,
    ) -> Value {
        let res = if location == "remote" {
            self.write_remote_notebook(session_name, path, notebook, expected_hash, force)
        } else {
            write_local_notebook(path, notebook, expected_hash, force)
        };
        if res.get("ok").and_then(Value::as_bool) == Some(true) {
            let all = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.bindings.insert(
                    session_name.to_owned(),
                    json!({
                        "location": res.get("location").and_then(Value::as_str).unwrap_or(location),
                        "path": res.get("path").and_then(Value::as_str).unwrap_or(path),
                        "hash": res.get("hash").and_then(Value::as_str).unwrap_or(""),
                        "mtimeMs": res.get("mtimeMs").and_then(Value::as_u64).unwrap_or_else(now_ms),
                    }),
                );
                st.bindings.clone()
            };
            self.store.save_bindings(&all);
        }
        res
    }

    fn read_remote_notebook(&self, session_name: &str, remote_path: &str) -> Value {
        let norm = remote_path.trim_start_matches('/');
        let tmp = std::env::temp_dir().join(format!("{}.ipynb", short_id("cs-nb", 10)));
        let tmp_str = tmp.to_string_lossy().into_owned();
        let dl = self.backend.files_download(session_name, norm, &tmp_str);
        if dl.get("ok").and_then(Value::as_bool) != Some(true) {
            let _ = fs::remove_file(&tmp);
            return dl;
        }
        let out = match fs::read_to_string(&tmp) {
            Ok(raw) => match parse_ipynb_text(&raw) {
                Ok(nb) => json!({
                    "ok": true,
                    "location": "remote",
                    "path": norm,
                    "hash": sha256_hex(raw.as_bytes()),
                    "mtimeMs": now_ms(),
                    "notebook": nb,
                }),
                Err(e) => json!({ "ok": false, "error": redact_secrets(&e) }),
            },
            Err(e) => json!({ "ok": false, "error": redact_secrets(&e.to_string()) }),
        };
        let _ = fs::remove_file(&tmp);
        out
    }

    fn write_remote_notebook(
        &self,
        session_name: &str,
        remote_path: &str,
        notebook: &Value,
        expected_hash: Option<&str>,
        force: bool,
    ) -> Value {
        let norm = remote_path.trim_start_matches('/');
        let tmp_dir = std::env::temp_dir().join(short_id("cs-nbw", 10));
        let _ = fs::create_dir_all(&tmp_dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp_dir, fs::Permissions::from_mode(0o700));
        }
        let cleanup = || {
            let _ = fs::remove_dir_all(&tmp_dir);
        };
        if !force {
            if let Some(exp) = expected_hash.filter(|s| !s.is_empty()) {
                let check = tmp_dir.join("check.ipynb");
                let dl = self.backend.files_download(session_name, norm, &check.to_string_lossy());
                if dl.get("ok").and_then(Value::as_bool) == Some(true) {
                    if let Ok(disk_raw) = fs::read_to_string(&check) {
                        let disk_hash = sha256_hex(disk_raw.as_bytes());
                        if disk_hash != exp {
                            let disk_nb = parse_ipynb_text(&disk_raw).unwrap_or(Value::Null);
                            cleanup();
                            return json!({
                                "ok": false,
                                "conflict": true,
                                "location": "remote",
                                "path": norm,
                                "diskHash": disk_hash,
                                "diskMtimeMs": now_ms(),
                                "diskNotebook": disk_nb,
                                "error": "Remote notebook changed since last load.",
                            });
                        }
                    }
                }
            }
        }
        let text = crate::notebook::serialize_ipynb(notebook);
        let save = tmp_dir.join("save.ipynb");
        if let Err(e) = atomic_write_mode(&save, text.as_bytes(), 0o600) {
            cleanup();
            return json!({ "ok": false, "error": redact_secrets(&e.to_string()) });
        }
        let up = self.backend.files_upload(session_name, &save.to_string_lossy(), norm);
        cleanup();
        if up.get("ok").and_then(Value::as_bool) != Some(true) {
            return up;
        }
        json!({
            "ok": true,
            "location": "remote",
            "path": norm,
            "hash": sha256_hex(text.as_bytes()),
            "mtimeMs": now_ms(),
        })
    }

    pub fn pack_and_download_dir(&self, session_name: &str, remote_dir: &str, local_tar_gz: &str) -> Value {
        let norm_remote = if remote_dir.starts_with('/') {
            remote_dir.to_owned()
        } else {
            format!("/{}", remote_dir.trim_matches('/'))
        };
        let trimmed = norm_remote.trim_end_matches('/');
        if trimmed.is_empty() || trimmed == "/." || trimmed.split('/').filter(|s| !s.is_empty() && *s != ".").count() == 0 {
            return json!({ "ok": false, "error": "Refusing to archive root directory '/'." });
        }
        let parent = Path::new(trimmed).parent().map(|p| p.to_string_lossy().into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| "/".to_owned());
        let base = Path::new(trimmed).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let tmp_remote = format!("/content/.colab-slide-pack-{}.tar.gz", short_id("pk", 8));
        let abs_local = abs_expand_path(local_tar_gz);
        if let Some(lp) = abs_local.parent() {
            let _ = fs::create_dir_all(lp);
        }
        let (auth, pub_api) = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            (st.settings.auth_provider.clone(), st.settings.public_api)
        };
        let mut packed_ok = false;
        if detect_ssh_env(false).get("usable").and_then(Value::as_bool) == Some(true) {
            let cmd = format!("tar -czf {} -C {} {}", shell_quote(&tmp_remote), shell_quote(&parent), shell_quote(&base));
            let sres = run_ssh_command(SshCmdOpts {
                session_name,
                remote_cmd: &cmd,
                auth_provider: &auth,
                config_path: self.backend.config_path().as_deref(),
                public_api: pub_api,
                colab_bin: self.backend.colab_bin().as_deref(),
                python_bin: self.backend.python_bin(),
                timeout_ms: 120_000,
            });
            packed_ok = sres.get("ok").and_then(Value::as_bool) == Some(true);
        }
        if !packed_ok {
            let py_pack = format!(
                "import os, tarfile\nsrc = {}\ndst = {}\nif not os.path.exists(src): raise FileNotFoundError(src)\nwith tarfile.open(dst, 'w:gz') as tf:\n    tf.add(src, arcname=os.path.basename(src.rstrip('/')))\nprint('__CS_PACK_OK__')\n",
                serde_json::to_string(&norm_remote).unwrap_or_default(),
                serde_json::to_string(&tmp_remote).unwrap_or_default(),
            );
            let kres = self.backend.run_silent(session_name, &py_pack, "file_pack", 180.0);
            let has_marker = kres.get("stdout").and_then(Value::as_str).is_some_and(|s| s.contains("__CS_PACK_OK__"));
            if kres.get("ok").and_then(Value::as_bool) != Some(true) || !has_marker {
                let err = kres.get("error").and_then(Value::as_str).unwrap_or(
                    if kres.get("skipped").and_then(Value::as_bool) == Some(true) {
                        "Session busy while packing directory."
                    } else {
                        "Failed to pack remote directory."
                    },
                );
                return json!({ "ok": false, "error": err });
            }
            packed_ok = true;
        }
        let dl = self.backend.files_download(session_name, tmp_remote.trim_start_matches('/'), &abs_local.to_string_lossy());
        if packed_ok {
            let _ = self.backend.files_rm(session_name, tmp_remote.trim_start_matches('/'));
        }
        if dl.get("ok").and_then(Value::as_bool) != Some(true) {
            return dl;
        }
        json!({
            "ok": true,
            "remotePath": norm_remote,
            "localPath": abs_local.to_string_lossy(),
            "size": dl.get("size").cloned().unwrap_or(json!(0)),
            "packed": true,
        })
    }

    pub fn files_op(&self, action: &str, name: &str, params: &Map<String, Value>) -> Value {
        let res = match action {
            "ls" => self.backend.files_ls(name, params.get("path").and_then(Value::as_str).unwrap_or("content")),
            "upload" => {
                let lp = params.get("localPath").and_then(Value::as_str).unwrap_or("");
                let rp = params.get("remotePath").and_then(Value::as_str).unwrap_or("");
                self.backend.files_upload(name, lp, rp)
            }
            "download" => {
                let rp = params.get("remotePath").and_then(Value::as_str).unwrap_or("");
                let lp = params.get("localPath").and_then(Value::as_str).unwrap_or("");
                if params.get("tarGz").and_then(Value::as_bool) == Some(true) {
                    self.pack_and_download_dir(name, rp, lp)
                } else {
                    self.backend.files_download(name, rp, lp)
                }
            }
            "rm" => self.backend.files_rm(name, params.get("remotePath").and_then(Value::as_str).unwrap_or("")),
            "mkdir" => self.backend.files_mkdir(name, params.get("remotePath").and_then(Value::as_str).unwrap_or("")),
            "preview" => {
                let rp = params.get("remotePath").and_then(Value::as_str).unwrap_or("");
                let cap = params
                    .get("maxBytes")
                    .and_then(Value::as_u64)
                    .map(|v| (v as usize).clamp(1024, 256 * 1024))
                    .unwrap_or(64 * 1024);
                self.backend.files_preview(name, rp, cap)
            }
            _ => json!({ "ok": false, "error": format!("Unknown files action: {action}") }),
        };
        let target = params
            .get("path")
            .or_else(|| params.get("remotePath"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let ok = res.get("ok").and_then(Value::as_bool) == Some(true);
        self.store.append_log(if ok { "info" } else { "warn" }, "files", &format!("{action} {name} {target} ok={ok}"));
        res
    }

    pub fn export_log(&self, name: &str, output_path: &str, lines: Option<usize>, event_type: Option<&str>) -> Value {
        let res = self.backend.get_history(name, lines.unwrap_or(5000).max(1));
        let events = res.get("events").and_then(Value::as_array).cloned().unwrap_or_default();
        export_session_log_from_events(name, &events, output_path, lines, event_type)
    }
}
