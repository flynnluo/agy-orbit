# agent-pulse

Zero-coupling Antigravity MCP App plugin for strictly read-only local token, cost, cache-hit, and TTFT/TPS telemetry across **Antigravity**, **Pi**, **Codex**, and **OpenCode**.

## Highlights (`v0.0.0`)

- **Restrained 4-Tone Chart Identity** — Calm neutral card borders and KPI tile frames; logo-derived `Cost` (Coral), `Tokens` (Azure), `Cache` (Sage/Teal), and `Requests` (Amber) accents live strictly inside chart curves, area/bar gradients, reference guides, peak badges, live breathing endpoint dots, selected bucket pills, and the active KPI `2px` top indicator bar, with fluid KPI typography (`12px` label / `14.5–16.5px` value) and a card container `@container (max-width: 590px)` `2×2` breakpoint to prevent mid-width overflow.
- **Responsive Trend Chart & Zero-Jump Readout** — Removed `Stacked` mode in favor of cleaner curves and top-rounded gradient request bars; equal-slot hit-testing, short dashed drop-lines (selected & subtle hover), center-anchored `avg /h` (`/d`) and `90%` reference labels with solid `--bg-secondary` backing (nudge outward from `50%` if blocked, layered above live dots), floating desktop tooltips (`min-width: 146px`, zero duplicate cost text), and a constant-height `22px` narrow readout (`Peak` / `Selected` / hovered range, `0px` vertical jump).
- **Scrollable Models Card & Decoupled Palette** — Uncapped, height-locked `Models` breakdown with refined `18px`/`16px` top/bottom fade masks, accurate `↓N more` hidden-row counts, `Auto | Cost | Tokens | Requests | Cache | Speed` sort dropdown, `Models`/`Family` toggle, and a muted editorial `--model-1..6` palette decoupled from the 4 KPI metric hues. Compact single-line `Token mix` strip lives inside the Hero card.
- **Focused Semantic Grading** — Strict 4-tier `Cache Hit Rate` grading (`≥90%` success, `75–89.9%` neutral, `50–74.9%` warning, `<50%` danger with `<1,000` cold-start inputs exempted to warning) and 3-tier `TTFT` grading (`<3s` success, `3–10s` neutral, `≥10s` warning). `TPS` stays neutral (unused `modelTpsBaselines` query removed).
- **Navigation & Ergonomics** — `‹ Today ›` period stepper, 4-bar `PulseBars` live/paused/syncing equalizer (dimmed on historical ranges), searchable `ModelSelect`, `scrollLeft`-synced sticky table header, zero-gutter symmetric overlay scroll rail, expanded-row same-session focus dimming, compact icon-only narrow `Reset` button, back-to-top button (`Esc` / `[` / `]`), flat ice-blue `sub: role` pills, and a seamless flat inline `LogInspector` sub-strip (left-anchored 3-zone `Tokens | Duration | Cost` wide bar, orphan-free `1×4` / `3×2` narrow grids, inline `subagent: <role>` pill beside `rawModel` + copy, deduplicated `Antigravity / app` source, exact token counts, anomaly-only `Est.`/`Unpriced` flags, and softened `Session`/`Filter model` actions).
- **Reliability & Pricing Engine** — TPS-aware burst guard v3 with Tier-1 backfill, non-destructive schema migrations, non-blocking background sync when `last_sync_ms > 60s`, directory `mtime` + discover caching, content-hash 3-source pricing merge (`Magpie`, `models.dev`, `cc-switch`), and aligned `<$0.0001` / `Free` USD formatting.

## Architecture

- **Rust engine (`src/`)** — Bundled read-only source adapters (`agy`, `pi`, `codex`, `opencode`), Huber-RLS kinetics, SQLite WAL telemetry store (`~/.gemini/antigravity/plugin_data/agent-pulse/usage.db`), 3-source pricing resolver, and stdio MCP server.
- **Preact UI (`ui/`)** — Single self-contained offline bundle embedded into `dist/app.html` (`ui://agent-pulse/app.html`, `≤ 256 KiB` budget) with plugin-owned tokens and styles.
- **Skill (`plugin/skills/pulse/SKILL.md`)** — Companion `/pulse` workflow instructions.

## CLI Usage

```text
agent-pulse [mcp]       Run MCP stdio server (default)
agent-pulse sync        Run incremental local log sync [--budget-ms N] [--throttle-sec N]
agent-pulse statusline  Print today's single-line usage summary [--sync] [--budget-ms N] [--tz-offset-min N]
agent-pulse maintain    Checkpoint WAL and VACUUM [--no-checkpoint] [--no-vacuum] [--prune-days N]

Common options:
  --db-path <path>        Override SQLite DB path
  --data-dir <path>       Override data directory (default: $PLUGIN_DATA or ~/.gemini/antigravity/plugin_data/agent-pulse)
  --plugin-root <path>    Override root directory for optional schema/pricing files
  --home-dir <path>       Override home directory for log discovery
```

## Build, Test & Install

```bash
npm --prefix ui ci   # First-time UI dependencies
make check           # Verify version sync, UI typecheck/build, and Rust tests
./install.sh         # Build release binary and install to ~/.gemini/config/plugins/agent-pulse/
```

Pass `SKIP_UI=1` (`make check SKIP_UI=1`) or `./install.sh --skip-ui` to reuse an existing `dist/app.html` without running Node.js.

> **Note**: Reload the **Agent Pulse** MCP App pane in Antigravity after upgrading. Source agent logs and databases are never modified.
