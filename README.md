# agy-orbit

Monorepo for independent, zero-Node-runtime Antigravity plugins sharing a unified Rust backend foundation (`crates/orbit-agy`, `crates/orbit-mcp`) and native-aligned Preact design system (`packages/orbit-ui`).

Each plugin keeps its own plugin ID, toggle, data directory, and independent semantic version starting at `v0.0.0` (tagged `<plugin>@vX.Y.Z`). Runtime state is strictly isolated between plugins.

## Directory Layout

```text
agy-orbit/
├── Cargo.toml                  # Rust workspace (xtask, crates/*, plugins/*)
├── package.json                # Frontend workspace (packages/*, plugins/*/ui)
├── xtask/                      # Unified CLI: list / build / install / bump / test / check / bench
├── crates/
│   ├── orbit-agy/              # Zero-dep AGY paths, transcript/time, sha256, proc, redaction, 0o600/0o700 atomic FS
│   └── orbit-mcp/              # Dual-framing JSON-RPC stdio transport, arg validators, router, ring event log
├── packages/
│   └── orbit-ui/               # Preact + Signals + AGY tokens/icons/markdown/motion UI kit
└── plugins/
    ├── agy-nudge/              # v0.0.0 · Rust PreInvocation hook + rules/AGENTS.md
    ├── agent-pulse/            # v0.0.0 · Rust + system libsqlite3 telemetry dashboard + orbit-ui
    ├── pi-slice/               # v0.0.0 · Pure-Rust Pi RPC bridge + orbit-ui
    └── colab-slide/            # v0.0.0 · Rust single-writer runtime/scheduler/notebook engine + slim Python colab_cli shim + orbit-ui
```

## Workspace Commands

```bash
# Unified quality gate (version sync + Rust tests + colab-slide Python tests + UI typecheck/build)
cargo xtask check [--skip-ui]

# Performance & binary/bundle size benchmark (includes warmup + p50/p95/min/max)
cargo xtask bench

# Rust workspace CLI
cargo xtask list
cargo xtask build [name|all] [--release] [--skip-ui]
cargo xtask install [name|all] [--force] [--skip-ui]
cargo xtask bump <name> <X.Y.Z>
cargo xtask test [name|all]

# Offline Rust verification
cargo test --workspace --offline

# Frontend design system & plugin UIs
npm run typecheck
npm run build:ui
```

## Architecture Notes

- **`colab-slide` single-writer model**: Rust owns `~/.config/colab-slide/` (`0o700` dirs / `0o600` files), `.ipynb` v4 parsing/serialization, SSH probes, and queue/keep-alive/job schedulers. The Python `worker/` is a lazy, stateless `colab_cli` RPC shim (no `nbformat` dependency).
- **Strict isolation**: `cargo xtask install` installs real directories under `~/.gemini/config/plugins/` and preserves user settings files (such as `agy-nudge/settings.json`).
