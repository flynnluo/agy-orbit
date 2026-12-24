---
name: colab
description: Operate Google Colab sessions through Colab Slide MCP (status/CCU/webUrl, profiles, candidate GPU/TPU fallback & queueing, dual-mode Kernel/SSH keep-alive, interactive streaming execution, headless batch jobs, remote files, and log export).
---

# Colab Slide (`/colab`)

Use the 7 consolidated `colab-slide` MCP tools to manage Google Colab runtimes and execute remote compute tasks with live sidebar/split-pane visibility.

## Tool Workflow

1. **Open / Quick-start UI**: Call `colab_slide` with `{}` for an instant cached overview (side pane or global workspace), or pass `profile` or `candidates` (optional `name`, `mode`) to immediately allocate.
2. **Inspect**: Call `colab_status` to check CCU balance, burn rate, eligible GPUs/TPUs, active & `[?]` orphan sessions (with `webUrl`), probes, queues, jobs, and profiles.
3. **Session lifecycle**: Call `colab_session` with `action`:
   - `new`: allocate via `profile` or ordered `candidates` (or `gpu`/`tpu`/`high_mem`; `mode`: `"fallback"` or `"queue"`; optional `wait`, `poll_interval_sec`, `max_wait_min`).
   - `stop`: unassign `session_name`, `endpoint`, or `all: true`.
   - `interrupt` / `restart`: interrupt or restart the session kernel.
   - `keepalive`: configure kernel/ssh keep-alive (new/adopted sessions default to **ON**; when calling `action="keepalive"`, pass `enabled` explicitly, plus optional `mode`, `interval_min`, `max_hours`, `stop_on_expire`).
4. **Interactive execution**: Call `colab_exec` with `session_name` and `code` (or `file_path`, optional `argv`, `env_vars`, `timeout_sec`). `.ipynb` runs write `{stem}_output.ipynb` unless `output_notebook=false`. Pass `wait: true` or await via `colab_job(action="wait", run_id=...)`.
5. **Batch jobs & wait**: Call `colab_job` with `action="run"` (headless auto-stop job) or `action="wait"` (`run_id`, `queue_id`, or `job_id`).
6. **Files & log export**: Call `colab_files` with `action`: `"ls"`, `"upload"`, `"download"` (supports `tar_gz`), `"rm"`, or `"export_log"` (`output_path`).
7. **Profiles**: Call `colab_profile` (`list`, `save`, `delete`) to manage reusable runtime templates in `~/.config/colab-slide/profiles.json`.

## Sidebar Handoff Commands

- `/agy [note]` (alias `/send`): send latest output/error back to the owning AGY conversation.
- `/ctx [clear|note]` (alias `/attach`): attach current session telemetry/output as context.
- `/agy-new [note]`: start a new background AGY conversation with the current output.
- `/help`: list built-in console commands.
