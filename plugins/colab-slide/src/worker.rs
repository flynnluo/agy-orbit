//! Persistent LF-JSONL client supervising the Python asyncio Colab runtime worker.

use crate::types::now_ms;
use orbit_mcp::CancelToken;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const FAST_EXIT_MS: u64 = 5_000;
const RESPAWN_BACKOFF_MS: &[u64] = &[500, 1500, 3000];
const MAX_RECENT_STDERR: usize = 10;

type EventCallback = Arc<dyn Fn(&str, Value) + Send + Sync>;
type ExitCallback = Arc<dyn Fn(&str) + Send + Sync>;

struct PendingRpc {
    slot: Mutex<Option<Result<Value, String>>>,
    cv: Arc<Condvar>,
}

impl PendingRpc {
    fn new() -> Self {
        Self {
            slot: Mutex::new(None),
            cv: Arc::new(Condvar::new()),
        }
    }

    fn resolve(&self, val: Result<Value, String>) {
        if let Ok(mut g) = self.slot.lock() {
            if g.is_none() {
                *g = Some(val);
                self.cv.notify_all();
            }
        }
    }

    fn wait(&self, timeout_ms: u64, cancel: Option<&CancelToken>) -> Result<Value, WaitOutcome> {
        let _guard = cancel.map(|c| c.register_condvar(&self.cv));
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut g = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(res) = g.take() {
                return res.map_err(WaitOutcome::RpcError);
            }
            if cancel.is_some_and(CancelToken::is_cancelled) {
                return Err(WaitOutcome::Cancelled);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(WaitOutcome::TimedOut);
            }
            let (next, _) = self
                .cv
                .wait_timeout(g, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            g = next;
        }
    }
}

enum WaitOutcome {
    RpcError(String),
    Cancelled,
    TimedOut,
}

struct WorkerState {
    stdin: Option<ChildStdin>,
    child: Option<Arc<Mutex<Child>>>,
    next_id: u64,
    pending: HashMap<u64, Arc<PendingRpc>>,
    recent_stderr: VecDeque<String>,
    last_spawn_ms: u64,
    completed_any_rpc: bool,
    consecutive_fast_exits: usize,
    next_allowed_spawn_ms: u64,
    closing: bool,
    generation: u64,
}

pub struct WorkerClient {
    python_bin: String,
    worker_script: PathBuf,
    sibling_colab: Option<PathBuf>,
    state: Arc<Mutex<WorkerState>>,
    on_event: EventCallback,
    on_exit: ExitCallback,
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn sibling_colab_for(py: &str) -> Option<PathBuf> {
    let p = Path::new(py);
    let cand = p.parent()?.join("colab");
    if is_executable(&cand) {
        Some(cand)
    } else {
        None
    }
}

fn resolve_python_bin() -> String {
    if let Ok(explicit) = std::env::var("COLAB_PYTHON_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }

    let mut path_pythons: Vec<String> = Vec::new();
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let py = dir.join("python3");
            if is_executable(&py) {
                let s = py.to_string_lossy().into_owned();
                if sibling_colab_for(&s).is_some() {
                    return s;
                }
                path_pythons.push(s);
            }
        }
    }

    // Check macOS Python.framework installs (descending version string) preferring sibling `colab`.
    let fw_root = Path::new("/Library/Frameworks/Python.framework/Versions");
    if let Ok(entries) = fs::read_dir(fw_root) {
        let mut versions: Vec<(String, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if name == "Current" {
                    return None;
                }
                let py = e.path().join("bin/python3");
                if is_executable(&py) {
                    Some((name, py))
                } else {
                    None
                }
            })
            .collect();
        versions.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, py) in &versions {
            let s = py.to_string_lossy().into_owned();
            if sibling_colab_for(&s).is_some() {
                return s;
            }
        }
    }

    let mut fallbacks = vec![
        PathBuf::from("/opt/homebrew/bin/python3"),
        PathBuf::from("/usr/local/bin/python3"),
    ];
    if let Ok(home) = std::env::var("HOME") {
        fallbacks.push(Path::new(&home).join(".local/bin/python3"));
        fallbacks.push(Path::new(&home).join(".pyenv/shims/python3"));
    }
    for cand in fallbacks {
        if is_executable(&cand) {
            let s = cand.to_string_lossy().into_owned();
            if sibling_colab_for(&s).is_some() {
                return s;
            }
        }
    }

    path_pythons
        .into_iter()
        .next()
        .unwrap_or_else(|| "python3".to_owned())
}

fn resolve_worker_script() -> PathBuf {
    if let Ok(explicit) = std::env::var("COLAB_SLIDE_WORKER_SCRIPT") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let installed = dir.join("../worker/main.py");
            if installed.is_file() {
                return installed;
            }
            let adjacent = dir.join("worker/main.py");
            if adjacent.is_file() {
                return adjacent;
            }
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("worker/main.py")
}

