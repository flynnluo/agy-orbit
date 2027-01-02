//! Tool JSON schemas for Colab Slide MCP server (7 model-visible + 4 app-only).

use crate::mcp_stdio::{tool_meta_app_only, tool_meta_with_ui, Entrypoint};
use crate::types::{APP_DISPLAY_NAME, APP_URI, GPU_OPTIONS, TPU_OPTIONS};
use serde_json::{json, Value};

fn candidate_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "gpu": { "type": "string", "enum": GPU_OPTIONS },
            "tpu": { "type": "string", "enum": TPU_OPTIONS },
            "cpu": { "type": "boolean" },
            "highMem": { "type": "boolean" },
        },
        "additionalProperties": false,
    })
}

pub fn tool_definitions() -> Value {
    let app_only = tool_meta_app_only();
    let entry_meta = tool_meta_with_ui(
        APP_URI,
        &[
            Entrypoint::AuxPane {
                title: APP_DISPLAY_NAME,
                hide_floating_composer: true,
            },
            Entrypoint::Global {
                title: APP_DISPLAY_NAME,
            },
        ],
    );
    let exec_ui_meta = tool_meta_with_ui(APP_URI, &[]);
    let cand = candidate_schema();

    json!([
        {
            "name": "colab_slide",
            "title": APP_DISPLAY_NAME,
            "description": "Open or refresh Colab Slide (side pane and global workspace). Pass {} for instant overview, or pass profile/candidates/name/mode to start allocating immediately.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "profile": { "type": "string", "description": "Optional saved Profile name or id." },
                    "candidates": { "type": "array", "items": cand },
                    "mode": { "type": "string", "enum": ["fallback", "queue"] },
                    "poll_interval_sec": { "type": "number" },
                    "max_wait_min": { "type": "number" },
                },
                "additionalProperties": false,
            },
            "_meta": entry_meta,
        },
        {
            "name": "colab_status",
            "title": "Colab status & CCU usage",
            "description": "Non-blocking snapshot of CCU balance, burn rate, eligible GPUs/TPUs, active & [?] orphan sessions (including webUrl), probes, keep-alive, queues, jobs, and profiles.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "refresh": { "type": "boolean" },
                    "probe": { "type": "boolean" },
                },
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_session",
            "title": "Manage Colab session lifecycle",
            "description": "Allocate (new), stop, interrupt, restart kernel, configure keep-alive (enabled by default on new/adopted sessions), adopt browser orphans, watch_web for auto-adoption, or rename sessions.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["new", "stop", "interrupt", "restart", "keepalive", "adopt", "watch_web", "rename"] },
                    "name": { "type": "string", "description": "Session name for action=new, adopt, or watch_web." },
                    "new_name": { "type": "string", "description": "New session name for action=rename." },
                    "session_name": { "type": "string" },
                    "endpoint": { "type": "string" },
                    "all": { "type": "boolean", "description": "Stop all billed runtimes (action=stop)." },
                    "profile": { "type": "string" },
                    "candidates": { "type": "array", "items": cand },
                    "gpu": { "type": "string", "enum": GPU_OPTIONS },
                    "tpu": { "type": "string", "enum": TPU_OPTIONS },
                    "high_mem": { "type": "boolean" },
                    "mode": { "type": "string", "description": "fallback/queue for action=new; kernel/ssh for action=keepalive." },
                    "poll_interval_sec": { "type": "number" },
                    "max_wait_min": { "type": "number" },
                    "timeout_sec": { "type": "number", "description": "Watch window seconds for action=watch_web (default 180)." },
                    "cancel": { "type": "boolean", "description": "Cancel active web watch when action=watch_web." },
                    "wait": { "type": "boolean" },
                    "enabled": { "type": "boolean", "description": "Required semantics for action=keepalive." },
                    "interval_min": { "type": "number" },
                    "max_hours": { "type": "number" },
                    "stop_on_expire": { "type": "boolean" },
                },
                "required": ["action"],
                "additionalProperties": false,
            },
            "_meta": exec_ui_meta,
        },
        {
            "name": "colab_exec",
            "title": "Execute on Colab",
            "description": "Execute Python/IPython code or a local .py/.ipynb file with live streaming in Colab Slide. Pass session_name explicitly when >= 2 sessions exist.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "code": { "type": "string" },
                    "file_path": { "type": "string" },
                    "argv": { "type": "array", "items": { "type": "string" } },
                    "env_vars": { "type": "object" },
                    "timeout_sec": { "type": "number" },
                    "output_notebook": { "type": "boolean" },
                    "wait": { "type": "boolean" },
                },
                "additionalProperties": false,
            },
            "_meta": exec_ui_meta,
        },
        {
            "name": "colab_job",
            "title": "Run or wait for Colab jobs/runs/queues",
            "description": "Launch a headless batch job (action=run, auto-stops VM) or wait for a run_id, queue_id, or job_id (action=wait).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["run", "wait"] },
                    "profile": { "type": "string" },
                    "script_path": { "type": "string" },
                    "args": { "type": "array", "items": { "type": "string" } },
                    "candidates": { "type": "array", "items": cand },
                    "queue_mode": { "type": "string", "enum": ["fallback", "queue"] },
                    "poll_interval_sec": { "type": "number" },
                    "max_wait_min": { "type": "number" },
                    "uploads": { "type": "array", "items": { "type": "object" } },
                    "outputs": { "type": "array", "items": { "type": "object" } },
                    "env_vars": { "type": "object" },
                    "keep": { "type": "boolean" },
                    "keep_on_error": { "type": "boolean" },
                    "session_name": { "type": "string" },
                    "wait": { "type": "boolean" },
                    "run_id": { "type": "string" },
                    "queue_id": { "type": "string" },
                    "job_id": { "type": "string" },
                    "timeout_sec": { "type": "number" },
                },
                "required": ["action"],
                "additionalProperties": false,
            },
            "_meta": exec_ui_meta,
        },
        {
            "name": "colab_files",
            "title": "Manage remote Colab files & export logs",
            "description": "Remote ls, upload, download (supports tar_gz), rm, or export_log (.ipynb/.md/.txt/.jsonl) on a Colab session.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "action": { "type": "string", "enum": ["ls", "upload", "download", "rm", "export_log"] },
                    "path": { "type": "string" },
                    "local_path": { "type": "string" },
                    "remote_path": { "type": "string" },
                    "tar_gz": { "type": "boolean" },
                    "output_path": { "type": "string", "description": "Destination path for action=export_log." },
                    "lines": { "type": "number" },
                    "event_type": { "type": "string" },
                },
                "required": ["action"],
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_profile",
            "title": "Manage Colab Slide profiles",
            "description": "List, save, or delete reusable hardware/keep-alive/job Profiles stored in ~/.config/colab-slide/profiles.json.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "save", "delete"] },
                    "id": { "type": "string" },
                    "profile": { "type": "object" },
                },
                "required": ["action"],
                "additionalProperties": false,
            },
        },
        {
            "name": "ui_poll_events",
            "title": "UI poll events",
            "description": "Long-poll incremental delta events for Colab Slide UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cursor": { "type": "number" },
                    "waitMs": { "type": "number" },
                    "epoch": { "type": "string" }
                },
                "additionalProperties": false,
            },
            "_meta": app_only,
        },
        {
            "name": "ui_overview",
            "title": "UI overview",
            "description": "Fetch full overview snapshot for Colab Slide UI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "refresh": { "type": "boolean" },
                    "nonBlocking": { "type": "boolean" }
                },
                "additionalProperties": false,
            },
            "_meta": app_only,
        },
        {
            "name": "ui_session_detail",
            "title": "UI session detail",
            "description": "Fetch console execution history for a session.",
            "inputSchema": {
                "type": "object",
                "properties": { "sessionName": { "type": "string" } },
                "required": ["sessionName"],
                "additionalProperties": false,
            },
            "_meta": app_only,
        },
        {
            "name": "ui_action",
            "title": "UI action",
            "description": "Dispatch Colab Slide UI mutations, notebook I/O, files, profiles, queues, jobs, settings, and diagnostics.",
            "inputSchema": {
                "type": "object",
                "properties": { "action": { "type": "string" } },
                "required": ["action"],
                "additionalProperties": true,
            },
            "_meta": app_only,
        },
    ])
}
