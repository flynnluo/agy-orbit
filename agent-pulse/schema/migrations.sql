-- Antigravity Agent Pulse SQLite Schema (v2 — slim single-source-of-truth)
-- Managed via PRAGMA user_version = 2.
-- Units:
--   ts_ms / duration_ms / ttft_ms : integer milliseconds (UTC for ts_ms)
--   cost_micro_usd / explicit_cost: integer micro-USD (1 USD = 1,000,000)
--   tps_x10                       : integer tokens-per-second * 10 (NULL when gated)

CREATE TABLE IF NOT EXISTS sync_cursors (
    source_path  TEXT PRIMARY KEY,
    agent_id     INTEGER NOT NULL, -- 1:agy, 2:pi, 3:codex, 4:opencode
    inode        TEXT NOT NULL DEFAULT '0',
    byte_offset  INTEGER NOT NULL DEFAULT 0,
    last_rowid   INTEGER NOT NULL DEFAULT 0,
    file_size    INTEGER NOT NULL DEFAULT 0,
    mtime_ms     INTEGER NOT NULL DEFAULT 0,
    wal_size     INTEGER NOT NULL DEFAULT 0,
    wal_mtime_ms INTEGER NOT NULL DEFAULT 0,
    aux_offset   INTEGER NOT NULL DEFAULT 0,
    aux_inode    TEXT NOT NULL DEFAULT '0',
    aux_size     INTEGER NOT NULL DEFAULT 0,
    updated_ms   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_meta (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ui_prefs (
    key        TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS dim_models (
    model_id       INTEGER PRIMARY KEY AUTOINCREMENT,
    raw_name       TEXT NOT NULL UNIQUE,
    canonical_name TEXT NOT NULL, -- prefix-stripped display name (preserves effort suffix)
    is_priced      INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS usage_events (
    event_uid      TEXT PRIMARY KEY,
    ts_ms          INTEGER NOT NULL,
    agent_id       INTEGER NOT NULL, -- 1:agy, 2:pi, 3:codex, 4:opencode
    session_id     TEXT NOT NULL DEFAULT '',
    provider_tag   TEXT NOT NULL DEFAULT 'Session logs',
    model_id       INTEGER NOT NULL REFERENCES dim_models(model_id),
    is_subagent    INTEGER NOT NULL DEFAULT 0,
    subagent_type  TEXT NOT NULL DEFAULT '',
    fresh_in       INTEGER NOT NULL DEFAULT 0,
    cache_hit      INTEGER NOT NULL DEFAULT 0,
    cache_write    INTEGER NOT NULL DEFAULT 0,
    out_visible    INTEGER NOT NULL DEFAULT 0,
    out_thought    INTEGER NOT NULL DEFAULT 0,
    cost_micro_usd INTEGER NOT NULL DEFAULT 0,
    explicit_cost  INTEGER, -- non-NULL => logged natively by source (preserved on reprice)
    duration_ms    INTEGER,
    ttft_ms        INTEGER,
    tps_x10        INTEGER,
    timing_tier    INTEGER NOT NULL DEFAULT 3 -- 1:native, 2:block-proj, 3:huber-rls
);

-- Covering index for single-pass KPI, chart, provider/model aggregate, median & statusline queries.
CREATE INDEX IF NOT EXISTS idx_events_ts_cover ON usage_events(
    ts_ms DESC, agent_id, model_id, is_subagent, provider_tag,
    fresh_in, cache_hit, cache_write, out_visible, out_thought,
    cost_micro_usd, explicit_cost, ttft_ms, tps_x10, timing_tier
);
CREATE INDEX IF NOT EXISTS idx_events_agent_ts ON usage_events(agent_id, ts_ms DESC);
CREATE INDEX IF NOT EXISTS idx_events_model ON usage_events(model_id);

CREATE TABLE IF NOT EXISTS model_kinetic_state (
    agent_id     INTEGER NOT NULL,
    model_id     INTEGER NOT NULL,
    sample_count INTEGER NOT NULL DEFAULT 0,
    theta_json   TEXT NOT NULL,
    cov_json     TEXT NOT NULL,
    updated_ms   INTEGER NOT NULL,
    PRIMARY KEY (agent_id, model_id)
);
