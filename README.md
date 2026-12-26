# agy-orbit

[![Release: v0.2.0](https://img.shields.io/badge/release-v0.2.0-0f172a.svg)](https://github.com/flynnluo/agy-orbit/tags)
[![License: MITNC-1.1](https://img.shields.io/badge/license-MITNC--1.1-dc2626.svg)](LICENSE)

Three **zero-coupling** standalone plugins for Antigravity, paired with a self-contained Rust manager (`./orbit`) and a shared native UI specification ([`spec/`](spec/README.md)).

Each plugin owns its own `Cargo.toml`, `Cargo.lock`, manifest, test suite, runtime storage, and `<plugin>@vX.Y.Z` tag—with no root Cargo or npm workspace.

## Plugins

| Plugin | Version | Kind | Footprint | Summary | Runtime Data |
| --- | --- | --- | --- | --- | --- |
| [`agy-nudge/`](agy-nudge/) | `v0.1.0` | `PreInvocation` Hook + CLI | `458K` bin | Low-latency anti-silence progress nudges, active-time tracking, and CLI diagnostics | `~/.gemini/antigravity/plugin_data/agy-nudge` |
| [`agent-pulse/`](agent-pulse/) | `v0.2.0` | MCP App + CLI | `849K` bin · `118K` UI | Local token, cost, cache-hit, and TTFT/TPS telemetry across `agy`, `pi`, `codex`, and `opencode` | `~/.gemini/antigravity/plugin_data/agent-pulse` |
| [`colab-slide/`](colab-slide/) | `v0.1.0` | MCP App + Python Shim | `1.1M` bin · `171K` UI | Google Colab workspace with `.ipynb` sync, GPU/TPU queueing, dual-mode keep-alive, and batch jobs | `~/.config/colab-slide` |

### `agy-nudge`
- Tracks per-call active execution time while filtering non-UI subagent sessions (`no_ui_session`) and interactive waits (`ask_question`, `ask_custom_permission`).
- Lightweight blockquote reporting contract (`plugin/rules/AGENTS.md` + `plugin/settings.json`):
  - Routine progress: `> <一句自然进展>`
  - Key milestones: `> **<English Label>** · <短主题>\` followed by 2–3 micro-indented `> &ensp;• Done:` / `Finding:` / `Blocker:` / `Next:` lines.
- Diagnostics CLI: `agy-nudge status [--json]`.

### `agent-pulse`
- Read-only local telemetry engine backed by system `libsqlite3` (single-transaction WAL sync, incremental cursor resume, Huber-RLS kinetics, and embedded `schema/pricing.json`).
- Exposes `open_dashboard` (model-visible) and `ui_query` (app-only), plus CLI subcommands `sync`, `statusline`, and `maintain` (`--data-dir` supported).
- Dashboard UI (`v0.2.0`): unified filter and chart-header dual capsules (`Tokens/Cost` + `All/Main/Sub`), 3-state column sorting (`Logs` SQL + aggregate client sort), popover live drag-reordering (`Columns & order`), single-session slicing (`sessionFilter`), top-right `sub` micro-badges, and hairline inline detail cards.

### `colab-slide`
- Single-writer Rust engine (`0o700`/`0o600` local store) with SHA-256 conflict-checked `.ipynb` v4 sync, configurable SSH telemetry polling, dual-mode keep-alive, and queue/job schedulers over a stateless Python `colab_cli` shim (`worker/`).
- Exposes **7 model-visible tools** (`colab_slide`, `colab_status`, `colab_session`, `colab_exec`, `colab_job`, `colab_files`, `colab_profile`) and **4 app-only UI tools**.

## Layout

```text
agy-orbit/
├── LICENSE             # MIT + No Capture License (MITNC-1.1)
├── plugins.toml        # Declarative plugin registry
├── orbit               # Bootstrap wrapper for orbit-cli (428K release binary)
├── orbit-cli/          # Standalone Rust manager CLI
├── spec/               # Native AGY CSS tokens & MCP App contract (non-coupled)
├── agy-nudge/          # PreInvocation hook + status CLI
├── agent-pulse/        # Usage & kinetics MCP App + Preact UI
└── colab-slide/        # Colab gateway MCP App + Preact UI + Python worker
```

## Quick Start

**Prerequisites**
- **Rust** (`edition 2021`, `cargo`) and **system `libsqlite3`** (`agent-pulse`)
- **Node.js + `npm`** (only when rebuilding `agent-pulse/ui` or `colab-slide/ui`)
- **Python 3** (`colab-slide/worker/requirements.txt`: `google-colab-cli>=0.8.0`, `jupyter-kernel-client>=0.9.0`, `requests>=2.28`, `google-auth>=2.0`)

```bash
git clone git@github.com:flynnluo/agy-orbit.git
cd agy-orbit

./orbit check
./orbit install all
```

Reload `agent-pulse` and `colab-slide` in Antigravity's **MCP Servers** panel after upgrading. `agy-nudge` updates its hook binary immediately and loads `rules/AGENTS.md` in new conversations.

## `./orbit` CLI

| Command | Description |
| --- | --- |
| `./orbit list` | Show registered plugins, Cargo/manifest version sync, and install paths |
| `./orbit check [--skip-ui]` | Run decoupling, spec-sync, version-sync, UI bundle budget, and full test gates |
| `./orbit build [name\|all] [--release] [--skip-ui]` | Build UI bundles and Rust binaries |
| `./orbit install [name\|all] [--force] [--skip-ui]` | Build release binaries and install atomically into `~/.gemini/config/plugins/<id>/` |
| `./orbit test [name\|all]` | Run Rust unit/integration tests and Python worker tests |
| `./orbit bench` | Benchmark hook and MCP stdio latency percentiles |
| `./orbit sync-spec` | Vendor `spec/design-tokens.css` into every UI plugin's `00-tokens.css` |
| `./orbit bump <name> <X.Y.Z>` | Synchronize a plugin's version across `Cargo.toml`, `plugin.json`, and `ui/package.json` |

> **Offline rebuilds**: `target/`, `node_modules/`, and `dist/app.html` are gitignored. If `*/dist/app.html` is already present, pass `--skip-ui` to build or test without `node_modules/`; on a fresh clone, run `npm ci && npm run build` in `agent-pulse/ui/` and `colab-slide/ui/` first.

## Design & Isolation Contract

- **Strict decoupling**: `./orbit check` rejects `../` path dependencies, workspace inheritance, and cross-plugin imports.
- **Native AGY surfaces**: UI plugins map directly to host `--color-*` and font variables from [`spec/design-tokens.css`](spec/design-tokens.css)—1px flat borders, zero ambient glow/blur, and compositor-only (`transform`/`opacity`) motion within single-file HTML budgets (`140 KiB` / `180 KiB`).
- **Safe upgrades**: Binaries install atomically (`0o755`), and user-owned config files declared in `plugins.toml` (such as `agy-nudge/settings.json`) are preserved unless `--force` is passed.

## License

Licensed under the [**MIT + No Capture License (MITNC-1.1)**](LICENSE) (`SPDX-License-Identifier: LicenseRef-MITNC-1.1`), derived from [`the-shop/mitnc`](https://github.com/the-shop/mitnc). Each standalone crate carries an identical `LICENSE` copy to remain self-contained.

Section 2 excludes foundation AI model providers engaging in asymmetric research restrictions or asymmetric VIP gating (and their Controlled Groups, pipelines, models, and covered hosting intermediaries); accordingly, `MITNC-1.1` is a **source-available** license rather than an OSI-approved open-source license. Third-party dependencies retain their upstream licenses.
