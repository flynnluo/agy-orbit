//! Self-contained MCP stdio transport, request router, cancel token, and ring event log for colab-slide.

use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

static NEXT_REQ_GEN: AtomicU64 = AtomicU64::new(1);

pub const MCP_APP_MIME: &str = "text/html;profile=mcp-app";
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &[
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];

pub const PARSE_ERROR: i32 = -32700;
pub const INVALID_REQUEST: i32 = -32600;
pub const METHOD_NOT_FOUND: i32 = -32601;
pub const INVALID_PARAMS: i32 = -32602;
pub const INTERNAL_ERROR: i32 = -32603;

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_CONTENT_LENGTH: usize = 16 * 1024 * 1024;
const MAX_BUFFER_BYTES: usize = 32 * 1024 * 1024;
const MAX_IN_FLIGHT_STANDARD: usize = 24;
const MAX_IN_FLIGHT_LONG_POLL: usize = 16;
const SHUTDOWN_DRAIN_TIMEOUT: Duration = Duration::from_millis(1_500);
const SERVER_BUSY_CODE: i32 = -32000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
}

impl RpcError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
    pub fn method_not_found(message: impl Into<String>) -> Self {
        Self::new(METHOD_NOT_FOUND, message)
    }
    pub fn invalid_params(message: impl Into<String>) -> Self {
        Self::new(INVALID_PARAMS, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(INTERNAL_ERROR, message)
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl Error for RpcError {}

pub fn negotiate_protocol_version(requested: Option<&str>) -> &'static str {
    let req = requested.unwrap_or("");
    SUPPORTED_PROTOCOL_VERSIONS
        .iter()
        .copied()
        .find(|&v| v == req)
        .unwrap_or(MCP_PROTOCOL_VERSION)
}

#[derive(Debug, Clone, Copy)]
pub struct UiResourceSpec {
    pub uri: &'static str,
    pub name: &'static str,
    pub embedded_html: &'static str,
    pub dev_html_env: Option<&'static str>,
    pub prefers_border: bool,
    pub scrollable: Option<bool>,
}

impl UiResourceSpec {
    pub fn load_html(&self) -> String {
        if let Some(env_key) = self.dev_html_env {
            if let Ok(path) = std::env::var(env_key) {
                let trimmed = path.trim();
                if !trimmed.is_empty() {
                    if let Ok(contents) = fs::read_to_string(trimmed) {
                        return contents;
                    }
                }
            }
        }
        self.embedded_html.to_owned()
    }

    pub fn meta(&self) -> Value {
        let mut meta = Map::new();
        meta.insert("ui".to_owned(), json!({ "prefersBorder": self.prefers_border }));
        if let Some(scrollable) = self.scrollable {
            meta.insert("com.google.antigravity/ui".to_owned(), json!({ "scrollable": scrollable }));
        }
        Value::Object(meta)
    }

    pub fn list_entry(&self) -> Value {
        json!({ "uri": self.uri, "name": self.name, "mimeType": MCP_APP_MIME, "_meta": self.meta() })
    }

    pub fn read_result(&self) -> Value {
        json!({ "contents": [{ "uri": self.uri, "mimeType": MCP_APP_MIME, "text": self.load_html(), "_meta": self.meta() }] })
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Entrypoint {
    AuxPane { title: &'static str, hide_floating_composer: bool },
    Global { title: &'static str },
}

impl Entrypoint {
    pub fn to_json(self) -> Value {
        match self {
            Self::AuxPane { title, hide_floating_composer } => {
                let mut obj = Map::new();
                obj.insert("type".to_owned(), json!("aux_pane"));
                obj.insert("title".to_owned(), json!(title));
                if hide_floating_composer {
                    obj.insert("hideFloatingComposer".to_owned(), json!(true));
                }
                Value::Object(obj)
            }
            Self::Global { title } => json!({ "type": "global", "title": title }),
        }
    }
}

pub fn tool_meta_with_ui(resource_uri: &str, entrypoints: &[Entrypoint]) -> Value {
    let mut meta = Map::new();
    meta.insert("ui".to_owned(), json!({ "resourceUri": resource_uri }));
    if !entrypoints.is_empty() {
        let eps: Vec<Value> = entrypoints.iter().copied().map(Entrypoint::to_json).collect();
        meta.insert("com.google.antigravity/ui".to_owned(), json!({ "entrypoints": eps }));
    }
    Value::Object(meta)
}

pub fn tool_meta_app_only() -> Value {
    json!({ "ui": { "visibility": ["app"] } })
}

pub fn tool_result(text: impl Into<String>, structured: Option<Value>, is_error: bool) -> Value {
    let mut map = Map::new();
    map.insert("content".to_owned(), json!([{ "type": "text", "text": text.into() }]));
    if let Some(sc) = structured {
        map.insert("structuredContent".to_owned(), sc);
    }
    if is_error {
        map.insert("isError".to_owned(), json!(true));
    }
    Value::Object(map)
}

pub fn trim_opt(args: &Map<String, Value>, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn opt_bool_or(args: &Map<String, Value>, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

pub fn opt_f64_or(args: &Map<String, Value>, key: &str, default: f64) -> f64 {
    args.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(default)
}

pub fn tool_ok(text: impl Into<String>, structured: Option<Value>) -> Value {
    tool_result(text, structured, false)
}

pub fn tool_fail(msg: impl Into<String>) -> Value {
    let m = msg.into();
    tool_result(m.clone(), Some(json!({ "error": m })), true)
}

#[derive(Debug, Clone, Copy)]
pub struct ServerInfo {
    pub name: &'static str,
    pub version: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FramingMode {
    Newline,
    ContentLength,
}

#[derive(Debug, Clone)]
pub struct JsonRpcRequest {
    pub method: String,
    pub params: Option<Value>,
}

#[derive(Debug)]
struct CancelState {
    cancelled: AtomicBool,
    next_id: AtomicU64,
    waiters: Mutex<Vec<(u64, Weak<Condvar>)>>,
}

#[derive(Debug, Clone)]
pub struct CancelToken(Arc<CancelState>);

impl Default for CancelToken {
    fn default() -> Self {
        Self(Arc::new(CancelState {
            cancelled: AtomicBool::new(false),
            next_id: AtomicU64::new(1),
            waiters: Mutex::new(Vec::new()),
        }))
    }
}

pub struct CancelGuard {
    state: Option<Arc<CancelState>>,
    id: u64,
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            if let Ok(mut waiters) = state.waiters.lock() {
                waiters.retain(|(id, w)| *id != self.id && w.strong_count() > 0);
            }
        }
    }
}

impl CancelToken {
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::SeqCst);
        let to_notify: Vec<Arc<Condvar>> = {
            let mut waiters = self.0.waiters.lock().unwrap_or_else(|e| e.into_inner());
            waiters.drain(..).filter_map(|(_, w)| w.upgrade()).collect()
        };
        for cv in to_notify {
            cv.notify_all();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::SeqCst)
    }

    pub fn register_condvar(&self, cv: &Arc<Condvar>) -> CancelGuard {
        if self.is_cancelled() {
            return CancelGuard { state: None, id: 0 };
        }
        let id = self.0.next_id.fetch_add(1, Ordering::Relaxed);
        let mut waiters = self.0.waiters.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_cancelled() {
            drop(waiters);
            cv.notify_all();
            return CancelGuard { state: None, id: 0 };
        }
        waiters.retain(|(_, w)| w.strong_count() > 0);
        waiters.push((id, Arc::downgrade(cv)));
        CancelGuard { state: Some(Arc::clone(&self.0)), id }
    }
}

#[derive(Debug, Clone)]
pub struct RequestContext {
    pub cancel: CancelToken,
}

pub fn dispatch_mcp<T, C>(
    info: ServerInfo,
    ui: &UiResourceSpec,
    tools_list: T,
    req: JsonRpcRequest,
    on_call_tool: C,
) -> Result<Value, RpcError>
where
    T: FnOnce() -> Value,
    C: FnOnce(&str, Map<String, Value>) -> Result<Value, RpcError>,
{
    let params = req.params.unwrap_or_else(|| json!({}));
    match req.method.as_str() {
        "initialize" => {
            let version = negotiate_protocol_version(params.get("protocolVersion").and_then(Value::as_str));
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {
                    "tools": { "listChanged": false },
                    "resources": { "listChanged": false, "subscribe": false }
                },
                "serverInfo": { "name": info.name, "version": info.version }
            }))
        }
        "notifications/initialized" | "initialized" | "ping" => Ok(json!({})),
        "tools/list" => Ok(tools_list()),
        "resources/list" => Ok(json!({ "resources": [ui.list_entry()] })),
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
            if uri != ui.uri {
                return Err(RpcError::new(-32002, format!("Resource not found: {uri}")));
            }
            Ok(ui.read_result())
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args_map = match params.get("arguments") {
                None => Map::new(),
                Some(Value::Object(m)) => m.clone(),
                Some(_) => return Err(RpcError::invalid_params("Tool arguments must be an object")),
            };
            on_call_tool(name, args_map)
        }
        other => Err(RpcError::method_not_found(format!("Method not found: {other}"))),
    }
}

