---
name: colab
description: Operate Google Colab sessions through Colab Slide MCP (usage/status, profiles, candidate GPU/TPU fallback & queueing, dual-mode Kernel/SSH keep-alive, interactive streaming execution, headless batch jobs with artifact retrieval, remote files, and log export).
---

# Colab Slide (`/colab`)

Use the `colab-slide` MCP tools (`colab-slide_app` / `app` server) to manage Google Colab runtimes and execute remote compute tasks with live sidebar/split-pane visibility.

## Tool Workflow

1. **Inspect before allocating**: Call `colab_status` to check CCU balance, burn rate, active sessions (including `[?]` orphan server assignments), pending queues, saved profiles, and headless jobs.
2. **Provision with profiles or candidates**: Call `colab_new` with `profile: "<name>"` or ordered `candidates` (e.g. `[{"gpu":"A100","highMem":true},{"gpu":"L4"},{"gpu":"T4"}]`). Choose `mode: "fallback"` (one pass) or `mode: "queue"` (loop with backoff). HTTP `400` skips ineligible accelerators; HTTP `412` pauses for user action.
3. **Interactive remote execution**: Call `colab_exec` with `session_name` and `code` (or `file_path`) to submit Python/IPython (`!` / `%%bash`) code and auto-open **Colab Slide**. Call `colab_wait` with the returned `runId` (or pass `wait: true`). Always pass `session_name` explicitly when ≥ 2 sessions are active.
4. **Headless batch job (auto-stop)**: Call `colab_run_job` with `script_path` (or `profile`), `candidates`, and optional `outputs` (supports `tarGz: true` directories) so the VM is automatically stopped on completion.
5. **Profiles**: Call `colab_profile` (`list`, `save`, `delete`) to manage reusable hardware + keep-alive + startup script + job templates in `~/.config/colab-slide/profiles.json`.
6. **Keep-alive safety**: Keep-alive defaults to **OFF**. Only enable `colab_keepalive` when requested; respect `max_hours` (default 4h).
7. **Cleanup**: Call `colab_stop` (or `all: true`) when finished with interactive sessions unless asked to keep running.

## Sidebar Handoff Commands

Inside the Colab Slide composer, the user can run:
- `/agy [note]` (alias `/send`): send latest output/error back to the owning AGY conversation.
- `/ctx [clear|note]` (alias `/attach`): attach current session telemetry/output as context.
- `/agy-new [note]`: start a new background AGY conversation with the current output.
- `/help`: list built-in console commands.
