---
name: pulse
description: Open the Agent Pulse usage dashboard or report local token consumption, cache hit rate, cost, TTFT, and TPS across Antigravity, Pi, Codex, and OpenCode.
---

# Agent Pulse

Call the `agent-pulse_app` MCP server's `open_dashboard` tool to inspect local multi-agent usage metrics (`today`, `24h`, `yesterday`, `7d`, `30d`, `all`) with zero-proxy incremental log syncing.

- Pass `{}` for the default view (returns immediately from cached SQLite data; when the last sync is older than 60s it triggers a non-blocking background sync) or filter via `range`, `tzOffsetMin`, `agentFilter`, `modelFilter`, `subagentFilter`, `sessionFilter`, `triggerSync`.
- Pass `triggerSync: true` when you want a fresh synchronous scan for CLI or text-only reporting.
- In CLI or text-only contexts, summarize the returned Markdown table directly (cost, requests, tokens, cache hit rate, median TTFT/TPS, marking `≈` estimates and `Unpriced` models).
- Source logs and databases are strictly read-only.
