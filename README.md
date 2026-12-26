<h3>agy-orbit</h3>

<sub>Zero-coupling standalone plugins for Antigravity, paired with a self-contained Rust manager (<code>./orbit</code>) and shared native UI spec (<a href="spec/README.md"><code>spec/</code></a>).</sub>

<p>
<a href="https://github.com/flynnluo/agy-orbit/tags"><img alt="Release v0.2.0" src="https://img.shields.io/badge/release-v0.2.0-0f172a?style=flat-square" /></a>
<a href="LICENSE"><img alt="License MITNC-1.1" src="https://img.shields.io/badge/license-MITNC--1.1-dc2626?style=flat-square" /></a>
<img alt="Rust 2021" src="https://img.shields.io/badge/rust-edition%202021-334155?style=flat-square" />
</p>

<h4>Plugins</h4>

| Plugin | Version | Footprint | Scope |
| :--- | :--- | :--- | :--- |
| [`agy-nudge`](agy-nudge/) | `v0.1.0` | `458K` bin | `PreInvocation` anti-silence progress nudges & diagnostics CLI |
| [`agent-pulse`](agent-pulse/) | `v0.2.0` | `849K` bin · `118K` UI | Local token, cost, cache-hit & TTFT/TPS telemetry MCP App |
| [`colab-slide`](colab-slide/) | `v0.1.0` | `1.1M` bin · `171K` UI | Google Colab `.ipynb` sync, GPU/TPU queue & batch-job MCP App |

- **`agy-nudge`** — Tracks per-call active execution time while filtering non-UI subagent sessions (`no_ui_session`) and interactive waits (`ask_question`, `ask_custom_permission`); ships a blockquote progress contract (`> <progress>` / `> **Label** · <topic>`) and `agy-nudge status [--json]`.
- **`agent-pulse`** — Read-only `libsqlite3` WAL engine across `agy`, `pi`, `codex`, and `opencode` with Huber-RLS kinetics, embedded `schema/pricing.json`, `open_dashboard` / `ui_query`, and `sync`/`statusline`/`maintain` CLI. The `v0.2.0` UI adds unified dual capsules (`Tokens/Cost` + `All/Main/Sub`), 3-state column sorting, popover live column drag-reordering (`Columns & order`), `sessionFilter` slicing, top-right `sub` micro-badges, and hairline inline detail cards.
- **`colab-slide`** — Single-writer Rust engine (`0o700`/`0o600` store) with SHA-256 `.ipynb` v4 sync, configurable SSH telemetry, dual-mode keep-alive, and queue/job schedulers over a stateless Python `colab_cli` shim (`7` model-visible + `4` app-only MCP tools).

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
- **Native AGY surfaces**: UI plugins map host `--color-*` and font variables from [`spec/design-tokens.css`](spec/design-tokens.css)—1px flat borders, zero ambient glow/blur, and compositor-only (`transform`/`opacity`) motion within single-file HTML budgets (`140 KiB` / `180 KiB`).
- **Safe upgrades**: Binaries install atomically (`0o755`); user-owned files listed in `plugins.toml` (e.g. `agy-nudge/settings.json`) are preserved unless `--force` is passed.

</details>

<h4>License</h4>

Licensed under [**MITNC-1.1**](LICENSE) (`SPDX-License-Identifier: LicenseRef-MITNC-1.1`), derived from [`the-shop/mitnc`](https://github.com/the-shop/mitnc). Each standalone crate carries an identical `LICENSE` copy.

<sub>Section 2 excludes foundation AI model providers engaging in asymmetric research restrictions or asymmetric VIP gating (and their Controlled Groups, pipelines, models, and covered hosting intermediaries); accordingly, MITNC-1.1 is a source-available license rather than an OSI-approved open-source license. Third-party dependencies retain their upstream licenses.</sub>
