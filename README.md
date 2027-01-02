<div align="center">

<h3>agy-orbit</h3>

<p>A collection of completely standalone, zero-coupling plugins for Antigravity—each directory is a self-contained repository-grade project with its own build, tests, UI bundle, and installer.</p>

<p>
  <a href="https://github.com/flynnluo/agy-orbit/tags"><img alt="Release v0.0.0" src="https://img.shields.io/badge/release-v0.0.0-0f172a?style=flat-square" /></a>
  <a href="LICENSE"><img alt="License MIT" src="https://img.shields.io/badge/license-MIT-2563eb?style=flat-square" /></a>
  <img alt="Rust 2021" src="https://img.shields.io/badge/rust-edition%202021-334155?style=flat-square" />
</p>

</div>

---

### Projects

Each project below can be copied out, developed, tested, and installed independently with zero cross-directory dependencies:

| Project | Version | Tag Prefix | Summary |
| :--- | :---: | :---: | :--- |
| [**agy&#8209;nudge**](agy-nudge/) | `v0.0.0` | `agy-nudge/v*` | Anti-silence `PreInvocation` progress nudge hook and diagnostics CLI |
| [**agent&#8209;pulse**](agent-pulse/) | `v0.0.0` | `agent-pulse/v*` | Local token, cost, cache-hit, and TTFT/TPS telemetry MCP App |
| [**colab&#8209;slide**](colab-slide/) | `v0.0.0` | `colab-slide/v*` | Google Colab `.ipynb` sync, Web watch &amp; adopt, and GPU/TPU jobs MCP App |

### Quick Start

Clone the collection and install any project directly from its own directory:

```bash
git clone git@github.com:flynnluo/agy-orbit.git

# Install agy-nudge
cd agy-orbit/agy-nudge && make check && ./install.sh

# Install agent-pulse
cd ../agent-pulse && npm --prefix ui ci && make check && ./install.sh

# Install colab-slide
cd ../colab-slide && npm --prefix ui ci && make check && ./install.sh
```

> **Prerequisites:** Rust (edition 2021), system `libsqlite3` (for `agent-pulse`), Python 3 (for `colab-slide/worker/requirements.txt`), and Node.js (when rebuilding UI bundles for `agent-pulse` or `colab-slide`; pass `--skip-ui` when `dist/app.html` already exists). Reload MCP Apps in Antigravity's **MCP Servers** panel after upgrading.

### Project Highlights

<details>
<summary><b>Architecture &amp; baseline capabilities (<code>v0.0.0</code>)</b></summary>

- **agy-nudge** — Quiet-fuse `PreInvocation` hook (`7 calls / 105s`, `min_calls=3`, `60s` step-gap cap, 6-knob settings) with step-index & adaptive tail state machine, deterministic subagent filtering, meta-tool skipping (incl. `exit_plan_mode`), model handoff telemetry, context-aware 1-line nudges + silent circuit breaker, dual-layer dash/LED checkpoints (`<br>1.` flush sub-items), and `agy-nudge status|tail|doctor|prune [--json]`. Runtime data: `~/.gemini/antigravity/plugin_data/agy-nudge`.
- **agent-pulse** — Read-only `libsqlite3` WAL engine across Antigravity, Pi, Codex, and OpenCode with Huber-RLS kinetics, `open_dashboard`, and CLI tools: logo-derived 4-tone metric palette (`Cost` Coral, `Tokens` Azure, `Cache` Teal, `Requests` Amber) confined to chart elements and active KPI top bar on calm neutral borders, decoupled `--model-1..6` palette for the height-locked scrollable `Models` card, compact single-line `Token mix` strip, `‹ Today ›` period stepper, `PulseBars` live equalizer, searchable `ModelSelect`, sticky table header, flat inline `LogInspector` sub-strip, strict 4-tier `Cache` and 3-tier `TTFT` grading with neutral `TPS`, TPS-aware burst guard v3, and 3-source pricing merge (`Magpie`, `models.dev`, `cc-switch`). Runtime data: `~/.gemini/antigravity/plugin_data/agent-pulse`.
- **colab-slide** — Single-writer Rust engine with SHA-256 `.ipynb` sync, SSH/Kernel telemetry, dual-mode keep-alive, and queue/job schedulers over a stateless Python `colab_cli` shim (7 model-visible and 4 app-only MCP tools): floating non-shifting resizable `SlideDrawer` (`Launch`/`Usage`/`Settings`), inset-grouped `SettingsPanel` with unified `ToggleSwitch` & `100px` `UnitNumberInput` controls, hairline `Environment` strip with one-click diagnostics copy and URL-validated `Workspace Defaults`, unified `UsagePanel` Hero card (`Burn Rate`/`Est. Runway`/`CCU Guard` + `24h`/`7d`/`All` trend chart + grouped `GPU`/`TPU` dot-chips), compact 4-card `LaunchPanel`, interactive empty composer with `⌘K` hint & topbar `?` shortcuts trigger, memoized `CellView` with live elapsed timer, foldable long outputs & `Clear Outputs`, `FilesPanel` inline code preview & new folder, global keyboard shortcuts (`⌘K`, `⌘,`, `⌘⇧L`, `⌘⇧U`, `⌘1-3`, `?`), split state/console `EventBus` ring with process epoch, shim stuck-worker watchdog & protocol handshake, corrupt JSON quarantine, split MCP concurrency pools, and Unix `flock` `$SLIDE_HOME/.lock`. Runtime data: `~/.config/colab-slide`.

</details>

### Release Tags

Each standalone project is versioned independently under its own slash-namespaced Git tag prefix (`<project>/vX.Y.Z`):

```bash
git tag -l "agy-nudge/*"
git tag -l "agent-pulse/*"
git tag -l "colab-slide/*"
```

### Repository Layout

```text
agy-orbit/
├── LICENSE             # MIT License
├── README.md           # Collection index
├── agy-nudge/          # Standalone hook plugin + CLI (Makefile, install.sh, Cargo.toml)
├── agent-pulse/        # Standalone telemetry MCP App + Preact UI (Makefile, install.sh, Cargo.toml, ui/)
└── colab-slide/        # Standalone Colab MCP App + Preact UI + Python worker (Makefile, install.sh, Cargo.toml, ui/, worker/)
```

### License

Licensed under the [**MIT License**](LICENSE) (`SPDX-License-Identifier: MIT`). Each standalone project carries an identical `LICENSE` copy. Third-party dependencies retain their upstream licenses.