#[allow(dead_code)]
struct RingInner<T> {
    seq: u64,
    entries: VecDeque<(u64, T)>,
}

#[allow(dead_code)]
pub struct RingEventLog<T> {
    inner: Mutex<RingInner<T>>,
    cv: Arc<Condvar>,
    limit: usize,
}

#[allow(dead_code)]
impl<T: Clone> RingEventLog<T> {
    pub fn new(limit: usize) -> Self {
        Self {
            inner: Mutex::new(RingInner { seq: 0, entries: VecDeque::new() }),
            cv: Arc::new(Condvar::new()),
            limit: limit.max(1),
        }
    }

    pub fn push_with<F: FnOnce(u64) -> T>(&self, build: F) -> u64 {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.seq += 1;
        let seq = g.seq;
        let item = build(seq);
        g.entries.push_back((seq, item));
        while g.entries.len() > self.limit {
            g.entries.pop_front();
        }
        drop(g);
        self.cv.notify_all();
        seq
    }

    pub fn snapshot_since<P: Fn(&T) -> bool>(&self, cursor: u64, pred: P) -> (u64, bool, Vec<T>) {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let oldest = g.entries.front().map_or(g.seq + 1, |(s, _)| *s);
        let reset = cursor > 0 && (cursor > g.seq || cursor + 1 < oldest);
        if reset {
            return (g.seq, true, Vec::new());
        }
        let items = g.entries.iter().filter(|(s, item)| *s > cursor && pred(item)).map(|(_, item)| item.clone()).collect();
        (g.seq, false, items)
    }

