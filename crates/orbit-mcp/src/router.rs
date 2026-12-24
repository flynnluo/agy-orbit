//! Shared MCP App request dispatcher for standard lifecycle, tools, and UI resource routes.

use crate::app::{negotiate_protocol_version, UiResourceSpec};
use crate::error::RpcError;
use crate::transport::JsonRpcRequest;
use serde_json::{json, Map, Value};

#[derive(Debug, Clone, Copy)]
pub struct ServerInfo {
    pub name: &'static str,
    pub version: &'static str,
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
                "serverInfo": {
                    "name": info.name,
                    "version": info.version
                }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::tool_ok;

    const TEST_UI: UiResourceSpec = UiResourceSpec {
        uri: "ui://demo/app.html",
        name: "Demo",
        embedded_html: "<html>ok</html>",
        dev_html_env: None,
        prefers_border: false,
        scrollable: None,
    };

    fn make_req(method: &str, params: Option<Value>) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: Some("2.0".to_owned()),
            id: Some(json!(1)),
            method: method.to_owned(),
            params,
        }
    }

    #[test]
    fn handles_standard_mcp_routes() {
        let info = ServerInfo { name: "demo", version: "1.0.0" };
        let init = dispatch_mcp(info, &TEST_UI, || json!({"tools": []}), make_req("initialize", Some(json!({"protocolVersion": "2025-06-18"}))), |_, _| unreachable!()).unwrap();
        assert_eq!(init["protocolVersion"], "2025-06-18");
        assert_eq!(init["serverInfo"]["name"], "demo");

        let res = dispatch_mcp(info, &TEST_UI, || json!({"tools": []}), make_req("resources/read", Some(json!({"uri": "ui://demo/app.html"}))), |_, _| unreachable!()).unwrap();
        assert_eq!(res["contents"][0]["text"], "<html>ok</html>");

        let bad_res = dispatch_mcp(info, &TEST_UI, || json!({"tools": []}), make_req("resources/read", Some(json!({"uri": "ui://wrong"}))), |_, _| unreachable!()).unwrap_err();
        assert_eq!(bad_res.code, -32002);

        let call = dispatch_mcp(info, &TEST_UI, || json!({"tools": []}), make_req("tools/call", Some(json!({"name": "hi", "arguments": {"x": 1}}))), |name, args| {
            assert_eq!(name, "hi");
            assert_eq!(args["x"], 1);
            Ok(tool_ok("done", None))
        }).unwrap();
        assert_eq!(call["content"][0]["text"], "done");

        let bad_args = dispatch_mcp(info, &TEST_UI, || json!({"tools": []}), make_req("tools/call", Some(json!({"name": "hi", "arguments": "nope"}))), |_, _| unreachable!()).unwrap_err();
        assert_eq!(bad_args.code, -32602);
    }
}
