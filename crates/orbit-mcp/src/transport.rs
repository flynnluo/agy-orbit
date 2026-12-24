//! Dual-framing (LF-delimited and Content-Length) JSON-RPC 2.0 stdio transport with cancellation.

use crate::error::{RpcError, INVALID_REQUEST, PARSE_ERROR};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::{self, JoinHandle};

pub const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_CONTENT_LENGTH: usize = 16 * 1024 * 1024;
pub const MAX_BUFFER_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FramingMode {
    Newline,
    ContentLength,
}

#[derive(Debug, Clone, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: Option<String>,
    pub id: Option<Value>,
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
            waiters
                .drain(..)
                .filter_map(|(_, w)| w.upgrade())
                .collect()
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
        CancelGuard {
            state: Some(Arc::clone(&self.0)),
            id,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RequestContext {
    pub cancel: CancelToken,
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
    let payload = serde_json::to_string(obj)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    match mode {
        FramingMode::ContentLength => {
            write!(writer, "Content-Length: {}\r\n\r\n{}", payload.len(), payload)?;
        }
        FramingMode::Newline => {
            writer.write_all(payload.as_bytes())?;
            writer.write_all(b"\n")?;
        }
    }
    writer.flush()
}

fn emit_json<W: Write>(out: &Arc<Mutex<(W, FramingMode)>>, mode: Option<FramingMode>, obj: &Value) {
    if let Ok(mut guard) = out.lock() {
        let effective = match mode {
            Some(m) => {
                guard.1 = m;
                m
            }
            None => guard.1,
        };
        let _ = write_frame(&mut guard.0, effective, obj);
    }
}

fn error_envelope(id: Value, code: i32, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        }
    })
}

enum FrameParse {
    Message(FramingMode, Vec<u8>),
    Skip,
    NeedMore,
}

fn next_frame<W: Write>(
    buffer: &mut Vec<u8>,
    out: &Arc<Mutex<(W, FramingMode)>>,
) -> FrameParse {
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
                    emit_json(
                        out,
                        Some(FramingMode::ContentLength),
                        &error_envelope(Value::Null, INVALID_REQUEST, "Content-Length header too large"),
                    );
                }
                return FrameParse::NeedMore;
            }
        };

        let header = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
        let Some(length) = parse_content_length(&header) else {
            buffer.drain(..header_end + sep_len);
            emit_json(
                out,
                Some(FramingMode::ContentLength),
                &error_envelope(
                    Value::Null,
                    INVALID_REQUEST,
                    "Missing or invalid Content-Length header",
                ),
            );
            return FrameParse::Skip;
        };

        if length > MAX_CONTENT_LENGTH {
            buffer.clear();
            emit_json(
                out,
                Some(FramingMode::ContentLength),
                &error_envelope(
                    Value::Null,
                    INVALID_REQUEST,
                    format!("Invalid or oversized Content-Length: {length}"),
                ),
            );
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

    // Wait if buffer could still become a "Content-Length:" header prefix.
    if buffer.len() < 15 && b"content-length:"[..buffer.len()].eq_ignore_ascii_case(buffer) {
        return FrameParse::NeedMore;
    }

    let Some(nl_idx) = buffer.iter().position(|&b| b == b'\n') else {
        if buffer.len() > MAX_BUFFER_BYTES {
            buffer.clear();
            emit_json(
                out,
                Some(FramingMode::Newline),
                &error_envelope(
                    Value::Null,
                    INVALID_REQUEST,
                    "Incoming message exceeds maximum buffer size",
                ),
            );
        }
        return FrameParse::NeedMore;
    };

    let mut line = buffer.drain(..=nl_idx).collect::<Vec<u8>>();
    line.pop(); // drop '\n'
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    if line.iter().all(u8::is_ascii_whitespace) {
        return FrameParse::Skip;
    }
    FrameParse::Message(FramingMode::Newline, line)
}

fn is_inline_control_method(method: &str) -> bool {
    matches!(
        method,
        "initialize"
            | "notifications/initialized"
            | "ping"
            | "tools/list"
            | "resources/list"
            | "resources/read"
    )
}

