# agy-nudge

Standalone ultra-low-latency Rust `PreInvocation` anti-silence hook and diagnostics CLI for Antigravity.

## Highlights (`v0.0.0`)

- **Quiet-Fuse Cadence** — Monitors silent tool-call streaks (`7 calls / 105s`, `min_calls_for_time = 3`, `60s` step-gap cap) using a step-index and adaptive tail state machine so long runs stay readable without spamming.
- **Deterministic Filtering & Circuit Breaker** — Filters subagents deterministically, skips meta-tools (including `exit_plan_mode`), tracks model handoffs, emits context-aware 1-line nudges, and trips a silent circuit breaker after repeated ignored nudges (`consec_ignored_cap = 2`, `max_llm_nudges_per_turn = 4`).
- **Dual-Layer Visual Spec** — Ships companion `plugin/rules/AGENTS.md` instructions with concise single-line dash updates and 4-state LED checkpoint blocks (`<br>1.` flush sub-items).
- **Diagnostics CLI** — Inspect hook state, recent events, health, and stale state files directly from the terminal.

## Configuration (`settings.json`)

User-owned configuration lives at `~/.gemini/config/plugins/agy-nudge/settings.json` (preserved across upgrades unless `./install.sh --force` is passed):

```json
{
  "enabled": true,
  "calls_threshold": 7,
  "active_seconds_threshold": 105,
  "min_calls_for_time": 3,
  "max_llm_nudges_per_turn": 4,
  "consec_ignored_cap": 2
}
```

Runtime state and event logs are isolated under `~/.gemini/antigravity/plugin_data/agy-nudge`.

## CLI Usage

```text
agy-nudge                  Run PreInvocation hook (reads JSON payload from stdin)
agy-nudge status [--json]  Show active streaks, triggers, models, and hook latency
agy-nudge tail [--json]    Inspect recent hook events
agy-nudge doctor [--json]  Verify installation, settings, and state health
agy-nudge prune [--json]   Clean stale temporary files and legacy v2 state
```

## Build, Test & Install

```bash
make check          # Verify version sync and run unit + integration tests
./install.sh        # Build release binary and install to ~/.gemini/config/plugins/agy-nudge/
```

Pass `./install.sh --force` only if you want to overwrite your existing `settings.json` with the shipped defaults.