    pub fn wait_for_change(&self, cursor: u64, timeout: Duration, cancel: Option<&CancelToken>, stop: Option<&AtomicBool>) {
        if timeout.is_zero() {
            return;
        }
        let _guard = cancel.map(|c| c.register_condvar(&self.cv));
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.seq > cursor || cancel.is_some_and(CancelToken::is_cancelled) || stop.is_some_and(|s| s.load(Ordering::SeqCst)) {
            return;
        }
        let _ = self.cv.wait_timeout(g, timeout);
    }
}

#[derive(Default)]
struct DrainCounts {
    standard: usize,
    long_poll: usize,
}

impl DrainCounts {
    fn total(&self) -> usize {
        self.standard + self.long_poll
    }

    fn try_acquire(&mut self, long_poll: bool) -> Result<(), usize> {
        if long_poll {
            if self.long_poll >= MAX_IN_FLIGHT_LONG_POLL {
                return Err(MAX_IN_FLIGHT_LONG_POLL);
            }
            self.long_poll += 1;
        } else {
            if self.standard >= MAX_IN_FLIGHT_STANDARD {
                return Err(MAX_IN_FLIGHT_STANDARD);
            }
            self.standard += 1;
        }
        Ok(())
    }

    fn release(&mut self, long_poll: bool) {
        if long_poll {
            self.long_poll = self.long_poll.saturating_sub(1);
        } else {
            self.standard = self.standard.saturating_sub(1);
        }
    }
}

fn is_long_poll_request(req: &JsonRpcRequest) -> bool {
    if req.method != "tools/call" {
        return false;
    }
    let Some(params) = req.params.as_ref().and_then(Value::as_object) else {
        return false;
    };
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    if name == "ui_poll_events" {
        return true;
    }
    if name == "colab_job" {
        return params
            .get("arguments")
            .and_then(Value::as_object)
            .and_then(|a| a.get("action"))
            .and_then(Value::as_str)
            == Some("wait");
    }
    false
}