fn send_reply<W: Write + Send + 'static>(
    out: &Arc<Mutex<(W, FramingMode)>>,
    is_notification: bool,
    raw_id: Option<Value>,
    response: Result<Value, RpcError>,
) {
    if is_notification {
        return;
    }
    let reply_id = raw_id.unwrap_or(Value::Null);
    let envelope = match response {
        Ok(result) => json!({
            "jsonrpc": "2.0",
            "id": reply_id,
            "result": result,
        }),
        Err(err) => error_envelope(reply_id, err.code, err.message),
    };
    emit_json(out, None, &envelope);
}

fn dispatch_raw<W, F>(
    raw: &[u8],
    mode: FramingMode,
    handler: &Arc<F>,
    out: &Arc<Mutex<(W, FramingMode)>>,
    in_flight: &Arc<Mutex<HashMap<String, CancelToken>>>,
    handles: &mut Vec<JoinHandle<()>>,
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
        emit_json(
            out,
            Some(mode),
            &error_envelope(candidate_id, INVALID_REQUEST, "Invalid Request"),
        );
        return;
    };

    let params = obj.get("params").cloned();
    if method == "notifications/cancelled" {
        if let Some(req_id) = params.as_ref().and_then(|p| p.get("requestId")) {
            if let Some(key) = id_key(req_id) {
                if let Ok(guard) = in_flight.lock() {
                    if let Some(token) = guard.get(&key) {
                        token.cancel();
                    }
                }
            }
        }
        return;
    }

    let req = JsonRpcRequest {
        jsonrpc: obj.get("jsonrpc").and_then(Value::as_str).map(str::to_owned),
        id: raw_id.clone(),
        method,
        params,
    };
    let is_notification = !has_id;
    let cancel = CancelToken::default();

    // Reap completed handles opportunistically to keep Vec bounded on long-lived servers.
    handles.retain(|h| !h.is_finished());

    if is_inline_control_method(&req.method) {
        let response = handler(req, RequestContext { cancel });
        send_reply(out, is_notification, raw_id, response);
        return;
    }

    let key = raw_id.as_ref().and_then(id_key);
    if let Some(k) = &key {
        if let Ok(mut guard) = in_flight.lock() {
            guard.insert(k.clone(), cancel.clone());
        }
    }

    let handler_ref = Arc::clone(handler);
    let out_ref = Arc::clone(out);
    let in_flight_ref = Arc::clone(in_flight);
    let key_clone = key;

    let handle = thread::spawn(move || {
        let response = handler_ref(req, RequestContext { cancel });
        send_reply(&out_ref, is_notification, raw_id, response);
        if let Some(k) = key_clone {
            if let Ok(mut guard) = in_flight_ref.lock() {
                guard.remove(&k);
            }
        }
    });
    handles.push(handle);
}

/// Serve JSON-RPC 2.0 requests over arbitrary `Read` / `Write` streams until EOF.
pub fn serve_io<R, W, F>(mut reader: R, writer: W, handler: F) -> io::Result<()>
where
    R: Read,
    W: Write + Send + 'static,
    F: Fn(JsonRpcRequest, RequestContext) -> Result<Value, RpcError> + Send + Sync + 'static,
{
    let handler = Arc::new(handler);
    let out = Arc::new(Mutex::new((writer, FramingMode::Newline)));
    let in_flight: Arc<Mutex<HashMap<String, CancelToken>>> = Arc::new(Mutex::new(HashMap::new()));
    let mut handles: Vec<JoinHandle<()>> = Vec::new();
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];

    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buffer.extend_from_slice(&chunk[..n]);
                loop {
                    match next_frame(&mut buffer, &out) {
                        FrameParse::Message(mode, raw) => {
                            dispatch_raw(&raw, mode, &handler, &out, &in_flight, &mut handles);
                        }
                        FrameParse::Skip => continue,
                        FrameParse::NeedMore => break,
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                if let Ok(guard) = in_flight.lock() {
                    for tok in guard.values() {
                        tok.cancel();
                    }
                }
                for h in handles {
                    let _ = h.join();
                }
                return Err(e);
            }
        }
    }

    if let Ok(guard) = in_flight.lock() {
        for tok in guard.values() {
            tok.cancel();
        }
    }
    for h in handles {
        let _ = h.join();
    }
    Ok(())
}

