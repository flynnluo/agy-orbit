//! Domain types and JSON serialization contracts for the `agent-pulse` UI and CLI.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub const AGENT_AGY: i64 = 1;
pub const AGENT_PI: i64 = 2;
pub const AGENT_CODEX: i64 = 3;
pub const AGENT_OPENCODE: i64 = 4;

pub fn agent_slug(agent_id: i64) -> &'static str {
    match agent_id {
        AGENT_AGY => "agy",
        AGENT_PI => "pi",
        AGENT_CODEX => "codex",
        AGENT_OPENCODE => "opencode",
        _ => "agy",
    }
}

pub fn agent_label(agent_id: i64) -> &'static str {
    match agent_id {
        AGENT_AGY => "Antigravity",
        AGENT_PI => "Pi",
        AGENT_CODEX => "Codex",
        AGENT_OPENCODE => "OpenCode",
        _ => "Unknown",
    }
}

pub fn agent_id_from_slug(slug: &str) -> Option<i64> {
    match slug {
        "agy" => Some(AGENT_AGY),
        "pi" => Some(AGENT_PI),
        "codex" => Some(AGENT_CODEX),
        "opencode" => Some(AGENT_OPENCODE),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct SyncCursor {
    pub source_path: String,
    pub agent_id: i64,
    pub inode: String,
    pub byte_offset: u64,
    pub last_rowid: i64,
    pub file_size: u64,
    pub mtime_ms: i64,
    pub wal_size: u64,
    pub wal_mtime_ms: i64,
    pub aux_offset: u64,
    pub aux_inode: String,
    pub aux_size: u64,
    pub updated_ms: i64,
}

impl SyncCursor {
    pub fn empty(source_path: String, agent_id: i64) -> Self {
        Self {
            source_path,
            agent_id,
            inode: "0".to_owned(),
            byte_offset: 0,
            last_rowid: 0,
            file_size: 0,
            mtime_ms: 0,
            wal_size: 0,
            wal_mtime_ms: 0,
            aux_offset: 0,
            aux_inode: "0".to_owned(),
            aux_size: 0,
            updated_ms: 0,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RawTurnTiming {
    pub tier: u8, // 1 | 2 | 3
    pub duration_ms: Option<f64>,
    pub native_ttft_ms: Option<f64>,
    pub native_stream_ms: Option<f64>,
    pub first_block_delay_ms: Option<f64>,
    pub first_block_tokens: Option<f64>,
    pub tail_decode_ms: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct NormalizedUsageRecord {
    pub event_uid: String,
    pub ts_ms: i64,
    pub agent_id: i64,
    pub session_id: String,
    pub provider_tag: String,
    pub raw_model: String,
    pub is_subagent: bool,
    pub subagent_type: String,
    pub fresh_in: i64,
    pub cache_hit: i64,
    pub cache_write: i64,
    pub out_visible: i64,
    pub out_thought: i64,
    pub explicit_cost_micro_usd: Option<i64>,
    pub timing: RawTurnTiming,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceProbeStatus {
    pub agent_id: i64,
    pub slug: String,
    pub label: String,
    pub status: String, // "active" | "empty" | "missing"
    pub source_count: usize,
    pub paths: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ScanResult {
    pub cursor: SyncCursor,
    pub records: Vec<NormalizedUsageRecord>,
    pub skipped_busy: bool,
    pub skipped_unchanged: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeRangePreset {
    Today,
    #[serde(rename = "24h")]
    Last24Hours,
    Yesterday,
    #[serde(rename = "7d")]
    SevenDays,
    #[serde(rename = "30d")]
    ThirtyDays,
    All,
}

impl TimeRangePreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Last24Hours => "24h",
            Self::Yesterday => "yesterday",
            Self::SevenDays => "7d",
            Self::ThirtyDays => "30d",
            Self::All => "all",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "today" => Some(Self::Today),
            "24h" => Some(Self::Last24Hours),
            "yesterday" => Some(Self::Yesterday),
            "7d" => Some(Self::SevenDays),
            "30d" => Some(Self::ThirtyDays),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct QueryParams {
    pub range: Option<TimeRangePreset>,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub log_start_ms: Option<i64>,
    pub log_end_ms: Option<i64>,
    pub tz_offset_min: Option<i32>,
    pub agent_filter: Option<String>,
    pub model_filter: Option<String>,
    pub subagent_filter: Option<String>,
    pub session_filter: Option<String>,
    pub sort_by: Option<String>,
    pub sort_dir: Option<String>,
    pub tab: Option<String>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
    pub split_models_by_source: Option<bool>,
    pub include_prev_series: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KpiSummary {
    pub total_cost_micro_usd: i64,
    pub total_requests: usize,
    pub paid_requests: usize,
    pub median_cost_micro_usd: Option<i64>,
    pub mean_paid_cost_micro_usd: Option<i64>,
    pub fresh_in: i64,
    pub cache_hit: i64,
    pub cache_write: i64,
    pub out_visible: i64,
    pub out_thought: i64,
    pub out_total: i64,
    pub tokens_processed: i64,
    pub cache_hit_rate_pct: f64,
    pub unpriced_requests: usize,
    pub estimated_share_pct: f64,
    pub median_ttft_ms: Option<i64>,
    pub p90_ttft_ms: Option<i64>,
    pub median_tps_x10: Option<i64>,
    pub p90_tps_x10: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesBucket {
    pub bucket_key: String,
    pub label: String,
    pub fresh_in: i64,
    pub cache_hit: i64,
    pub cache_write: i64,
    pub out_total: i64,
    pub cost_micro_usd: i64,
    pub req_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogRow {
    pub event_uid: String,
    pub ts_ms: i64,
    pub agent_id: i64,
    pub agent_slug: String,
    pub agent_label: String,
    pub session_id: String,
    pub provider_tag: String,
    pub raw_model: String,
    pub canonical_model: String,
    pub is_priced: bool,
    pub is_subagent: bool,
    pub subagent_type: String,
    pub fresh_in: i64,
    pub cache_hit: i64,
    pub cache_write: i64,
    pub out_visible: i64,
    pub out_thought: i64,
    pub cost_micro_usd: i64,
    pub cost_source: String,
    pub duration_ms: Option<i64>,
    pub ttft_ms: Option<i64>,
    pub tps_x10: Option<i64>,
    pub timing_tier: u8,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSourceRef {
    pub agent_id: i64,
    pub slug: String,
    pub label: String,
    pub req_count: usize,
    pub provider_tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AggregateRow {
    pub key: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<i64>,
    pub sources: Vec<ModelSourceRef>,
    pub req_count: usize,
    pub fresh_in: i64,
    pub cache_hit: i64,
    pub cache_write: i64,
    pub out_visible: i64,
    pub out_thought: i64,
    pub tokens_processed: i64,
    pub cache_hit_rate_pct: f64,
    pub cost_micro_usd: i64,
    pub unpriced_count: usize,
    pub median_ttft_ms: Option<i64>,
    pub median_tps_x10: Option<i64>,
    pub estimated_share_pct: f64,
    pub timed_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableAgent {
    pub agent_id: i64,
    pub slug: String,
    pub label: String,
    pub req_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableModel {
    pub name: String,
    pub req_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PricingSourceDiag {
    pub id: String,
    pub label: String,
    pub ok: bool,
    pub count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirror: Option<String>,
    pub elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PricingUpdateStatus {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<PricingSourceDiag>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardPayload {
    pub generated_ms: i64,
    pub range: TimeRangePreset,
    pub start_ms: i64,
    pub end_ms: i64,
    pub tz_offset_min: i32,
    pub bucket_mode: String,
    pub split_models_by_source: bool,
    pub kpi: KpiSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev_kpi: Option<KpiSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev_label: Option<String>,
    pub series: Vec<SeriesBucket>,
    pub has_prev_data: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prev_series: Vec<SeriesBucket>,
    pub available_agents: Vec<AvailableAgent>,
    pub available_models: Vec<String>,
    pub available_model_counts: Vec<AvailableModel>,
    pub tab: String,
    pub page: i64,
    pub page_size: i64,
    pub total_rows: usize,
    pub logs: Vec<LogRow>,
    pub providers: Vec<AggregateRow>,
    pub models: Vec<AggregateRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub family_rows: Vec<AggregateRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub family_siblings: Vec<AggregateRow>,
    pub sources: Vec<SourceProbeStatus>,
    pub last_sync_ms: Option<i64>,
    pub data_rev: i64,
    pub pricing_version: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pricing_sources: Vec<PricingSourceDiag>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing_update: Option<PricingUpdateStatus>,
    pub prefs: BTreeMap<String, Value>,
}

#[derive(Debug, Clone)]
pub struct MaintainOptions {
    pub checkpoint: bool,
    pub vacuum: bool,
    pub prune_days: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintainResult {
    pub checkpoint: Option<String>,
    pub vacuumed: bool,
    pub pruned_events: usize,
    pub pruned_orphan_models: usize,
    pub size_before_bytes: Option<u64>,
    pub size_after_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatuslineAgent {
    pub agent_id: i64,
    pub slug: String,
    pub label: String,
    pub cost_micro_usd: i64,
    pub req_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatuslineData {
    pub cost_micro_usd: i64,
    pub req_count: usize,
    pub cache_hit_rate_pct: f64,
    pub by_agent: Vec<StatuslineAgent>,
}