struct ActiveGuard {
    key: Option<(String, u64)>,
    long_poll: bool,
    in_flight: Arc<Mutex<HashMap<String, (u64, CancelToken)>>>,
    drain: Arc<(Mutex<DrainCounts>, Condvar)>,
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        if let Some((k, gen)) = self.key.take() {
            if let Ok(mut guard) = self.in_flight.lock() {
                if guard.get(&k).is_some_and(|(cur_gen, _)| *cur_gen == gen) {
                    guard.remove(&k);
                }
            }
        }
        let (lock, cv) = &*self.drain;
        let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
        active.release(self.long_poll);
        if active.total() == 0 {
            cv.notify_all();
        }
    }
}

fn cancel_and_drain(
    in_flight: &Arc<Mutex<HashMap<String, (u64, CancelToken)>>>,
    drain: &Arc<(Mutex<DrainCounts>, Condvar)>,
    timeout: Duration,
) {
    if let Ok(guard) = in_flight.lock() {
        for (_, tok) in guard.values() {
            tok.cancel();
        }
    }
    let (lock, cv) = &**drain;
    let deadline = Instant::now() + timeout;
    let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
    while active.total() > 0 {
        let Some(rem) = deadline.checked_duration_since(Instant::now()) else { break; };
        let (guard, wait_res) = cv.wait_timeout(active, rem).unwrap_or_else(|e| e.into_inner());
        active = guard;
        if wait_res.timed_out() {
            break;
        }
    }
}

fn id_key(id: &Value) -> Option<String> {
    match id {
        Value::String(s) => Some(format!("s:{s}")),
        Value::Number(n) => Some(format!("n:{n}")),
        _ => None,
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn starts_with_content_length(buf: &[u8]) -> bool {
    const PREFIX: &[u8] = b"content-length:";
    buf.len() >= PREFIX.len() && buf[..PREFIX.len()].eq_ignore_ascii_case(PREFIX)
}

fn parse_content_length(header: &str) -> Option<usize> {
    for line in header.lines() {
        if let Some((name, rest)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                let digits = rest.trim();
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    return digits.parse::<usize>().ok();
                }
                return None;
            }
        }
    }
    None
}

fn write_frame<W: Write>(writer: &mut W, mode: FramingMode, obj: &Value) -> io::Result<()> {
    let payload = serde_json::to_string(obj).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    match mode {
        FramingMode::ContentLength => write!(writer, "Content-Length: {}\r\n\r\n{}", payload.len(), payload)?,
        FramingMode::Newline => {
            writer.write_all(payload.as_bytes())?;
            writer.write_all(b"\n")?;
        }
    }
    writer.flush()
}

fn emit_json<W: Write>(out: &Arc<Mutex<(W, FramingMode)>>, mode: Option<FramingMode>, obj: &Value) {
    if let Ok(mut guard) = out.lock() {
        let effective = mode.unwrap_or(guard.1);
        let _ = write_frame(&mut guard.0, effective, obj);
    }
}

