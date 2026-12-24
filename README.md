# agy-orbit

Monorepo for independent, zero-Node-runtime Antigravity plugins sharing a unified Rust backend foundation (`crates/orbit-agy`, `crates/orbit-mcp`) and native-feeling Preact design system (`packages/orbit-ui`).

Each plugin keeps its own plugin ID, toggle, data directory, and independent semantic version starting at `v0.0.0` (tagged `<plugin>@vX.Y.Z`). Runtime state is strictly isolated between plugins.

## Directory Layout

```text
agy-orbit/
├── Cargo.toml                  # Rust workspace (xtask, crates/*, plugins/*)
├── package.json                # Frontend workspace (packages/*, plugins/*/ui)
├── xtask/                      # Unified CLI: list / build / install / bump / test
├── crates/
│   ├── orbit-agy/              # Zero-dep AGY paths, transcript resolution, time, atomic FS
│   └── orbit-mcp/              # Dual-framing JSON-RPC stdio transport + MCP App helpers
├── packages/
│   └── orbit-ui/               # Preact + Signals + AGY glassmorphism & motion UI kit
└── plugins/
    ├── agy-nudge/              # v0.0.0 · Rust PreInvocation hook + rules/AGENTS.md
    ├── agent-pulse/            # v0.0.0 · Rust + SQLite telemetry dashboard + orbit-ui
    ├── pi-slice/               # v0.0.0 · Pure-Rust Pi RPC bridge + orbit-ui
    └── colab-slide/            # v0.0.0 · Pure-Rust MCP gateway + Python asyncio worker + orbit-ui
```

## Workspace Commands

```bash
# Rust workspace CLI
cargo xtask list
cargo xtask build [name|all] [--release] [--skip-ui]
cargo xtask install [name|all] [--force] [--skip-ui]
cargo xtask bump <name> <X.Y.Z>
cargo xtask test [name|all]

# Offline verification
cargo test --workspace --offline

# Frontend design system & plugin UIs
npm run typecheck
npm run build:ui
```

## Migration Roadmap

- **Phase 0**: Monorepo foundation, `xtask`, `orbit-agy`, `orbit-mcp`, `orbit-ui` (done)
- **Phase 1**: `agy-nudge@v0.0.0` migrated onto `orbit-agy` (done)
- **Phase 2**: `agent-pulse@v0.0.0` (Rust + SQLite + `orbit-ui`) (done)
- **Phase 3**: `pi-slice@v0.0.0` (Rust RPC bridge + `orbit-ui`) (done)
- **Phase 4**: `colab-slide@v0.0.0` (Rust MCP gateway + Python asyncio worker + `orbit-ui`) (done)
