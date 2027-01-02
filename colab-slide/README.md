# colab-slide

Zero-coupling Antigravity MCP App plugin for Google Colab runtime control, Web-priority watch & auto-adopt, notebook sync, SSH/Kernel telemetry, and headless batch jobs.

## Highlights (`v0.0.0`)

- **Floating Resizable Drawer & Inset-Grouped Settings** — Unified `Launch` / `Usage` / `Settings` floating overlay drawer (`position: absolute` across all viewports so the main workspace never shifts, with left-edge drag resize `340–540px`, persisted); inset-grouped `SettingsPanel` with eyebrow sections (`Environment`, `Connection & Telemetry`, `CCU Guard`, `Keep-Alive Defaults`, `Workspace Defaults`), auto-loaded 3-column hairline diagnostics + one-click copy summary, unified right-aligned `ToggleSwitch` and `100px` `UnitNumberInput` controls, and URL-validated path defaults.
- **Unified CCU Usage Hero & Interactive Trend Chart** — Consolidated `UsagePanel` Hero card combining split-decimal CCU balance, `Burn Rate`, `Est. Runway`, and an inline `CCU Guard` shortcut row; `24h` / `7d` / `All` trend range selector with padded Y-axis scaling and live hover crosshair; and grouped `GPU` / `TPU` hardware dot-chips.
- **Web Launch & Watch (`watch_web`)** — Compact 4-card `LaunchPanel` (`WebLaunchCard`, `JobsCard`, `ProfilesCard`, `CliQueueCard`) aligned to the same `ToggleSwitch` / `UnitNumberInput` system, interactive empty-workspace `/` autocomplete, `⌘K` hint & quick command chips, and 4.5s browser-priority auto-adopt polling (zero `assign` 429 risk).
- **Notebook, Files & Keyboard-First Productivity** — Reference-memoized `CellView` with live running elapsed timer & last duration, auto-foldable long outputs + hover copy, `Clear Outputs`, SHA-256 optimistic-lock `.ipynb` v4 sync, 8-token syntax highlighting, `FilesPanel` inline text/code preview (64 KiB cap) & `+ Folder` creation, topbar shortcuts trigger (`?`), and global keyboard shortcuts (`⌘K`, `⌘,`, `⌘⇧L`, `⌘⇧U`, `⌘1/2/3`, `⌘S`, `⌘R`, `Esc`).
- **Hardened Rust Control Plane** — Single-writer Rust engine with Unix `flock` (`$SLIDE_HOME/.lock`), typed `SlideSettings`/`UsageSnapshot`/`WebWatchState`, split state/console `EventBus` ring with process epoch, corrupt JSON quarantine, shim v1 handshake + stuck-worker watchdog, split standard/long-poll MCP concurrency pools, and safe per-attempt assign cancellation.

## Architecture

- **Rust gateway (`src/`)** — Single-writer state store (`0o700` dirs / `0o600` files under `~/.config/colab-slide/`), `RuntimeEngine`, schedulers (`queue`, `keepalive`, `jobs`), SSH/Kernel `probe`, `.ipynb` sync engine, and stdio MCP server.
- **Python worker (`worker/`)** — Stateless LF-JSONL RPC shim over `colab_cli` (`adapter.py`, `assign_ops.py`, `files_ops.py`, `diagnostics_ops.py`, `session_actor.py`).
- **Preact UI (`ui/`)** — Single self-contained offline bundle embedded into `dist/app.html` (`ui://colab-slide/app.html`, `≤ 384 KiB` budget) with plugin-owned tokens and styles.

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

## Build, Test & Install

```bash
npm --prefix ui ci   # First-time UI dependencies
make check           # Verify version sync, UI typecheck/build, Rust tests, and Python worker tests
./install.sh         # Build release binary and install to ~/.gemini/config/plugins/colab-slide/
```

Pass `SKIP_UI=1` (`make check SKIP_UI=1`) or `./install.sh --skip-ui` to reuse an existing `dist/app.html` without running Node.js.

> **Note**: Colab assigns higher GPU priority to browser sessions than CLI requests. Prefer `watch_web` (or a Profile template `webUrl`) and only use browser-assisted connect when explicitly requested; never bypass login or CAPTCHA prompts.
