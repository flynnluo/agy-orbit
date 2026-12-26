# colab-slide

Zero-coupling Antigravity MCP App plugin for Google Colab runtime control, Web-priority watch & auto-adopt, notebook sync, SSH/Kernel telemetry, and headless batch jobs.

## Highlights (`v0.2.0`)

- **Web Launch & Watch (`watch_web`)** — Opens Colab Web (or a Profile/default template URL) and polls `list_assignments` every 4.5s for 3 minutes (zero `assign` 429 risk) to auto-adopt the new runtime as `web-<hw>-<n>`, enable Awake, run `startupScript`, and probe telemetry.
- **Session Control & Awake** — Inline session renaming (`rename`), `Awake` pill & anchored popover (Kernel/SSH mode, interval, max duration, `stopOnExpire`, live countdown), automatic SSH → Kernel ping fallback when idle on `429`/key errors, and stale-WS liveness checks with single pre-output reconnect-retry.
- **Composer Slash-Command Palette** — Persistent bottom composer across Notebook, Files, and Log tabs with 21 Colab commands grouped into `Runtime`, `Files`, `Control`, and `AGY` (keyboard `↑`/`↓` scrolling, pointer-delta hover guard, 1-keystroke `instantRun` for safe zero-arg commands, `localStorage` command history, and `/stop --yes` safety guard).
- **Notebook & Files Workspace** — De-branded `38px` top rail aligned with Antigravity native chrome, unified `16×16` icon grid and flat hairline panels, SHA-256 optimistic-lock `.ipynb` v4 sync, `Tab`/`Shift+Tab` indent, `Cmd/Ctrl+S` save, dirty-switch guard, cell spinner, output hover copy button, filtered execution log with timestamps/durations and `↻` re-run, remote file upload, clickable breadcrumbs, filename filter, and persisted download directory.
- **Profiles, Jobs & CLI Queue** — Editable profiles with optional `webUrl`, collapsible recent batch job history, configurable `pollIntervalSec`/`maxWaitMin` queue timing, pointer drag-to-reorder candidates, and TPU/CPU probe metrics.

## Architecture

- **Rust gateway (`src/`)** — Single-writer state store (`0o700` dirs / `0o600` files under `~/.config/colab-slide/`), `RuntimeEngine`, schedulers (`queue`, `keepalive`, `jobs`), SSH/Kernel `probe`, `.ipynb` sync engine, and stdio MCP server.
- **Python worker (`worker/`)** — Stateless LF-JSONL RPC shim over `colab_cli` (`adapter.py`, `assign_ops.py`, `files_ops.py`, `diagnostics_ops.py`, `session_actor.py`).
- **Preact UI (`ui/`)** — Single offline bundle embedded into `dist/app.html` (`ui://colab-slide/app.html`), adhering to `spec/design-tokens.css`.

## MCP Tools (7 model-visible + 4 app-only)

| Tool | Actions / Purpose |
| :--- | :--- |
| `colab_slide` | Open side-pane / global workspace, or quick-start allocation via `profile` / `candidates`. |
| `colab_status` | CCU balance, burn rate, eligible GPUs/TPUs, sessions/orphans (`webUrl`), probes, queues, jobs, profiles. |
| `colab_session` | `watch_web`, `adopt`, `rename`, `new`, `stop`, `interrupt`, `restart`, `keepalive`. |
| `colab_exec` | Run inline Python/IPython or local `.py`/`.ipynb` with live streaming output. |
| `colab_job` | `run` headless auto-stop batch job, or `wait` on `run_id` / `queue_id` / `job_id`. |
| `colab_files` | `ls`, `upload`, `download` (`tar_gz`), `rm`, `export_log`. |
| `colab_profile` | `list`, `save`, `delete` reusable runtime templates (including optional `webUrl`). |

## Build & Check

```bash
# From repo root (agy-orbit/)
./orbit check --skip-ui
cargo build --release --manifest-path colab-slide/Cargo.toml
./orbit install colab-slide
python3 -m unittest discover -s colab-slide/tests/python
```

> **Note**: Colab assigns higher GPU priority to browser sessions than CLI requests. Prefer `watch_web` (or a Profile template `webUrl`) and only use browser-assisted connect when explicitly requested; never bypass login or CAPTCHA prompts.
