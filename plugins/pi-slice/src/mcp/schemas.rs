//! Tool JSON schemas for Pi Slice MCP server.

use super::APP_URI;
use crate::models::resolve_default_cwd;
use crate::types::THINKING_LEVELS;
use orbit_mcp::{tool_meta_app_only, tool_meta_with_ui, Entrypoint};
use serde_json::{json, Value};

pub(crate) fn tools_list() -> Value {
    let default_cwd = resolve_default_cwd();
    json!({
        "tools": [
            {
                "name": "pi_start",
                "title": "Pi Slice",
                "description": "Start or reuse a local pi (--mode rpc) session and optionally submit a prompt immediately. Returns { sessionKey, sessionId, runId, status } without waiting so the Pi Slice side pane auto-opens for live streaming & user intervention. Call pi_wait next to await settlement. When called with empty {}, simply opens/refreshes the Pi Slice pane.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "prompt": { "type": "string", "description": "Task prompt to send to pi." },
                        "context": { "type": "string", "description": "Optional AGY context inside <agy_context> tags." },
                        "model": { "type": "string" },
                        "thinking": { "type": "string", "enum": THINKING_LEVELS },
                        "cwd": { "type": "string", "description": format!("Working directory (fallback {default_cwd} when opening without a prompt).") },
                        "mode": { "type": "string", "enum": ["readonly", "write"] },
                        "session_id": { "type": "string" },
                        "session_file": { "type": "string" },
                        "name": { "type": "string" }
                    },
                    "additionalProperties": false
                },
                "_meta": tool_meta_with_ui(
                    APP_URI,
                    &[Entrypoint::AuxPane { title: "Pi Slice", hide_floating_composer: true }],
                )
            },
            {
                "name": "pi_send",
                "title": "Send to pi session",
                "description": "Send a message (and optional AGY context) into an existing active pi RPC session.",
                "inputSchema": {
                    "type": "object",
                    "required": ["message"],
                    "properties": {
                        "session_id": { "type": "string" },
                        "message": { "type": "string" },
                        "context": { "type": "string" },
                        "mode": { "type": "string", "enum": ["auto", "prompt", "steer", "follow_up"] }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "pi_abort",
                "title": "Abort pi run",
                "description": "Abort the currently running turn on an active pi RPC session.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "session_id": { "type": "string" },
                        "clear_queue": { "type": "boolean" }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "pi_wait",
                "title": "Wait for pi run",
                "description": "Wait for a pi run started by pi_start to settle.",
                "inputSchema": {
                    "type": "object",
                    "required": ["session_id"],
                    "properties": {
                        "session_id": { "type": "string" },
                        "run_id": { "type": "string" },
                        "timeout_seconds": { "type": "number" }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "pi_status",
                "title": "Status of pi sessions",
                "description": "Non-blocking status snapshot for active pi RPC sessions.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "session_ids": { "type": "array", "items": { "type": "string" } }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "pi_close",
                "title": "Close pi session",
                "description": "Gracefully close an active warm pi RPC session subprocess immediately.",
                "inputSchema": {
                    "type": "object",
                    "required": ["session_id"],
                    "properties": {
                        "session_id": { "type": "string" }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "pi_list_sessions",
                "title": "List pi sessions",
                "description": "List active live pi RPC sessions and recent historical sessions under ~/.pi/agent/sessions/.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "number" }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "pi_get_session",
                "title": "Read pi session",
                "description": "Read metadata, recent messages, tool results, and stats of an active or historical pi session.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "session_id": { "type": "string" },
                        "session_file": { "type": "string" },
                        "max_items": { "type": "number" },
                        "latest_only": { "type": "boolean" }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "pi_list_models",
                "title": "List pi models",
                "description": "List available local pi models and supported thinking levels.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "refresh": { "type": "boolean" }
                    },
                    "additionalProperties": false
                }
            },
            {
                "name": "pi_slice",
                "title": "Pi Slice",
                "description": "Open the global Pi Slice dashboard to inspect and converse with live or historical pi sessions.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                },
                "_meta": tool_meta_with_ui(APP_URI, &[Entrypoint::Global { title: "Pi Slice" }])
            },
            {
                "name": "ui_poll_events",
                "title": "Poll live events",
                "description": "Long-poll incremental RPC events and maintain sidebar viewer heartbeat.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "cursor": { "type": "number" },
                        "waitMs": { "type": "number" },
                        "sessionKey": { "type": "string" },
                        "sessionsSeq": { "type": "number" }
                    },
                    "additionalProperties": false
                },
                "_meta": tool_meta_app_only()
            },
            {
                "name": "ui_sessions",
                "title": "Manage sessions (UI)",
                "description": "Unified app-only session lifecycle tool (action: list | get | history | create | resume | close | delete_history).",
                "inputSchema": {
                    "type": "object",
                    "required": ["action"],
                    "properties": {
                        "action": { "type": "string", "enum": ["list", "get", "history", "create", "resume", "close", "delete_history"] },
                        "limit": { "type": "number" },
                        "refreshModels": { "type": "boolean" },
                        "sessionKey": { "type": "string" },
                        "filePath": { "type": "string" },
                        "maxItems": { "type": "number" },
                        "cwd": { "type": "string" },
                        "mode": { "type": "string", "enum": ["readonly", "write"] },
                        "model": { "type": "string" },
                        "thinking": { "type": "string" },
                        "name": { "type": "string" },
                        "prompt": { "type": "string" }
                    },
                    "additionalProperties": false
                },
                "_meta": tool_meta_app_only()
            },
            {
                "name": "ui_action",
                "title": "Run session action (UI)",
                "description": "Unified app-only active-session command tool (action: send | abort | clear_queue | compact | new | set_model | set_thinking | set_name | bash | abort_bash | respond_ui).",
                "inputSchema": {
                    "type": "object",
                    "required": ["action", "sessionKey"],
                    "properties": {
                        "action": { "type": "string", "enum": ["send", "abort", "clear_queue", "compact", "new", "set_model", "set_thinking", "set_name", "bash", "abort_bash", "respond_ui"] },
                        "sessionKey": { "type": "string" },
                        "message": { "type": "string" },
                        "delivery": { "type": "string", "enum": ["prompt", "steer", "follow_up"] },
                        "images": { "type": "array", "maxItems": 4, "items": { "type": "object", "required": ["data", "mimeType"], "properties": { "data": { "type": "string" }, "mimeType": { "type": "string" } } } },
                        "clearQueue": { "type": "boolean" },
                        "customInstructions": { "type": "string" },
                        "model": { "type": "string" },
                        "level": { "type": "string" },
                        "name": { "type": "string" },
                        "command": { "type": "string" },
                        "excludeFromContext": { "type": "boolean" },
                        "dialogId": { "type": "string" },
                        "value": { "type": "string" },
                        "confirmed": { "type": "boolean" },
                        "cancelled": { "type": "boolean" }
                    },
                    "additionalProperties": false
                },
                "_meta": tool_meta_app_only()
            }
        ]
    })
}