impl WorkerClient {
    pub fn new(on_event: EventCallback, on_exit: ExitCallback) -> Self {
        let python_bin = resolve_python_bin();
        let sibling_colab = sibling_colab_for(&python_bin);
        let worker_script = resolve_worker_script();
        Self {
            python_bin,
            worker_script,
            sibling_colab,
            state: Arc::new(Mutex::new(WorkerState {
                stdin: None,
                child: None,
                next_id: 1,
                pending: HashMap::new(),
                recent_stderr: VecDeque::new(),
                last_spawn_ms: 0,
                completed_any_rpc: false,
                consecutive_fast_exits: 0,
                next_allowed_spawn_ms: 0,
                closing: false,
                generation: 0,
            })),
            on_event,
            on_exit,
        }
    }

    fn ensure_started_and_send(
        &self,
        method: &str,
        params: &Value,
        pending_entry: Option<Arc<PendingRpc>>,
    ) -> Result<u64, String> {
        let wait_ms = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.closing {
                return Err("Worker client is shutting down.".to_owned());
            }
            if st.stdin.is_some() {
                0
            } else {
                st.next_allowed_spawn_ms.saturating_sub(now_ms())
            }
        };
        if wait_ms > 0 {
            thread::sleep(Duration::from_millis(wait_ms));
        }

        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.closing {
            return Err("Worker client is shutting down.".to_owned());
        }
        if st.stdin.is_none() {
            let mut cmd = Command::new(&self.python_bin);
            cmd.arg("-u")
                .arg(&self.worker_script)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if std::env::var_os("COLAB_BIN").is_none() {
                if let Some(ref cb) = self.sibling_colab {
                    cmd.env("COLAB_BIN", cb);
                }
            }
            let mut child = cmd.spawn().map_err(|e| {
                format!(
                    "Failed to spawn Python worker ({} -u {}): {e}",
                    self.python_bin,
                    self.worker_script.display()
                )
            })?;
            let stdin = child.stdin.take().ok_or("Python worker stdin unavailable")?;
            let stdout = child.stdout.take().ok_or("Python worker stdout unavailable")?;
            let stderr = child.stderr.take().ok_or("Python worker stderr unavailable")?;

            st.generation += 1;
            let gen = st.generation;
            st.recent_stderr.clear();
            st.completed_any_rpc = false;
            st.last_spawn_ms = now_ms();
            st.stdin = Some(stdin);
            let child_arc = Arc::new(Mutex::new(child));
            st.child = Some(Arc::clone(&child_arc));

            let state_err = Arc::clone(&self.state);
            thread::Builder::new()
                .name("cs-worker-stderr".to_owned())
                .spawn(move || {
                    let reader = BufReader::new(stderr);
                    for line in reader.lines().map_while(Result::ok) {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(mut g) = state_err.lock() {
                            if g.generation == gen {
                                g.recent_stderr.push_back(trimmed.to_owned());
                                while g.recent_stderr.len() > MAX_RECENT_STDERR {
                                    g.recent_stderr.pop_front();
                                }
                            }
                        }
                        eprintln!("[colab-slide] {trimmed}");
                    }
                })
                .ok();

            let state_out = Arc::clone(&self.state);
            let on_event = Arc::clone(&self.on_event);
            let on_exit = Arc::clone(&self.on_exit);
            thread::Builder::new()
                .name("cs-worker-stdout".to_owned())
                .spawn(move || {
                    let mut reader = BufReader::new(stdout);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line) {
                            Ok(0) => break,
                            Ok(_) => {
                                let trimmed = line.trim();
                                if trimmed.is_empty() {
                                    continue;
                                }
                                let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                                    eprintln!(
                                        "[colab-slide] [worker-client] dropped non-JSON frame: {}",
                                        &trimmed[..trimmed.len().min(200)]
                                    );
                                    continue;
                                };
                                if let Some(evt) = msg.get("event").and_then(Value::as_str) {
                                    let data = msg.get("data").cloned().unwrap_or_else(|| json!({}));
                                    on_event(evt, data);
                                    continue;
                                }
                                if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                                    let entry = if let Ok(mut g) = state_out.lock() {
                                        g.completed_any_rpc = true;
                                        g.consecutive_fast_exits = 0;
                                        g.next_allowed_spawn_ms = 0;
                                        g.pending.remove(&id)
                                    } else {
                                        None
                                    };
                                    if let Some(p) = entry {
                                        let ok = msg.get("ok").and_then(Value::as_bool).unwrap_or(false);
                                        if ok {
                                            p.resolve(Ok(msg.get("result").cloned().unwrap_or_else(|| json!({}))));
                                        } else {
                                            let err = msg
                                                .get("error")
                                                .and_then(Value::as_str)
                                                .unwrap_or("Worker RPC failed")
                                                .to_owned();
                                            p.resolve(Err(err));
                                        }
                                    }
                                }
                            }
                            Err(_) => break,
                        }
                    }

                    let status_desc = child_arc
                        .lock()
                        .ok()
                        .and_then(|mut c| c.wait().ok())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "unknown".to_owned());

                    let (exit_msg, waiters, should_notify) = {
                        let mut g = state_out.lock().unwrap_or_else(|e| e.into_inner());
                        if g.generation != gen {
                            return;
                        }
                        g.stdin = None;
                        g.child = None;
                        let fast_exit =
                            now_ms().saturating_sub(g.last_spawn_ms) < FAST_EXIT_MS && !g.completed_any_rpc;
                        let mut msg = format!("Python worker exited (status={status_desc})");
                        if fast_exit {
                            let idx = g
                                .consecutive_fast_exits
                                .min(RESPAWN_BACKOFF_MS.len() - 1);
                            g.next_allowed_spawn_ms = now_ms() + RESPAWN_BACKOFF_MS[idx];
                            g.consecutive_fast_exits += 1;
                            let tail: String = g
                                .recent_stderr
                                .iter()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join(" | ");
                            if !tail.is_empty() {
                                let capped: String = tail.chars().take(400).collect();
                                msg.push_str(&format!(" — stderr: {capped}"));
                            }
                            msg.push_str(". Check COLAB_PYTHON_BIN and pip install -r worker/requirements.txt");
                        } else {
                            g.consecutive_fast_exits = 0;
                            g.next_allowed_spawn_ms = 0;
                        }
                        let waiters: Vec<Arc<PendingRpc>> = g.pending.drain().map(|(_, v)| v).collect();
                        (msg, waiters, !g.closing)
                    };

                    for w in waiters {
                        w.resolve(Err(exit_msg.clone()));
                    }
                    if should_notify {
                        on_exit(&exit_msg);
                    }
                })
                .ok();
        }

        let id = st.next_id;
        st.next_id += 1;
        let payload = format!(
            "{}\n",
            serde_json::to_string(&json!({ "id": id, "method": method, "params": params }))
                .map_err(|e| e.to_string())?
        );
        if let Some(p) = pending_entry {
            st.pending.insert(id, p);
        }
        let write_res = st
            .stdin
            .as_mut()
            .ok_or_else(|| "Python worker stdin closed".to_owned())
            .and_then(|s| {
                s.write_all(payload.as_bytes())
                    .and_then(|()| s.flush())
                    .map_err(|e| format!("Failed writing to Python worker: {e}"))
            });
        if let Err(err) = write_res {
            st.pending.remove(&id);
            return Err(err);
        }
        Ok(id)
    }

    fn send_cancel(&self, target_id: u64) {
        if let Ok(mut st) = self.state.lock() {
            if st.closing {
                return;
            }
            let cancel_id = st.next_id;
            st.next_id += 1;
            if let Some(stdin) = st.stdin.as_mut() {
                let line = format!(
                    "{}\n",
                    json!({ "id": cancel_id, "method": "cancel_rpc", "params": { "targetId": target_id } })
                );
                let _ = stdin.write_all(line.as_bytes()).and_then(|()| stdin.flush());
            }
        }
    }

    pub fn call(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
        cancel: Option<&CancelToken>,
    ) -> Result<Value, String> {
        if cancel.is_some_and(CancelToken::is_cancelled) {
            return Err(format!("RPC '{method}' aborted before start."));
        }
        let pending = Arc::new(PendingRpc::new());
        let id = self.ensure_started_and_send(method, &params, Some(Arc::clone(&pending)))?;

        match pending.wait(timeout_ms, cancel) {
            Ok(val) => Ok(val),
            Err(WaitOutcome::RpcError(err)) => Err(err),
            Err(WaitOutcome::Cancelled) => {
                if let Ok(mut st) = self.state.lock() {
                    st.pending.remove(&id);
                }
                self.send_cancel(id);
                Err(format!("Worker RPC '{method}' cancelled."))
            }
            Err(WaitOutcome::TimedOut) => {
                if let Ok(mut st) = self.state.lock() {
                    st.pending.remove(&id);
                }
                self.send_cancel(id);
                Err(format!("Worker RPC '{method}' timed out after {timeout_ms}ms"))
            }
        }
    }

    pub fn shutdown(&self) {
        let (child_opt, pending_ack) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.closing {
                return;
            }
            st.closing = true;
            let ack = Arc::new(PendingRpc::new());
            if st.stdin.is_some() {
                let id = st.next_id;
                st.next_id += 1;
                st.pending.insert(id, Arc::clone(&ack));
                let line = format!("{}\n", json!({ "id": id, "method": "shutdown", "params": {} }));
                if let Some(stdin) = st.stdin.as_mut() {
                    let _ = stdin.write_all(line.as_bytes()).and_then(|()| stdin.flush());
                }
            }
            (st.child.clone(), ack)
        };

        if child_opt.is_none() {
            return;
        }
        let _ = pending_ack.wait(2_500, None);

        // Close stdin to signal EOF to worker reader thread.
        if let Ok(mut st) = self.state.lock() {
            st.stdin = None;
        }

        if let Some(child_arc) = child_opt {
            let deadline = Instant::now() + Duration::from_millis(1_000);
            loop {
                if let Ok(mut c) = child_arc.lock() {
                    match c.try_wait() {
                        Ok(Some(_)) => return,
                        Ok(None) if Instant::now() >= deadline => {
                            let _ = c.kill();
                            let _ = c.wait();
                            return;
                        }
                        Ok(None) => {}
                        Err(_) => return,
                    }
                }
                thread::sleep(Duration::from_millis(25));
            }
        }
    }
}
