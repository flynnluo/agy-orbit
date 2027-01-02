//! Lazy persistent LF-JSONL client supervising the slim Python `colab_cli` RPC shim.

use crate::ssh::sibling_colab_for;
use crate::types::now_ms;
use crate::util::is_executable;
use crate::mcp_stdio::CancelToken;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const FAST_EXIT_MS: u64 = 5_000;
const RESPAWN_BACKOFF_MS: &[u64] = &[500, 1500, 3000];
const MAX_RECENT_STDERR: usize = 10;
const MAX_SHIM_LINE_BYTES: usize = 64 * 1024 * 1024;
const MAX_CONSECUTIVE_TIMEOUTS: u32 = 3;
const SHIM_PROTOCOL_VERSION: u64 = 1;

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

struct ShimState {
    stdin: Option<ChildStdin>,
    child: Option<Arc<Mutex<Child>>>,
    next_id: u64,
    pending: HashMap<u64, Arc<PendingRpc>>,
    recent_stderr: VecDeque<String>,
    last_spawn_ms: u64,
    completed_any_rpc: bool,
    consecutive_fast_exits: usize,
    consecutive_timeouts: u32,
    protocol_checked: bool,
    next_allowed_spawn_ms: u64,
    closing: bool,
    generation: u64,
}

pub struct ShimClient {
    pub python_bin: String,
    pub worker_script: PathBuf,
    pub sibling_colab: Option<PathBuf>,
    state: Arc<Mutex<ShimState>>,
    on_event: EventCallback,
    on_exit: ExitCallback,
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
    let fw_root = std::path::Path::new("/Library/Frameworks/Python.framework/Versions");
    if let Ok(entries) = fs::read_dir(fw_root) {
        let mut versions: Vec<(String, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if name == "Current" {
                    return None;
                }
                let py = e.path().join("bin/python3");
                is_executable(&py).then_some((name, py))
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
    if let Some(home) = crate::util::home_dir() {
        fallbacks.push(home.join(".local/bin/python3"));
        fallbacks.push(home.join(".pyenv/shims/python3"));
    }
    for cand in fallbacks {
        if is_executable(&cand) {
            let s = cand.to_string_lossy().into_owned();
            if sibling_colab_for(&s).is_some() {
                return s;
            }
        }
    }
    path_pythons.into_iter().next().unwrap_or_else(|| "python3".to_owned())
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

impl ShimClient {
    pub fn new(on_event: EventCallback, on_exit: ExitCallback) -> Self {
        let python_bin = resolve_python_bin();
        let sibling_colab = sibling_colab_for(&python_bin);
        let worker_script = resolve_worker_script();
        Self {
            python_bin,
            worker_script,
            sibling_colab,
            state: Arc::new(Mutex::new(ShimState {
                stdin: None,
                child: None,
                next_id: 1,
                pending: HashMap::new(),
                recent_stderr: VecDeque::new(),
                last_spawn_ms: 0,
                completed_any_rpc: false,
                consecutive_fast_exits: 0,
                consecutive_timeouts: 0,
                protocol_checked: false,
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
                return Err("Shim client is shutting down.".to_owned());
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
            return Err("Shim client is shutting down.".to_owned());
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
                    "Failed to spawn Python shim ({} -u {}): {e}",
                    self.python_bin,
                    self.worker_script.display()
                )
            })?;
            let stdin = child.stdin.take().ok_or("Python shim stdin unavailable")?;
            let stdout = child.stdout.take().ok_or("Python shim stdout unavailable")?;
            let stderr = child.stderr.take().ok_or("Python shim stderr unavailable")?;

            st.generation += 1;
            let gen = st.generation;
            st.recent_stderr.clear();
            st.completed_any_rpc = false;
            st.consecutive_timeouts = 0;
            st.protocol_checked = false;
            st.last_spawn_ms = now_ms();
            st.stdin = Some(stdin);
            let child_arc = Arc::new(Mutex::new(child));
            st.child = Some(Arc::clone(&child_arc));

            let state_err = Arc::clone(&self.state);
            thread::Builder::new()
                .name("cs-shim-stderr".to_owned())
                .spawn(move || {
                    for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let safe = crate::util::redact_secrets(trimmed);
                        if let Ok(mut g) = state_err.lock() {
                            if g.generation == gen {
                                g.recent_stderr.push_back(safe.clone());
                                while g.recent_stderr.len() > MAX_RECENT_STDERR {
                                    g.recent_stderr.pop_front();
                                }
                            }
                        }
                        eprintln!("[colab-slide] {safe}");
                    }
                })
                .ok();

            let state_out = Arc::clone(&self.state);
            let on_event = Arc::clone(&self.on_event);
            let on_exit = Arc::clone(&self.on_exit);
            thread::Builder::new()
                .name("cs-shim-stdout".to_owned())
                .spawn(move || {
                    let mut reader = BufReader::new(stdout);
                    let mut buf = Vec::<u8>::with_capacity(4096);
                    loop {
                        buf.clear();
                        let read_res = reader.by_ref().take(MAX_SHIM_LINE_BYTES as u64 + 1).read_until(b'\n', &mut buf);
                        match read_res {
                            Ok(0) => break,
                            Ok(n) => {
                                if n > MAX_SHIM_LINE_BYTES {
                                    eprintln!("[colab-slide] shim stdout frame exceeded {MAX_SHIM_LINE_BYTES}B limit; restarting worker");
                                    break;
                                }
                                let Ok(raw_str) = std::str::from_utf8(&buf) else {
                                    eprintln!("[colab-slide] ignoring non-UTF8 shim stdout frame");
                                    continue;
                                };
                                let trimmed = raw_str.trim();
                                if trimmed.is_empty() {
                                    continue;
                                }
                                let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                                    let preview: String = trimmed.chars().take(120).collect();
                                    eprintln!("[colab-slide] ignoring non-JSON shim stdout frame: {}", crate::util::redact_secrets(&preview));
                                    continue;
                                };
                                if let Some(evt) = msg.get("event").and_then(Value::as_str) {
                                    if let Ok(mut g) = state_out.lock() {
                                        if g.generation == gen {
                                            g.consecutive_timeouts = 0;
                                        }
                                    }
                                    on_event(evt, msg.get("data").cloned().unwrap_or_else(|| json!({})));
                                    continue;
                                }
                                if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                                    let ok = msg.get("ok").and_then(Value::as_bool).unwrap_or(false);
                                    let entry = state_out.lock().ok().and_then(|mut g| {
                                        if g.generation == gen {
                                            g.consecutive_timeouts = 0;
                                            if ok {
                                                g.completed_any_rpc = true;
                                                g.consecutive_fast_exits = 0;
                                                g.next_allowed_spawn_ms = 0;
                                            }
                                        }
                                        g.pending.remove(&id)
                                    });
                                    if let Some(p) = entry {
                                        if ok {
                                            p.resolve(Ok(msg.get("result").cloned().unwrap_or_else(|| json!({}))));
                                        } else {
                                            let err = msg
                                                .get("error")
                                                .and_then(Value::as_str)
                                                .unwrap_or("Shim RPC failed")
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
                        let mut msg = format!("Python shim exited (status={status_desc})");
                        if fast_exit {
                            let idx = g.consecutive_fast_exits.min(RESPAWN_BACKOFF_MS.len() - 1);
                            g.next_allowed_spawn_ms = now_ms() + RESPAWN_BACKOFF_MS[idx];
                            g.consecutive_fast_exits += 1;
                            let tail: String = g.recent_stderr.iter().cloned().collect::<Vec<_>>().join(" | ");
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
            .ok_or_else(|| "Python shim stdin closed".to_owned())
            .and_then(|s| {
                s.write_all(payload.as_bytes())
                    .and_then(|()| s.flush())
                    .map_err(|e| format!("Failed writing to Python shim: {e}"))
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

    fn kill_stuck_worker(&self, reason: &str) {
        let (child_opt, waiters, should_notify) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.closing {
                return;
            }
            st.generation += 1;
            st.stdin = None;
            st.consecutive_timeouts = 0;
            st.protocol_checked = false;
            let child = st.child.take();
            let waiters: Vec<Arc<PendingRpc>> = st.pending.drain().map(|(_, v)| v).collect();
            (child, waiters, true)
        };
        if let Some(ch) = child_opt {
            if let Ok(mut c) = ch.lock() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        for w in waiters {
            w.resolve(Err(reason.to_owned()));
        }
        if should_notify {
            (self.on_exit)(reason);
        }
    }

    fn verify_protocol_if_needed(&self, cancel: Option<&CancelToken>) -> Result<(), String> {
        let already = self
            .state
            .lock()
            .map(|g| g.stdin.is_some() && g.protocol_checked)
            .unwrap_or(false);
        if already {
            return Ok(());
        }
        let pending = Arc::new(PendingRpc::new());
        let id = self.ensure_started_and_send(
            "hello",
            &json!({ "protocol": SHIM_PROTOCOL_VERSION }),
            Some(Arc::clone(&pending)),
        )?;
        match pending.wait(5_000, cancel) {
            Ok(val) => {
                if let Some(proto) = val.get("protocol").and_then(Value::as_u64) {
                    if proto != SHIM_PROTOCOL_VERSION {
                        let msg = format!(
                            "Python shim protocol mismatch: expected v{SHIM_PROTOCOL_VERSION}, got v{proto}"
                        );
                        self.kill_stuck_worker(&msg);
                        return Err(msg);
                    }
                }
                if let Ok(mut st) = self.state.lock() {
                    st.protocol_checked = true;
                }
                Ok(())
            }
            Err(WaitOutcome::RpcError(_)) => {
                // Legacy / minimal mock shims may reject unknown `hello`; allow proceeding.
                if let Ok(mut st) = self.state.lock() {
                    st.protocol_checked = true;
                }
                Ok(())
            }
            Err(WaitOutcome::Cancelled) => {
                if let Ok(mut st) = self.state.lock() {
                    st.pending.remove(&id);
                }
                self.send_cancel(id);
                Err("Shim RPC 'hello' cancelled.".to_owned())
            }
            Err(WaitOutcome::TimedOut) => {
                if let Ok(mut st) = self.state.lock() {
                    st.pending.remove(&id);
                }
                let msg = "Python shim failed to respond to protocol handshake within 5s; restarted.".to_owned();
                self.kill_stuck_worker(&msg);
                Err(msg)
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
        if method != "hello" {
            self.verify_protocol_if_needed(cancel)?;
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
                Err(format!("Shim RPC '{method}' cancelled."))
            }
            Err(WaitOutcome::TimedOut) => {
                let tripped = self
                    .state
                    .lock()
                    .map(|mut st| {
                        st.pending.remove(&id);
                        st.consecutive_timeouts += 1;
                        st.consecutive_timeouts >= MAX_CONSECUTIVE_TIMEOUTS
                    })
                    .unwrap_or(false);
                if tripped {
                    let msg = format!(
                        "Python shim unresponsive after {MAX_CONSECUTIVE_TIMEOUTS} consecutive timeouts; killed for respawn."
                    );
                    self.kill_stuck_worker(&msg);
                    return Err(msg);
                }
                self.send_cancel(id);
                Err(format!("Shim RPC '{method}' timed out after {timeout_ms}ms"))
            }
        }
    }

    pub fn shutdown(&self) {
        let (child_opt, pending_ack, sent_ok) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.closing {
                return;
            }
            st.closing = true;
            let ack = Arc::new(PendingRpc::new());
            let mut sent_ok = false;
            if st.stdin.is_some() {
                let id = st.next_id;
                st.next_id += 1;
                st.pending.insert(id, Arc::clone(&ack));
                let line = format!("{}\n", json!({ "id": id, "method": "shutdown", "params": {} }));
                if let Some(stdin) = st.stdin.as_mut() {
                    sent_ok = stdin.write_all(line.as_bytes()).and_then(|()| stdin.flush()).is_ok();
                }
            }
            (st.child.clone(), ack, sent_ok)
        };
        if child_opt.is_none() {
            return;
        }
        if sent_ok {
            let _ = pending_ack.wait(2_500, None);
        }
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
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::now_nanos;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn make_test_shim(script_src: &str) -> (ShimClient, PathBuf, Arc<AtomicUsize>) {
        let dir = std::env::temp_dir().join(format!(
            "colab-slide-shim-test-{}-{}",
            std::process::id(),
            now_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let script = dir.join("mock_worker.py");
        fs::write(&script, script_src).unwrap();
        let exits = Arc::new(AtomicUsize::new(0));
        let exits_c = Arc::clone(&exits);
        let client = ShimClient {
            python_bin: "python3".to_owned(),
            worker_script: script,
            sibling_colab: None,
            state: Arc::new(Mutex::new(ShimState {
                stdin: None,
                child: None,
                next_id: 1,
                pending: HashMap::new(),
                recent_stderr: VecDeque::new(),
                last_spawn_ms: 0,
                completed_any_rpc: false,
                consecutive_fast_exits: 0,
                consecutive_timeouts: 0,
                protocol_checked: false,
                next_allowed_spawn_ms: 0,
                closing: false,
                generation: 0,
            })),
            on_event: Arc::new(|_, _| {}),
            on_exit: Arc::new(move |_| {
                exits_c.fetch_add(1, Ordering::SeqCst);
            }),
        };
        (client, dir, exits)
    }

    #[test]
    fn watchdog_kills_and_respawns_after_consecutive_timeouts() {
        let script = r#"import json, sys, time
for raw in sys.stdin:
    req = json.loads(raw)
    rid, m = req["id"], req["method"]
    if m == "hello":
        print(json.dumps({"id": rid, "ok": True, "result": {"ok": True, "protocol": 1}}), flush=True)
    elif m == "shutdown":
        print(json.dumps({"id": rid, "ok": True, "result": {"ok": True}}), flush=True)
        break
    elif m == "hang":
        time.sleep(5)
    elif m == "ping":
        print(json.dumps({"id": rid, "ok": True, "result": {"pong": True}}), flush=True)
"#;
        let (shim, dir, exits) = make_test_shim(script);
        assert_eq!(shim.call("ping", json!({}), 2_000, None).unwrap()["pong"], true);

        // 3 consecutive timeouts trip the watchdog and kill the stuck child.
        assert!(shim.call("hang", json!({}), 80, None).is_err());
        assert!(shim.call("hang", json!({}), 80, None).is_err());
        let third = shim.call("hang", json!({}), 80, None).unwrap_err();
        assert!(third.contains("unresponsive"), "expected watchdog kill msg, got: {third}");
        assert!(exits.load(Ordering::SeqCst) >= 1);

        // Next call respawns a fresh worker and succeeds immediately.
        assert_eq!(shim.call("ping", json!({}), 2_000, None).unwrap()["pong"], true);

        shim.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn protocol_mismatch_fails_fast() {
        let script = r#"import json, sys
for raw in sys.stdin:
    req = json.loads(raw)
    rid, m = req["id"], req["method"]
    if m == "hello":
        print(json.dumps({"id": rid, "ok": True, "result": {"ok": True, "protocol": 99}}), flush=True)
"#;
        let (shim, dir, _) = make_test_shim(script);
        let err = shim.call("ping", json!({}), 2_000, None).unwrap_err();
        assert!(err.contains("protocol mismatch"), "got: {err}");
        shim.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }
}
