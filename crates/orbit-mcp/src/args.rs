//! Shared JSON-RPC tool argument validators and CallToolResult builders.

use crate::app::tool_result;
use crate::error::RpcError;
use serde_json::{json, Map, Value};

pub fn check_allowed(args: &Map<String, Value>, allowed: &[&str], tool_name: &str) -> Result<(), RpcError> {
    for k in args.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(RpcError::invalid_params(format!(
                "Unexpected argument \"{k}\" for {tool_name}"
            )));
        }
    }
    Ok(())
}

pub fn trim_opt(args: &Map<String, Value>, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn opt_bool(args: &Map<String, Value>, key: &str) -> Result<Option<bool>, RpcError> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(RpcError::invalid_params(format!("{key} must be a boolean"))),
    }
}

pub fn opt_bool_or(args: &Map<String, Value>, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

pub fn opt_f64(args: &Map<String, Value>, key: &str) -> Result<Option<f64>, RpcError> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::Number(n)) => n
            .as_f64()
            .filter(|v| v.is_finite())
            .map(Some)
            .ok_or_else(|| RpcError::invalid_params(format!("{key} must be a finite number"))),
        Some(_) => Err(RpcError::invalid_params(format!("{key} must be a finite number"))),
    }
}

pub fn opt_f64_or(args: &Map<String, Value>, key: &str, default: f64) -> f64 {
    args.get(key)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

pub fn tool_ok(text: impl Into<String>, structured: Option<Value>) -> Value {
    tool_result(text, structured, false)
}

pub fn tool_fail(msg: impl Into<String>) -> Value {
    let m = msg.into();
    tool_result(m.clone(), Some(json!({ "error": m })), true)
}

pub fn tool_fail_plain(msg: impl Into<String>) -> Value {
    tool_result(msg, None, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validators_and_results_work() {
        let m: Map<String, Value> = serde_json::from_value(json!({
            "name": "  alpha  ",
            "flag": true,
            "count": 3.5,
        }))
        .unwrap();
        assert!(check_allowed(&m, &["name", "flag", "count"], "demo").is_ok());
        assert!(check_allowed(&m, &["name"], "demo").is_err());
        assert_eq!(trim_opt(&m, "name").as_deref(), Some("alpha"));
        assert_eq!(opt_bool(&m, "flag").unwrap(), Some(true));
        assert!(opt_bool(&m, "name").is_err());
        assert_eq!(opt_f64(&m, "count").unwrap(), Some(3.5));
        assert_eq!(opt_f64_or(&m, "missing", 9.0), 9.0);
        assert_eq!(opt_bool_or(&m, "missing", false), false);
        assert_eq!(tool_fail("boom")["structuredContent"]["error"], "boom");
        assert_eq!(tool_fail("boom")["isError"], true);
    }
}
