---
name: colab
description: Operate Google Colab sessions through Colab Slide MCP (status/CCU/webUrl, Web watch & auto-adopt, profiles, candidate GPU/TPU fallback & queueing, Awake Kernel/SSH keep-alive with fallback, interactive streaming execution, headless batch jobs, remote files, and log export).
---

# Colab Slide (`/colab`)

Use the 7 consolidated `colab-slide` MCP tools to manage Google Colab runtimes and execute remote compute tasks with live sidebar/split-pane visibility.

## Tool Workflow

1. **Open / Quick-start UI**: Call `colab_slide` with `{}` for an instant cached overview (side pane or global workspace), or pass `profile` or `candidates` (optional `name`, `mode`) to immediately allocate.
2. **Inspect**: Call `colab_status` to check CCU balance, burn rate, eligible GPUs/TPUs, active & `[?]` orphan sessions (with `webUrl`), probes, queues, jobs, and profiles.
3. **Session lifecycle**: Call `colab_session` with `action`:
   - `watch_web`: **recommended for GPU/TPU priority**. Starts a lightweight watch window (`timeout_sec`, default 180s; zero `assign` requests) that auto-adopts the first newly connected Colab Web runtime (with optional `name`, `profile`, `wait: true`, or `cancel: true`).
   - `adopt`: adopt an existing unassigned browser runtime (`endpoint` optional when only 1 orphan exists; optional `name`, `profile`). Auto-names as `web-<hw>-<n>`.
   - `rename`: rename a local session (`session_name`, `new_name`).
   - `new`: CLI allocate via `profile` or ordered `candidates` (or `gpu`/`tpu`/`high_mem`; `mode`: `"fallback"` or `"queue"`; optional `wait`, `poll_interval_sec`, `max_wait_min`).
   - `stop`: unassign `session_name`, `endpoint`, or `all: true`.
   - `interrupt` / `restart`: interrupt or restart the session kernel.
   - `keepalive`: configure Awake (keep-alive) on a session (enabled by default on new/adopted sessions; SSH mode auto-falls back to Kernel ping when idle on `429`/missing key). Pass `enabled`, optional `mode`, `interval_min`, `max_hours`, `stop_on_expire`.
4. **Interactive execution**: Call `colab_exec` with `session_name` and `code` (or `file_path`, optional `argv`, `env_vars`, `timeout_sec`). `.ipynb` runs write `{stem}_output.ipynb` unless `output_notebook=false`. Pass `wait: true` or await via `colab_job(action="wait", run_id=...)`.
5. **Batch jobs & wait**: Call `colab_job` with `action="run"` (headless auto-stop job) or `action="wait"` (`run_id`, `queue_id`, or `job_id`).
6. **Files & log export**: Call `colab_files` with `action`: `"ls"`, `"upload"`, `"download"` (supports `tar_gz`), `"rm"`, or `"export_log"` (`output_path`).
7. **Profiles**: Call `colab_profile` (`list`, `save`, `delete`) to manage reusable runtime templates (including optional `webUrl`) in `~/.config/colab-slide/profiles.json`.

## Web-Priority Allocation & Optional Browser-Assisted Connect

- **Default fast path**: Start `colab_session(action="watch_web", name="...", wait=true)` while the user connects on Colab Web (or opens a Profile's `webUrl` template). Once connected, Colab Slide auto-adopts, enables Awake, runs `startupScript` if set, and probes telemetry.
- **Optional browser-assisted path**: Only when the user explicitly asks you to connect in the browser, use the browser tool to open Colab Web (or the configured template URL), select the requested accelerator/shape, and click Connect. If a login screen, account picker, or CAPTCHA appears, **stop and ask the user to complete it directly** (never bypass anti-bot checks), then resume and call `colab_session(action="adopt")` or wait on `watch_web`.

## Sidebar Handoff Commands

- `/agy [note]` (alias `/send`): send latest output/error back to the owning AGY conversation.
- `/ctx [clear|note]` (alias `/attach`): attach current session telemetry/output as context.
- `/agy-new [note]`: start a new background AGY conversation with the current output.
- `/help`: list built-in console commands.