fn error_envelope(id: Value, code: i32, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

enum FrameParse {
    Message(FramingMode, Vec<u8>),
    Skip,
    NeedMore,
}

fn next_frame<W: Write>(buffer: &mut Vec<u8>, out: &Arc<Mutex<(W, FramingMode)>>) -> FrameParse {
    if buffer.is_empty() {
        return FrameParse::NeedMore;
    }
    if starts_with_content_length(buffer) {
        let crlf = find_subslice(buffer, b"\r\n\r\n");
        let lf = find_subslice(buffer, b"\n\n");
        let (header_end, sep_len) = match (crlf, lf) {
            (Some(a), Some(b)) if a < b => (a, 4),
            (Some(a), None) => (a, 4),
            (_, Some(b)) => (b, 2),
            (None, None) => {
                if buffer.len() > MAX_HEADER_BYTES {
                    buffer.clear();
                    emit_json(out, Some(FramingMode::ContentLength), &error_envelope(Value::Null, INVALID_REQUEST, "Content-Length header too large"));
                }
                return FrameParse::NeedMore;
            }
        };
        let header = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
        let Some(length) = parse_content_length(&header) else {
            buffer.drain(..header_end + sep_len);
            emit_json(out, Some(FramingMode::ContentLength), &error_envelope(Value::Null, INVALID_REQUEST, "Missing or invalid Content-Length header"));
            return FrameParse::Skip;
        };
        if length > MAX_CONTENT_LENGTH {
            buffer.clear();
            emit_json(out, Some(FramingMode::ContentLength), &error_envelope(Value::Null, INVALID_REQUEST, format!("Invalid or oversized Content-Length: {length}")));
            return FrameParse::NeedMore;
        }
        let total = header_end + sep_len + length;
        if buffer.len() < total {
            return FrameParse::NeedMore;
        }
        let body = buffer[header_end + sep_len..total].to_vec();
        buffer.drain(..total);
        return FrameParse::Message(FramingMode::ContentLength, body);
    }
    if buffer.len() < 15 && b"content-length:"[..buffer.len()].eq_ignore_ascii_case(buffer) {
        return FrameParse::NeedMore;
    }
    let Some(nl_idx) = buffer.iter().position(|&b| b == b'\n') else {
        if buffer.len() > MAX_BUFFER_BYTES {
            buffer.clear();
            emit_json(out, Some(FramingMode::Newline), &error_envelope(Value::Null, INVALID_REQUEST, "Incoming message exceeds maximum buffer size"));
        }
        return FrameParse::NeedMore;
    };
    let mut line = buffer.drain(..=nl_idx).collect::<Vec<u8>>();
    line.pop();
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    if line.iter().all(u8::is_ascii_whitespace) {
        return FrameParse::Skip;
    }
    FrameParse::Message(FramingMode::Newline, line)
}

fn is_inline_control_method(method: &str) -> bool {
    matches!(method, "initialize" | "notifications/initialized" | "initialized" | "ping" | "tools/list" | "resources/list" | "resources/read")
}

fn send_reply<W: Write + Send + 'static>(
    out: &Arc<Mutex<(W, FramingMode)>>,
    mode: FramingMode,
    is_notification: bool,
    raw_id: Option<Value>,
    response: Result<Value, RpcError>,
) {
    if is_notification {
        return;
    }
    let reply_id = raw_id.unwrap_or(Value::Null);
    let envelope = match response {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": reply_id, "result": result }),
        Err(err) => error_envelope(reply_id, err.code, err.message),
    };
    emit_json(out, Some(mode), &envelope);
}

fn dispatch_raw<W, F>(
    raw: &[u8],
    mode: FramingMode,
    handler: &Arc<F>,
    out: &Arc<Mutex<(W, FramingMode)>>,
    in_flight: &Arc<Mutex<HashMap<String, (u64, CancelToken)>>>,
    drain: &Arc<(Mutex<DrainCounts>, Condvar)>,
) where
    W: Write + Send + 'static,
    F: Fn(JsonRpcRequest, RequestContext) -> Result<Value, RpcError> + Send + Sync + 'static,
{
    if let Ok(mut guard) = out.lock() {
        guard.1 = mode;
    }
    let value: Value = match serde_json::from_slice(raw) {
        Ok(v) => v,
        Err(_) => {
            emit_json(out, Some(mode), &error_envelope(Value::Null, PARSE_ERROR, "Parse error"));
            return;
        }
    };
    let Some(obj) = value.as_object() else {
        emit_json(out, Some(mode), &error_envelope(Value::Null, INVALID_REQUEST, "Invalid Request"));
        return;
    };
    let has_id = obj.contains_key("id");
    let raw_id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str).map(str::to_owned) else {
        let candidate_id = match &raw_id {
            Some(v @ (Value::String(_) | Value::Number(_) | Value::Null)) => v.clone(),
            _ => Value::Null,
        };
        emit_json(out, Some(mode), &error_envelope(candidate_id, INVALID_REQUEST, "Invalid Request"));
        return;
    };
    let params = obj.get("params").cloned();
    if method == "notifications/cancelled" {
        if let Some(key) = params.as_ref().and_then(|p| p.get("requestId")).and_then(id_key) {
            if let Ok(guard) = in_flight.lock() {
                if let Some((_, token)) = guard.get(&key) {
                    token.cancel();
                }
            }
        }
        return;
    }
    let req = JsonRpcRequest { method, params };
    let is_notification = !has_id;
    let cancel = CancelToken::default();
    if is_inline_control_method(&req.method) {
        let response = handler(req, RequestContext { cancel });
        send_reply(out, mode, is_notification, raw_id, response);
        return;
    }
    let long_poll = is_long_poll_request(&req);
    {
        let (lock, _) = &**drain;
        let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(limit) = active.try_acquire(long_poll) {
            drop(active);
            let pool = if long_poll { "long-poll" } else { "standard" };
            send_reply(out, mode, is_notification, raw_id, Err(RpcError::new(SERVER_BUSY_CODE, format!("Server busy: reached max concurrent {pool} requests ({limit})"))));
            return;
        }
    }
    let gen = NEXT_REQ_GEN.fetch_add(1, Ordering::Relaxed);
    let key = raw_id.as_ref().and_then(id_key).map(|k| (k, gen));
    if let Some((k, g)) = &key {
        if let Ok(mut guard) = in_flight.lock() {
            guard.insert(k.clone(), (*g, cancel.clone()));
        }
    }
    let handler_ref = Arc::clone(handler);
    let out_ref = Arc::clone(out);
    let in_flight_ref = Arc::clone(in_flight);
    let drain_ref = Arc::clone(drain);
    let raw_id_fallback = raw_id.clone();
    let spawn_res = thread::Builder::new().spawn(move || {
        let _guard = ActiveGuard { key, long_poll, in_flight: in_flight_ref, drain: drain_ref };
        let response = handler_ref(req, RequestContext { cancel });
        send_reply(&out_ref, mode, is_notification, raw_id, response);
    });
    if let Err(err) = spawn_res {
        let (lock, cv) = &**drain;
        let mut active = lock.lock().unwrap_or_else(|e| e.into_inner());
        active.release(long_poll);
        if active.total() == 0 {
            cv.notify_all();
        }
        drop(active);
        send_reply(out, mode, is_notification, raw_id_fallback, Err(RpcError::internal(format!("Failed to spawn request handler: {err}"))));
    }
}

