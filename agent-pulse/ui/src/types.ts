export type AgentId = 1 | 2 | 3 | 4;
export type AgentSlug = "agy" | "pi" | "codex" | "opencode";
export type TimeRangePreset = "today" | "24h" | "yesterday" | "7d" | "30d" | "all";
export type SubagentFilter = "all" | "main" | "subagent";
export type DashboardTab = "logs" | "providers" | "models";
export type AppQueryAction = "query" | "set_prefs" | "update_pricing";
export type PricingSourceId = "all" | "magpie" | "models_dev" | "ccswitch";

export interface SourceProbeStatus {
  agentId: AgentId;
  slug: AgentSlug;
  label: string;
  status: "active" | "empty" | "missing";
  sourceCount: number;
  paths: string[];
  note?: string;
}

export interface PricingSourceDiag {
  id: string;
  label: string;
  ok: boolean;
  count: number;
  mirror?: string;
  elapsedMs: number;
  error?: string;
}

export interface KpiSummary {
  totalCostMicroUsd: number;
  totalRequests: number;
  paidRequests: number;
  medianCostMicroUsd: number | null;
  meanPaidCostMicroUsd: number | null;
  freshIn: number;
  cacheHit: number;
  cacheWrite: number;
  outVisible: number;
  outThought: number;
  outTotal: number;
  tokensProcessed: number;
  cacheHitRatePct: number;
  unpricedRequests: number;
  estimatedSharePct: number;
  medianTtftMs: number | null;
  p90TtftMs: number | null;
  medianTpsX10: number | null;
  p90TpsX10: number | null;
}

export interface SeriesBucket {
  bucketKey: string;
  label: string;
  freshIn: number;
  cacheHit: number;
  cacheWrite: number;
  outTotal: number;
  costMicroUsd: number;
  reqCount: number;
}

export interface LogRow {
  eventUid: string;
  tsMs: number;
  agentId: AgentId;
  agentSlug: AgentSlug;
  agentLabel: string;
  sessionId: string;
  providerTag: string;
  rawModel: string;
  canonicalModel: string;
  isPriced: boolean;
  isSubagent: boolean;
  subagentType: string;
  freshIn: number;
  cacheHit: number;
  cacheWrite: number;
  outVisible: number;
  outThought: number;
  costMicroUsd: number;
  costSource: "explicit" | "catalog" | "unpriced";
  durationMs: number | null;
  ttftMs: number | null;
  tpsX10: number | null;
  timingTier: 1 | 2 | 3;
}

export interface ModelSourceRef {
  agentId: AgentId;
  slug: AgentSlug;
  label: string;
  reqCount: number;
  providerTags: string[];
}

export interface AggregateRow {
  key: string;
  label: string;
  agentId?: AgentId;
  sources: ModelSourceRef[];
  reqCount: number;
  freshIn: number;
  cacheHit: number;
  cacheWrite: number;
  outVisible: number;
  outThought: number;
  tokensProcessed: number;
  cacheHitRatePct: number;
  costMicroUsd: number;
  unpricedCount: number;
  medianTtftMs: number | null;
  medianTpsX10: number | null;
  estimatedSharePct: number;
  timedCount: number;
}

export interface AvailableModel {
  name: string;
  reqCount: number;
}

export type SortDir = "asc" | "desc";

export interface SortState {
  by: string | null;
  dir: SortDir;
}

export interface DashboardPayload {
  generatedMs: number;
  range: TimeRangePreset;
  startMs: number;
  endMs: number;
  tzOffsetMin: number;
  bucketMode: "hourly" | "daily";
  splitModelsBySource: boolean;
  kpi: KpiSummary;
  prevKpi?: KpiSummary;
  prevLabel?: string;
  series: SeriesBucket[];
  hasPrevData: boolean;
  prevSeries?: SeriesBucket[];
  availableAgents: Array<{ agentId: AgentId; slug: AgentSlug; label: string; reqCount: number }>;
  availableModels: string[];
  availableModelCounts?: AvailableModel[];
  tab: DashboardTab;
  page: number;
  pageSize: number;
  totalRows: number;
  logs: LogRow[];
  providers: AggregateRow[];
  models: AggregateRow[];
  familyRows?: AggregateRow[];
  familySiblings?: AggregateRow[];
  sources: SourceProbeStatus[];
  lastSyncMs: number | null;
  dataRev: number;
  pricingVersion?: string;
  pricingSources?: PricingSourceDiag[];
  pricingUpdate?: {
    ok: boolean;
    count?: number;
    version?: string;
    error?: string;
    sources?: PricingSourceDiag[];
  };
  prefs: Record<string, unknown>;
}

export interface UnchangedPayload {
  unchanged: true;
  dataRev: number;
  lastSyncMs: number | null;
}

export interface PrefsResultPayload {
  ok: true;
  prefs: Record<string, unknown>;
}

export interface AppQueryArgs {
  action: AppQueryAction;
  pricingSource?: PricingSourceId;
  range?: TimeRangePreset;
  startMs?: number;
  endMs?: number;
  logStartMs?: number;
  logEndMs?: number;
  tzOffsetMin?: number;
  agentFilter?: AgentSlug | "all";
  modelFilter?: string;
  subagentFilter?: SubagentFilter;
  sessionFilter?: string;
  sortBy?: string;
  sortDir?: SortDir;
  tab?: DashboardTab;
  page?: number;
  pageSize?: number;
  splitModelsBySource?: boolean;
  includePrevSeries?: boolean;
  triggerSync?: boolean;
  ifChangedSince?: number;
  setPrefs?: Record<string, unknown>;
}
