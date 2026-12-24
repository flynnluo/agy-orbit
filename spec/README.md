# agy-orbit Specification Layer

This directory is **non-coupled** documentation and canonical token reference. No plugin compiles against or imports from `spec/`; instead, UI plugins vendor `design-tokens.css` verbatim into `<plugin>/ui/src/styles/00-tokens.css` and `./orbit check` enforces zero drift.

## 1. Standalone Plugin Layout

Each plugin lives directly under the repository root as a completely independent project:

```text
<plugin>/
├── Cargo.toml           # Self-contained (no workspace inheritance, no ../ path deps)
├── Cargo.lock           # Independent lockfile
├── plugin/              # Installed verbatim to ~/.gemini/config/plugins/<plugin>/
│   ├── plugin.json      # Source of truth for version & metadata
│   ├── hooks.json       # (Hook plugins)
│   ├── mcp_config.json  # (MCP App plugins)
│   ├── assets/
│   ├── rules/
│   └── skills/
├── src/                 # Self-contained Rust implementation (no external orbit-* crates)
├── tests/
├── ui/                  # (Optional) self-contained Preact/esbuild UI project
│   ├── package.json     # No workspace or @agy-orbit/ui references
│   ├── tsconfig.json
│   ├── build.mjs        # Bundles single-file ../dist/app.html
│   └── src/styles/00-tokens.css  # Exact copy of spec/design-tokens.css
└── dist/app.html        # Generated single-file MCP App HTML (gitignored)
```

## 2. Native AGY Visual & Motion Contract

- **Host-mapped colors**: Base background, elevated surfaces, borders, text hierarchy, semantic tones, and interactive ring strictly consume `--color-*` host variables injected via `applyHostContext`, with exact native fallbacks (`#ffffff/#f6f7f9/#eceef2` light, `#0f1012/#17181c/#1f2127` dark).
- **Minimal flat surfaces**: No ambient radial glows, no heavy `backdrop-filter: blur(...)` glassmorphism. Use 1px `--agy-border` hairlines and flat `--agy-bg` / `--agy-bg-2` separation.
- **Brand restraint**: Plugin-specific color accents appear only in the brand logo icon and chart/burn-rate data indicators. Controls always follow `--agy-accent` (`--color-ring-primary`).
- **Compositor motion**: Animate `transform` and `opacity` only using the 4-tier timing curve (`90ms` / `140ms` / `200ms` / `110ms`, `--agy-ease-standard` / `--agy-ease-decel` / `--agy-ease-accel`) with zero overshoot bounce and `prefers-reduced-motion: reduce` support.
- **Zero-flash boot**: Keep `html[data-boot="pending"] #root { opacity: 0 }` until host context and initial payload settle, then reveal in one paint frame.

## 3. MCP App Protocol Contract

- UI resource MIME: `text/html;profile=mcp-app`, URI prefix `ui://<plugin>/app.html`, single self-contained HTML under size budget (`agent-pulse`: 140 KiB, `colab-slide`: 180 KiB).
- Transport: dual-framing (NDJSON & Content-Length) JSON-RPC 2.0 over stdio, bounded concurrency, clean cancellation & EOF drain.
- App side: register `ontoolinput`/`ontoolresult`/`ontoolcancelled`/`onhostcontextchanged` before `connect()`; apply host `theme` and `styles.variables` on connect and every change; persist user mutations eagerly via app-only tools (no teardown guarantee).
- Entrypoints (`aux_pane`, `global`) must tolerate empty `{}` input cleanly.

## 4. Installation & Isolation Contract

- Real directories under `~/.gemini/config/plugins/<id>/` (symlinks replaced safely without touching targets).
- Binaries installed atomically to `bin/<id>` with `0o755`.
- User-owned config files listed in `plugins.toml` (`preserve_files`, e.g. `agy-nudge/settings.json`) are never overwritten unless `--force` is passed.
- Runtime data directories remain strictly isolated per plugin.
