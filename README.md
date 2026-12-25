# agy-orbit

[![License: MITNC-1.1](https://img.shields.io/badge/License-MITNC--1.1-red.svg)](LICENSE)

> Release **v0.1.0** · Standalone management framework for three **zero-compile-coupling** Antigravity plugins, a non-coupled native AGY design spec (`spec/`), and a self-contained Rust orchestrator (`orbit-cli/`).

Each plugin owns its own `Cargo.toml`, `Cargo.lock`, source tree, tests, optional `ui/` package (`package.json`, `build.mjs`, `kit/`), plugin ID, runtime data directory, and semantic version (tagged `<plugin>@vX.Y.Z`, repo release tagged `vX.Y.Z`). There is **no** root Cargo workspace and **no** root npm workspace.

## Plugins at a Glance

| Plugin | Kind | Version | Binary | UI Bundle (Budget) | Runtime Data |
| --- | --- | --- | --- | --- | --- |
| [`agy-nudge/`](agy-nudge/) | `PreInvocation` hook + CLI | `0.1.0` | `458K` | — | `$PLUGIN_DATA` or `~/.gemini/antigravity/plugin_data/agy-nudge` |
| [`agent-pulse/`](agent-pulse/) | MCP App + CLI | `0.1.0` | `833K` | `98K` (`140 KiB`) | `$PLUGIN_DATA` or `~/.gemini/antigravity/plugin_data/agent-pulse` |
| [`colab-slide/`](colab-slide/) | MCP App + Python shim | `0.1.0` | `1.1M` | `171K` (`180 KiB`) | `~/.config/colab-slide/` (`0o700` dirs, `0o600` files) |

`orbit-cli` itself builds to a `428K` release binary invoked via `./orbit`.

## Directory Layout

```text
agy-orbit/
├── LICENSE             # MIT + No Capture License (MITNC-1.1)
├── plugins.toml        # Declarative registry parsed by orbit-cli
├── orbit               # Executable wrapper around orbit-cli/target/release/orbit-cli
├── orbit-cli/          # v0.1.0 · Standalone Rust CLI: list / build / install / bump / test / sync-spec / check / bench
├── spec/               # Non-coupled native AGY design & protocol reference
│   ├── README.md       # Layout, visual/motion, MCP App, and install contract
│   └── design-tokens.css  # Canonical host-mapped CSS tokens & compositor motion curves
├── agy-nudge/          # v0.1.0 · Rust PreInvocation hook + status CLI + rules/AGENTS.md
├── agent-pulse/        # v0.1.0 · Rust + system libsqlite3 telemetry dashboard + Preact UI
└── colab-slide/        # v0.1.0 · Rust gateway/scheduler + slim Python colab_cli shim + Preact UI
```

## Prerequisites & Quick Start

- **Toolchain**: Rust (`edition 2021`, `cargo`), Node.js + `npm` (for UI plugins), system `libsqlite3` (for `agent-pulse`), Python 3 (for `colab-slide/worker/` with packages from `colab-slide/worker/requirements.txt`: `google-colab-cli>=0.8.0`, `jupyter-kernel-client>=0.9.0`, `requests>=2.28`, `google-auth>=2.0`).
- **Clone & install**:

```bash
git clone git@github.com:flynnluo/agy-orbit.git
cd agy-orbit

# Run full decoupling, spec-sync, version-sync, UI budget, and test gates
./orbit check

# Build release binaries and install into ~/.gemini/config/plugins/<id>/
./orbit build all --release
./orbit install all
```

Restart `agent-pulse` and `colab-slide` in Antigravity's **MCP Servers** settings after installing or upgrading. `agy-nudge` rules take effect in new conversations; its hook binary runs immediately on the next invocation.

## Management Commands

```bash
# Inspect registered plugins, version sync, and install paths
./orbit list

# Unified quality gate:
#   1. Decoupling gate (blocks ../, workspace inheritance, orbit-*, @agy-orbit/ui)
#   2. Spec sync gate (verifies verbatim match with spec/design-tokens.css)
#   3. Version sync gate (Cargo.toml == plugin/plugin.json == ui/package.json)
#   4. UI typecheck & single-file HTML bundle budget gate (skip with --skip-ui)
#   5. orbit-cli + all plugin Rust tests + colab-slide Python shim tests
./orbit check [--skip-ui]

# Sync canonical native AGY tokens into every UI plugin
./orbit sync-spec

# Build, test, benchmark, install, and independently version plugins
./orbit build [name|all] [--release] [--skip-ui]
./orbit test [name|all]
./orbit bench
./orbit install [name|all] [--force] [--skip-ui]
./orbit bump <name> <X.Y.Z>
```

> **Clean checkout / post-cleanup rebuild**: `dist/app.html`, `node_modules/`, and `target/` are gitignored. If `*/dist/app.html` is removed, run `npm ci && npm run build` inside `agent-pulse/ui/` and `colab-slide/ui/` (or run `./orbit build all --release` without `--skip-ui`) before compiling the Rust crates.

## Plugin Details

### `agy-nudge`
- Lean `PreInvocation` hook with fast-path `stdin` handling, per-call active-time tracking, `no_ui_session` subagent filtering, and strict CLI diagnostics (`agy-nudge status [--json]`).
- Lightweight blockquote reporting contract (`plugin/rules/AGENTS.md` + `plugin/settings.json`):
  - Single-line routine progress: `> › <一句自然进展>`
  - Key milestones / blockers: `> **<English Label>**` followed by concise `> - Done:` / `> - Finding:` / `> - Blocker:` / `> - Next:` bullets.
- Existing `~/.gemini/config/plugins/agy-nudge/settings.json` is preserved across installs unless `--force` is passed.

### `agent-pulse`
- Read-only local usage, cost, cache-hit, and estimated TTFT/TPS monitor across `agy`, `pi`, `codex`, and `opencode`, backed by system `libsqlite3` (WAL single-transaction ingestion, bounded Huber-RLS kinetics, and slimmed embedded `schema/pricing.json`).
- Exposes `open_dashboard` (model-visible) and `ui_query` (app-only), plus CLI subcommands `sync`, `statusline`, and `maintain` (`--data-dir` overrides default storage).
- Preact UI aligns with native AGY flat surfaces, unified `Sources & Info` popover, fixed `Tokens`/`Cost` toggle layout, and column picker.

### `colab-slide`
- Single-writer Rust engine for `~/.config/colab-slide/` (`0o700`/`0o600`), bidirectional `.ipynb` v4 I/O with SHA-256 optimistic conflict checks, configurable SSH telemetry polling (`Off` / `10s` / `30s` / `60s` / `3m` / `5m`), default-ON dual-mode keep-alive, and queue/job schedulers, paired with a stateless Python `colab_cli` shim (`worker/`).
- Exposes **7 model-visible MCP tools** (`colab_slide`, `colab_status`, `colab_session`, `colab_exec`, `colab_job`, `colab_files`, `colab_profile`) and **4 app-only tools** (`ui_poll_events`, `ui_overview`, `ui_session_detail`, `ui_action`).
- Top-bar capsule UI merges CCU usage popover, Launch panel, Settings drawer (multi-expand sections), and unified `Notebook` / `Files` / `Log` workspace.

## Native AGY Alignment

All UI plugins consume host CSS variables (`--color-*`, `--font-sans`, `--font-mono`) with exact light/dark fallbacks vendored from `spec/design-tokens.css` into `<plugin>/ui/src/styles/00-tokens.css` (enforced by `./orbit check`). Ambient radial glows and heavy `backdrop-filter: blur(...)` surfaces are excluded in favor of crisp 1px borders, flat surfaces, and compositor-only (`transform`/`opacity`) transitions.

## v0.1.0 Release Highlights

- **Decoupled standalone architecture**: `pi-slice` extracted; `agy-nudge`, `agent-pulse`, `colab-slide`, and `orbit-cli` ship as zero-coupling standalone crates under the repo root.
- **Cross-ablation hardening & efficiency**: Incremental resume state persisted for `codex`/`pi`, `pricing.json` slimmed (`-49.5%`), single-transaction WAL sync, stricter stdio framing/cancellation guards, `colab-slide` `save_jobs` slice fix, `probe_now` aligned to `settings.probeIntervalSec`, and `agy-nudge` strict CLI / malformed config error logging.
- **UI & visual polish**: Native AGY flat theme alignment, refreshed `agy-nudge` and `agent-pulse` logos, `agent-pulse` typography and bottom-row spacing trim, `colab-slide` single-bar header / multi-expand Settings / ECG keep-alive capsule, and lightweight `> ›` / `> **<English Label>**` blockquote progress formatting.

## License

Licensed under the [**MIT + No Capture License (MITNC-1.1)**](LICENSE) (`SPDX-License-Identifier: LicenseRef-MITNC-1.1`), derived from [`the-shop/mitnc`](https://github.com/the-shop/mitnc). Each standalone crate carries its own identical `LICENSE` copy so crates remain zero-coupling and self-contained.

Because Section 2 excludes foundation AI model providers engaging in asymmetric research restrictions or asymmetric VIP gating (and their Controlled Groups, crawlers, pipelines, harnesses, models, and covered hosting intermediaries), `MITNC-1.1` is a **source-available** license rather than an OSI-approved open-source license. Third-party dependencies retain their own upstream licenses.