pub fn serve_stdio<F>(handler: F) -> io::Result<()>
where
    F: Fn(JsonRpcRequest, RequestContext) -> Result<Value, RpcError> + Send + Sync + 'static,
{
    let mut reader = io::stdin();
    let handler = Arc::new(handler);
    let out = Arc::new(Mutex::new((io::stdout(), FramingMode::Newline)));
    let in_flight: Arc<Mutex<HashMap<String, (u64, CancelToken)>>> = Arc::new(Mutex::new(HashMap::new()));
    let drain: Arc<(Mutex<DrainCounts>, Condvar)> = Arc::new((Mutex::new(DrainCounts::default()), Condvar::new()));
    let mut buffer: Vec<u8> = Vec::with_capacity(4096);
    let mut chunk = [0u8; 8192];

    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buffer.extend_from_slice(&chunk[..n]);
                loop {
                    match next_frame(&mut buffer, &out) {
                        FrameParse::Message(mode, raw) => {
                            dispatch_raw(&raw, mode, &handler, &out, &in_flight, &drain);
                        }
                        FrameParse::Skip => continue,
                        FrameParse::NeedMore => break,
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                cancel_and_drain(&in_flight, &drain, SHUTDOWN_DRAIN_TIMEOUT);
                return Err(e);
            }
        }
    }
    cancel_and_drain(&in_flight, &drain, SHUTDOWN_DRAIN_TIMEOUT);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_poll_pool_does_not_starve_standard_requests() {
        assert!(is_long_poll_request(&JsonRpcRequest {
            method: "tools/call".to_owned(),
            params: Some(json!({ "name": "ui_poll_events", "arguments": { "cursor": 0 } })),
        }));
        assert!(is_long_poll_request(&JsonRpcRequest {
            method: "tools/call".to_owned(),
            params: Some(json!({ "name": "colab_job", "arguments": { "action": "wait", "job_id": "j1" } })),
        }));
        assert!(!is_long_poll_request(&JsonRpcRequest {
            method: "tools/call".to_owned(),
            params: Some(json!({ "name": "colab_status", "arguments": {} })),
        }));

        let mut d = DrainCounts::default();
        for _ in 0..MAX_IN_FLIGHT_LONG_POLL {
            assert!(d.try_acquire(true).is_ok());
        }
        assert!(d.try_acquire(true).is_err());
        // Standard tool calls still succeed even when long-poll pool is completely full.
        assert!(d.try_acquire(false).is_ok());
        assert_eq!(d.total(), MAX_IN_FLIGHT_LONG_POLL + 1);
    }
}
