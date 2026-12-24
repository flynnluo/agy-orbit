//! Tool JSON schemas for Colab Slide MCP server.

use crate::types::{APP_DISPLAY_NAME, APP_URI, GPU_OPTIONS, TPU_OPTIONS};
use orbit_mcp::{tool_meta_app_only, tool_meta_with_ui, Entrypoint};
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
    let aux_meta = tool_meta_with_ui(
        APP_URI,
        &[Entrypoint::AuxPane {
            title: APP_DISPLAY_NAME,
            hide_floating_composer: true,
        }],
    );
    let global_meta = tool_meta_with_ui(APP_URI, &[Entrypoint::Global { title: APP_DISPLAY_NAME }]);
    let exec_ui_meta = tool_meta_with_ui(APP_URI, &[]);
    let cand = candidate_schema();

    json!([
        {
            "name": "colab_slide",
            "title": APP_DISPLAY_NAME,
            "description": "Open the global Colab Slide workspace (split-pane sessions, Notebook editor, GPU queues, headless jobs, profiles, CCU metrics, and diagnostics).",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "_meta": global_meta,
        },
        {
            "name": "colab_start",
            "title": APP_DISPLAY_NAME,
            "description": "Open/refresh the Colab Slide side pane. Optionally pass profile or candidates/name/mode to immediately start allocating or queueing a runtime.",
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
            "_meta": aux_meta,
        },
        {
            "name": "colab_status",
            "title": "Colab status & CCU usage",
            "description": "Non-blocking snapshot of CCU balance, burn rate, eligible GPUs/TPUs, active & [?] orphan sessions, probes, keep-alive, queues, jobs, and profiles.",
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
            "name": "colab_new",
            "title": "Allocate Colab runtime",
            "description": "Allocate a Colab session via saved profile or ordered candidates (gpu/tpu/cpu/highMem). Supports fallback (one pass) and queue (backoff loop).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "profile": { "type": "string", "description": "Optional saved Profile name or id." },
                    "candidates": { "type": "array", "items": cand },
                    "gpu": { "type": "string", "enum": GPU_OPTIONS },
                    "tpu": { "type": "string", "enum": TPU_OPTIONS },
                    "high_mem": { "type": "boolean" },
                    "mode": { "type": "string", "enum": ["fallback", "queue"] },
                    "poll_interval_sec": { "type": "number" },
                    "max_wait_min": { "type": "number" },
                    "wait": { "type": "boolean", "description": "Wait until allocation settles (default false)." },
                },
                "additionalProperties": false,
            },
            "_meta": exec_ui_meta,
        },
        {
            "name": "colab_stop",
            "title": "Stop Colab session",
            "description": "Stop and unassign one session/orphan endpoint, or pass all=true to stop all billed runtimes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "endpoint": { "type": "string" },
                    "all": { "type": "boolean" },
                },
                "additionalProperties": false,
            },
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
            "name": "colab_wait",
            "title": "Wait for Colab run/queue/job",
            "description": "Await completion of a run_id, queue_id, or job_id.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "run_id": { "type": "string" },
                    "queue_id": { "type": "string" },
                    "job_id": { "type": "string" },
                    "timeout_sec": { "type": "number" },
                },
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_interrupt",
            "title": "Interrupt or restart Colab kernel",
            "description": "Send kernel interrupt, or pass restart_kernel=true to restart the session kernel.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "restart_kernel": { "type": "boolean" },
                },
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_keepalive",
            "title": "Configure Colab keep-alive",
            "description": "Enable/disable/tune per-session kernel or ssh keep-alive (OFF by default).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "mode": { "type": "string", "enum": ["kernel", "ssh"] },
                    "interval_min": { "type": "number" },
                    "max_hours": { "type": "number" },
                    "stop_on_expire": { "type": "boolean" },
                },
                "required": ["enabled"],
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_run_job",
            "title": "Run headless Colab batch job",
            "description": "Queue a runtime (or reuse a saved profile), upload optional files, execute .py/.ipynb, retrieve artifacts (supports tarGz), and auto-stop the VM.",
            "inputSchema": {
                "type": "object",
                "properties": {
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
                },
                "additionalProperties": false,
            },
            "_meta": exec_ui_meta,
        },
        {
            "name": "colab_files",
            "title": "Manage remote Colab files",
            "description": "Remote ls, upload, download (supports tar_gz directory packing), or rm on a Colab session.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "action": { "type": "string", "enum": ["ls", "upload", "download", "rm"] },
                    "path": { "type": "string" },
                    "local_path": { "type": "string" },
                    "remote_path": { "type": "string" },
                    "tar_gz": { "type": "boolean" },
                },
                "required": ["action"],
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_export_log",
            "title": "Export Colab session log",
            "description": "Export session execution history to .ipynb, .md, .txt, or .jsonl.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "output_path": { "type": "string" },
                    "lines": { "type": "number" },
                    "event_type": { "type": "string" },
                },
                "required": ["output_path"],
                "additionalProperties": false,
            },
        },
        {
            "name": "colab_url",
            "title": "Get Colab web URL",
            "description": "Build a browser URL attaching Colab web UI to an existing runtime.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_name": { "type": "string" },
                    "endpoint": { "type": "string" },
                },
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
                "properties": { "cursor": { "type": "number" }, "waitMs": { "type": "number" } },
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
                "properties": { "refresh": { "type": "boolean" } },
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
