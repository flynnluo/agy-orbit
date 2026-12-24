# agy-orbit

Lightweight management framework hosting three **strictly independent, zero-compile-coupling** Antigravity plugins directly under the repository root, alongside a non-coupled native AGY design specification (`spec/`) and a standalone Rust orchestrator (`orbit-cli/`).

Each plugin owns its own `Cargo.toml`, `Cargo.lock`, source tree, tests, optional `ui/` package (`package.json`, `build.mjs`, `kit/`), plugin ID, data directory, and independent semantic version (tagged `<plugin>@vX.Y.Z`, currently `v0.8.0`). There is **no** root Cargo workspace and **no** root npm workspace.

## Directory Layout

```text
agy-orbit/
├── plugins.toml        # Declarative registry parsed by orbit-cli
├── orbit               # Executable wrapper around orbit-cli/target/release/orbit-cli
├── orbit-cli/          # v0.8.0 · Standalone Rust CLI: list / build / install / bump / test / sync-spec / check / bench
├── spec/               # Non-coupled native AGY design & protocol reference
│   ├── README.md       # Layout, visual/motion, MCP App, and install contract
│   └── design-tokens.css  # Canonical host-mapped CSS tokens & compositor motion curves
├── agy-nudge/          # v0.8.0 · Standalone Rust PreInvocation hook + status CLI + rules/AGENTS.md
├── agent-pulse/        # v0.8.0 · Standalone Rust + SQLite telemetry dashboard + flat native AGY Preact UI
└── colab-slide/        # v0.8.0 · Standalone Rust engine (7 model-visible + 4 app-only tools) + slim Python colab_cli shim + flat native AGY Preact UI
```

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

## Plugin Highlights

- **`agy-nudge/`**: Lean `PreInvocation` hook (`stdin` fast path, inlined `util.rs`) and `status [--json]` CLI. User settings at `~/.gemini/config/plugins/agy-nudge/settings.json` are preserved across installs unless `--force` is passed.
- **`agent-pulse/`**: Read-only multi-agent usage/cost/TTFT/TPS monitor (`agy`, `pi`, `codex`, `opencode`) using system `libsqlite3`. UI uses flat native AGY host-mapped surfaces, unified `Sources & Info` popover, and tucked `Split` option inside the column picker.
- **`colab-slide/`**: Single-writer Rust engine for `~/.config/colab-slide/` (`0o700`/`0o600`), `.ipynb` v4 I/O, SSH probes (configurable interval, min `10s` or off), default-ON dual-mode keep-alive, and queue/job schedulers, paired with a stateless Python `colab_cli` shim. Exposes 7 cohesive model-visible MCP tools (`colab_slide`, `colab_status` including `webUrl`, `colab_session`, `colab_exec`, `colab_job`, `colab_files` including `export_log`, `colab_profile`) plus 4 app-only `ui_*` tools.

## Native AGY Alignment

All UI plugins consume host CSS variables (`--color-*`, `--font-sans`, `--font-mono`) with exact light/dark fallbacks from `spec/design-tokens.css`. Ambient radial glows and heavy `backdrop-filter: blur(...)` glass surfaces are intentionally excluded in favor of crisp 1px borders, flat surfaces, and compositor-only (`transform`/`opacity`) transitions.