/// Serve JSON-RPC 2.0 requests on stdin/stdout.
pub fn serve_stdio<F>(handler: F) -> io::Result<()>
where
    F: Fn(JsonRpcRequest, RequestContext) -> Result<Value, RpcError> + Send + Sync + 'static,
{
    serve_io(io::stdin(), io::stdout(), handler)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::mpsc;
    use std::time::Duration;

    #[derive(Clone, Default)]
    struct SharedWriter(Arc<Mutex<Vec<u8>>>);

    impl SharedWriter {
        fn into_string(self) -> String {
            let bytes = self.0.lock().unwrap().clone();
            String::from_utf8(bytes).unwrap()
        }
    }

    impl Write for SharedWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn content_length_frame(body: &str, sep: &str) -> Vec<u8> {
        format!("Content-Length: {}{sep}{body}", body.len()).into_bytes()
    }

    #[test]
    fn newline_request_and_notification() {
        let input = concat!(
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":{}}"#,
            "\n",
        );
        let out = SharedWriter::default();
        serve_io(Cursor::new(input.as_bytes()), out.clone(), |req, _| {
            if req.method == "ping" {
                Ok(json!({"pong": true}))
            } else {
                Ok(json!({}))
            }
        })
        .unwrap();
        let text = out.into_string();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 1);
        let resp: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(resp["id"], 1);
        assert_eq!(resp["result"]["pong"], true);
    }

    #[test]
    fn content_length_round_trip_crlf_and_lf() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&content_length_frame(
            r#"{"jsonrpc":"2.0","id":"a","method":"echo","params":{"msg":"hi"}}"#,
            "\r\n\r\n",
        ));
        raw.extend_from_slice(&content_length_frame(
            r#"{"jsonrpc":"2.0","id":2,"method":"echo","params":{"msg":"lf"}}"#,
            "\n\n",
        ));
        let out = SharedWriter::default();
        serve_io(Cursor::new(raw), out.clone(), |req, _| {
            Ok(req.params.unwrap_or_else(|| json!({})))
        })
        .unwrap();
        let text = out.into_string();
        assert!(text.contains("Content-Length:"));
        assert!(text.contains(r#""msg":"hi""#));
        assert!(text.contains(r#""msg":"lf""#));
    }

    #[test]
    fn parse_invalid_and_oversized_errors() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"{broken\n");
        raw.extend_from_slice(br#"{"jsonrpc":"2.0","id":9}"#);
        raw.push(b'\n');
        let oversized = format!("Content-Length: {}\r\n\r\n", MAX_CONTENT_LENGTH + 1);
        raw.extend_from_slice(oversized.as_bytes());
        let out = SharedWriter::default();
        serve_io(Cursor::new(raw), out.clone(), |_, _| Ok(json!({}))).unwrap();
        let text = out.into_string();
        assert!(text.contains("-32700"));
        assert!(text.contains("-32600"));
        assert!(text.contains(r#""id":9"#));
        assert!(text.contains("oversized Content-Length"));
    }

    #[test]
    fn cancellation_notification_aborts_in_flight_request() {
        struct DelayedCancelReader {
            step: u8,
            started_rx: mpsc::Receiver<()>,
        }
        impl Read for DelayedCancelReader {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let msg = match self.step {
                    0 => {
                        self.step = 1;
                        br#"{"jsonrpc":"2.0","id":42,"method":"slow"}"#.to_vec()
                    }
                    1 => {
                        self.step = 2;
                        let _ = self.started_rx.recv_timeout(Duration::from_secs(2));
                        br#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":42}}"#.to_vec()
                    }
                    _ => return Ok(0),
                };
                let mut line = msg;
                line.push(b'\n');
                buf[..line.len()].copy_from_slice(&line);
                Ok(line.len())
            }
        }

        let (started_tx, started_rx) = mpsc::channel();
        let out = SharedWriter::default();
        serve_io(
            DelayedCancelReader { step: 0, started_rx },
            out.clone(),
            move |req, ctx| {
                if req.method == "slow" {
                    let _ = started_tx.send(());
                    for _ in 0..200 {
                        if ctx.cancel.is_cancelled() {
                            return Ok(json!({"cancelled": true}));
                        }
                        thread::sleep(Duration::from_millis(5));
                    }
                    return Ok(json!({"cancelled": false}));
                }
                Ok(json!({}))
            },
        )
        .unwrap();
        let text = out.into_string();
        let resp: Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!(resp["id"], 42);
        assert_eq!(resp["result"]["cancelled"], true);
    }
}
