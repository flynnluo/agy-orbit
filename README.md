<h3>agy-orbit</h3>

<sub>Zero-coupling standalone plugins for Antigravity, managed by <code>./orbit</code> with a shared native UI spec in <a href="spec/README.md"><code>spec/</code></a>.</sub>

<p>
<a href="https://github.com/flynnluo/agy-orbit/tags"><img alt="Release v0.2.0" src="https://img.shields.io/badge/release-v0.2.0-0f172a?style=flat-square" /></a>
<a href="LICENSE"><img alt="License MITNC-1.1" src="https://img.shields.io/badge/license-MITNC--1.1-dc2626?style=flat-square" /></a>
<img alt="Rust 2021" src="https://img.shields.io/badge/rust-edition%202021-334155?style=flat-square" />
</p>

<h4>Plugins</h4>

| Plugin | Version | Footprint | Scope |
| :--- | :---: | :--- | :--- |
| [**agy&#8209;nudge**](agy-nudge/) | `v0.1.0` | `458K`&nbsp;bin | Anti-silence progress hook &amp; CLI |
| [**agent&#8209;pulse**](agent-pulse/) | `v0.2.0` | `865K`&nbsp;+&nbsp;`127K`&nbsp;UI | Local token, cost &amp; TTFT/TPS telemetry |
| [**colab&#8209;slide**](colab-slide/) | `v0.2.0` | `1.2M`&nbsp;+&nbsp;`215K`&nbsp;UI | Colab `.ipynb` sync, GPU/TPU queue &amp; jobs |

- **agy-nudge** — Tracks per-call active execution time while skipping non-UI subagent sessions and interactive waits; enforces a blockquote progress format and exposes `agy-nudge status [--json]`.
- **agent-pulse** — Read-only `libsqlite3` WAL engine across Antigravity, Pi, Codex, and OpenCode with Huber-RLS kinetics, `open_dashboard`, and CLI tools. In v0.2.0: de-branded `38px` top bar with `Live` pill, 50/50 KPI-aligned filter bar with `…` agent overflow, dual chart capsules, 3-state sorting, `ns-resize` drag-reorder columns, `sessionFilter` slicing, `sub` micro-badges, `3px` zero-gutter overlay scrollbars, chart-snapped integer rows, and hairline detail cards.
- **colab-slide** — Single-writer Rust engine with SHA-256 `.ipynb` sync, SSH telemetry, dual-mode keep-alive, and queue/job schedulers over a stateless Python `colab_cli` shim (7 model-visible and 4 app-only MCP tools). In v0.2.0: Web Launch &amp; Watch auto-adopt, SSH→Kernel `Awake` fallback, stale-WS liveness &amp; reconnect-retry, de-branded `38px` top rail, and a persistent 21-command slash palette.

<h4>Quick Start</h4>

```bash
git clone git@github.com:flynnluo/agy-orbit.git && cd agy-orbit
./orbit check && ./orbit install all
```

<sub><b>Requires:</b> Rust (edition 2021) + system <code>libsqlite3</code> (<code>agent-pulse</code>); Node.js only when rebuilding UI bundles; Python 3 (<code>colab-slide/worker/requirements.txt</code>). Pass <code>--skip-ui</code> when <code>*/dist/app.html</code> already exists, or run <code>npm ci &amp;&amp; npm run build</code> in each <code>ui/</code> dir on a fresh clone. Reload MCP apps in Antigravity's <b>MCP Servers</b> panel after upgrading.</sub>

<details>
<summary><b><code>./orbit</code> CLI reference</b></summary>

| Command | Description |
| :--- | :--- |
| `./orbit list` | Show registered plugins, Cargo/manifest version sync, and install paths |
| `./orbit check [--skip-ui]` | Run decoupling, spec-sync, version-sync, UI budget, and full test gates |
| `./orbit build [name\|all] [--release] [--skip-ui]` | Build UI bundles and Rust binaries |
| `./orbit install [name\|all] [--force] [--skip-ui]` | Build release binaries and install atomically into `~/.gemini/config/plugins/<id>/` |
| `./orbit test [name\|all]` | Run Rust unit/integration tests and Python worker tests |
| `./orbit bench` | Benchmark hook and MCP stdio latency percentiles |
| `./orbit sync-spec` | Vendor `spec/design-tokens.css` into every UI plugin's `00-tokens.css` |
| `./orbit bump <name> <X.Y.Z>` | Sync a plugin's version across `Cargo.toml`, `plugin.json`, and `ui/package.json` |

</details>

<details>
<summary><b>Repository layout, runtime data &amp; isolation contract</b></summary>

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

- **Runtime data**: `agy-nudge` → `~/.gemini/antigravity/plugin_data/agy-nudge` · `agent-pulse` → `~/.gemini/antigravity/plugin_data/agent-pulse` · `colab-slide` → `~/.config/colab-slide`.
- **Strict decoupling**: Each plugin owns its own `Cargo.toml`, `Cargo.lock`, manifest, tests, and `<plugin>@vX.Y.Z` tag; `./orbit check` rejects `../` path dependencies, workspace inheritance, and cross-plugin imports.
- **Native AGY surfaces**: UI plugins map host `--color-*` and font variables from [`spec/design-tokens.css`](spec/design-tokens.css)—1px flat borders, zero ambient glow/blur, and compositor-only (`transform`/`opacity`) motion within single-file HTML budgets (`140 KiB` / `220 KiB`).
- **Safe upgrades**: Binaries install atomically (`0o755`); user-owned files listed in `plugins.toml` (e.g. `agy-nudge/settings.json`) are preserved unless `--force` is passed.

</details>

<h4>License</h4>

Licensed under [**MITNC-1.1**](LICENSE) (`SPDX-License-Identifier: LicenseRef-MITNC-1.1`), derived from [`the-shop/mitnc`](https://github.com/the-shop/mitnc). Each standalone crate carries an identical `LICENSE` copy.

<sub>Section 2 excludes foundation AI model providers engaging in asymmetric research restrictions or asymmetric VIP gating (and their Controlled Groups, pipelines, models, and covered hosting intermediaries); accordingly, MITNC-1.1 is a source-available license rather than an OSI-approved open-source license. Third-party dependencies retain their upstream licenses.</sub>
