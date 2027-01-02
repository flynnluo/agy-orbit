import { callToolJson, createMcpBridge, createRefreshAction, pushToast } from "./kit";
import { signal } from "@preact/signals";
import { defaultColOrder, defaultCols, loadColOrderFromPrefs, loadColsFromPrefs } from "./format";
import type {
  AgentSlug,
  AppQueryArgs,
  DashboardPayload,
  DashboardTab,
  PrefsResultPayload,
  PricingSourceId,
  SortState,
  SubagentFilter,
  TimeRangePreset,
  UnchangedPayload,
} from "./types";

declare const __APP_VERSION__: string | undefined;

export const APP_VERSION =
  typeof __APP_VERSION__ === "string" && __APP_VERSION__.trim() ? __APP_VERSION__.trim() : "0.0.0";

export type ChartMode = "cost" | "tokens" | "requests" | "cache";
export type BreakdownGroup = "family" | "variants";
export type BreakdownSort = "auto" | "cost" | "tokens" | "reqs" | "cache" | "tps";

export const bridge = createMcpBridge({
  name: "Agent Pulse",
  version: APP_VERSION,
  defaultTimeoutMs: 65_000,
});

const PAGE_SIZE = 30;
const LIVE_POLL_BASE_MS = 2_000;
const LIVE_POLL_STEP_MS = 2_000;
const LIVE_POLL_MAX_MS = 15_000;

export const data = signal<DashboardPayload | null>(null);
export const loading = signal(true);
export const hostReady = signal(false);
export const showSkeleton = signal(false);
export const errorMsg = signal<string | null>(null);
export const pricingError = signal<string | null>(null);
export const pricingBusySource = signal<PricingSourceId | null>(null);

export const range = signal<TimeRangePreset>("today");
export const customStartMs = signal<number | null>(null);
export const customEndMs = signal<number | null>(null);
export const customWindowLabel = signal<string | null>(null);
export const agentFilter = signal<AgentSlug | "all">("all");
export const modelFilter = signal("");
export const subagentFilter = signal<SubagentFilter>("all");
export const sessionFilter = signal("");
export const logsSort = signal<SortState>({ by: null, dir: "desc" });
export const aggSort = signal<Record<"providers" | "models", SortState>>({
  providers: { by: null, dir: "desc" },
  models: { by: null, dir: "desc" },
});
export const tab = signal<DashboardTab>("logs");
export const page = signal(1);
export const splitModelsBySource = signal(false);
export const chartMode = signal<ChartMode>("cost");
export const showPrevOverlay = signal(false);
export const chartCollapsed = signal(false);
export const breakdownGroup = signal<BreakdownGroup>("variants");
export const breakdownSort = signal<BreakdownSort>("auto");
export const liveSync = signal(true);
export const dataRev = signal<number | null>(null);
export const lastSyncMs = signal<number | null>(null);
export const visibleCols = signal<Record<DashboardTab, Set<string>>>({
  logs: defaultCols("logs"),
  providers: defaultCols("providers"),
  models: defaultCols("models"),
});
export const colOrder = signal<Record<DashboardTab, string[]>>({
  logs: defaultColOrder("logs"),
  providers: defaultColOrder("providers"),
  models: defaultColOrder("models"),
});
export const colDragging = signal(false);
export const expandedLogUid = signal<string | null>(null);
export const selectedBucketKey = signal<string | null>(null);
export const selectedBucketLabel = signal<string | null>(null);
export const logStartMs = signal<number | null>(null);
export const logEndMs = signal<number | null>(null);

export const newRowUids = signal<Set<string>>(new Set());

export const sourcesOpen = signal(false);
export const colsOpen = signal(false);

function matchMediaNow(query: string): boolean {
  return typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia(query).matches
    : false;
}

export const wideSplit = signal<boolean>(matchMediaNow("(min-width: 900px)"));
export const narrowStream = signal<boolean>(matchMediaNow("(max-width: 899px)"));
export const phoneNarrow = signal<boolean>(matchMediaNow("(max-width: 519px)"));

if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
  const bindMq = (q: string, target: typeof wideSplit) => {
    const mq = window.matchMedia(q);
    target.value = mq.matches;
    if (typeof mq.addEventListener === "function") {
      mq.addEventListener("change", (e: MediaQueryListEvent) => {
        target.value = e.matches;
      });
    }
  };
  bindMq("(min-width: 900px)", wideSplit);
  bindMq("(max-width: 899px)", narrowStream);
  bindMq("(max-width: 519px)", phoneNarrow);
}

let querySeq = 0;
let liveTimer: number | null = null;
let liveInFlight = false;
let liveDelayMs = LIVE_POLL_BASE_MS;
let pendingPayload: DashboardPayload | null = null;
let pendingPrefs: Record<string, unknown> = {};
let newRowClearTimer: number | null = null;

function shouldDeferLiveHydrate(): boolean {
  return sourcesOpen.value || colsOpen.value || colDragging.value;
}

export function flushPendingPayload(): void {
  if (!shouldDeferLiveHydrate() && pendingPayload) {
    const p = pendingPayload;
    pendingPayload = null;
    hydrateFromPayload(p, { isLiveUpdate: true });
  }
}

export function resetLiveDelay(): void {
  liveDelayMs = LIVE_POLL_BASE_MS;
}

export function stopLivePoll(): void {
  if (liveTimer !== null) {
    window.clearTimeout(liveTimer);
    liveTimer = null;
  }
}

export function scheduleLivePoll(delayMs?: number): void {
  stopLivePoll();
  if (!liveSync.value || document.hidden) return;
  liveTimer = window.setTimeout(() => void runLivePoll(), delayMs ?? liveDelayMs);
}

async function callUiQuery<T>(args: AppQueryArgs): Promise<T> {
  return callToolJson<T>(bridge, "ui_query", args as unknown as Record<string, unknown>);
}

function buildQueryArgs(extra: Partial<AppQueryArgs> = {}): AppQueryArgs {
  const args: AppQueryArgs = {
    action: extra.action ?? "query",
    range: range.value,
    tzOffsetMin: -new Date().getTimezoneOffset(),
    agentFilter: agentFilter.value,
    subagentFilter: subagentFilter.value,
    tab: tab.value,
    page: page.value,
    pageSize: PAGE_SIZE,
    splitModelsBySource: splitModelsBySource.value,
    includePrevSeries: showPrevOverlay.value,
    ...extra,
  };
  if (customStartMs.value !== null && customEndMs.value !== null) {
    args.startMs = customStartMs.value;
    args.endMs = customEndMs.value;
  }
  if (modelFilter.value) args.modelFilter = modelFilter.value;
  if (sessionFilter.value) args.sessionFilter = sessionFilter.value;
  const effectiveTab = extra.tab ?? tab.value;
  if (effectiveTab === "logs" && logsSort.value.by) {
    args.sortBy = logsSort.value.by;
    args.sortDir = logsSort.value.dir;
  }
  if (logStartMs.value !== null && logEndMs.value !== null) {
    args.logStartMs = logStartMs.value;
    args.logEndMs = logEndMs.value;
  }
  return args;
}

function normalizeChartMode(v: unknown): ChartMode | null {
  if (v === "stack") return "tokens";
  if (v === "cost" || v === "tokens" || v === "requests" || v === "cache") return v;
  return null;
}

export function hydrateFromPayload(
  payload: DashboardPayload,
  opts?: { isLiveUpdate?: boolean },
): void {
  const prev = data.value;
  if (
    opts?.isLiveUpdate &&
    prev &&
    prev.tab === "logs" &&
    payload.tab === "logs" &&
    prev.page === 1 &&
    payload.page === 1 &&
    prev.range === payload.range
  ) {
    const prevIds = new Set(prev.logs.map((r) => r.eventUid));
    const freshIds = payload.logs.filter((r) => !prevIds.has(r.eventUid)).map((r) => r.eventUid);
    if (freshIds.length > 0 && freshIds.length <= 12) {
      newRowUids.value = new Set(freshIds);
      if (newRowClearTimer !== null) window.clearTimeout(newRowClearTimer);
      newRowClearTimer = window.setTimeout(() => {
        newRowUids.value = new Set();
        newRowClearTimer = null;
      }, 2000);
    }
  }

  data.value = payload;
  range.value = payload.range;
  tab.value = payload.tab;
  page.value = payload.page;
  splitModelsBySource.value = payload.splitModelsBySource;
  lastSyncMs.value = payload.lastSyncMs;
  dataRev.value = payload.dataRev;
  if (typeof payload.prefs?.liveSync === "boolean") liveSync.value = payload.prefs.liveSync;
  const savedMode = normalizeChartMode(payload.prefs?.chartMetric);
  if (savedMode !== null) {
    chartMode.value = savedMode;
  }
  if (typeof payload.prefs?.chartCollapsed === "boolean") {
    chartCollapsed.value = payload.prefs.chartCollapsed;
  }
  if (typeof payload.prefs?.showPrevOverlay === "boolean") {
    showPrevOverlay.value = payload.prefs.showPrevOverlay;
  }
  if (payload.prefs?.breakdownGroup === "family" || payload.prefs?.breakdownGroup === "variants") {
    breakdownGroup.value = payload.prefs.breakdownGroup;
  }
  if (payload.prefs?.visibleCols) {
    visibleCols.value = loadColsFromPrefs(payload.prefs.visibleCols);
  }
  if (payload.prefs?.colOrder) {
    colOrder.value = loadColOrderFromPrefs(payload.prefs.colOrder);
  }
  loading.value = false;
  errorMsg.value = null;
  resetLiveDelay();
}

export async function runLivePoll(): Promise<void> {
  if (!liveSync.value || document.hidden) return;
  if (loading.value || liveInFlight || !data.value) {
    scheduleLivePoll();
    return;
  }
  liveInFlight = true;
  const seq = querySeq;
  try {
    const knownRev = pendingPayload?.dataRev ?? dataRev.value;
    const sc = await callUiQuery<DashboardPayload | UnchangedPayload>(
      buildQueryArgs({
        action: "query",
        triggerSync: true,
        ...(knownRev !== null ? { ifChangedSince: knownRev } : {}),
      }),
    );
    if (seq !== querySeq || !sc) return;
    if ("unchanged" in sc && sc.unchanged === true) {
      if (typeof sc.lastSyncMs === "number") lastSyncMs.value = sc.lastSyncMs;
      dataRev.value = sc.dataRev;
      liveDelayMs = Math.min(LIVE_POLL_MAX_MS, liveDelayMs + LIVE_POLL_STEP_MS);
      return;
    }
    const payload = sc as DashboardPayload;
    if (payload.kpi) {
      resetLiveDelay();
      if (shouldDeferLiveHydrate()) {
        pendingPayload = payload;
        lastSyncMs.value = payload.lastSyncMs;
      } else {
        hydrateFromPayload(payload, { isLiveUpdate: true });
      }
    }
  } catch {
    liveDelayMs = Math.min(LIVE_POLL_MAX_MS, liveDelayMs + LIVE_POLL_STEP_MS);
  } finally {
    liveInFlight = false;
    scheduleLivePoll();
  }
}

export async function runQuery(
  opts: { triggerSync?: boolean; savePrefs?: Record<string, unknown>; silentErrorToast?: boolean } = {},
): Promise<boolean> {
  const seq = ++querySeq;
  pendingPayload = null;
  resetLiveDelay();
  loading.value = true;
  errorMsg.value = null;

  let ok = false;
  const mergedPrefs =
    opts.savePrefs || Object.keys(pendingPrefs).length > 0
      ? { ...pendingPrefs, ...(opts.savePrefs ?? {}) }
      : undefined;
  if (mergedPrefs) pendingPrefs = {};
  try {
    const sc = await callUiQuery<DashboardPayload>(
      buildQueryArgs({
        action: "query",
        triggerSync: opts.triggerSync === true,
        ...(mergedPrefs ? { setPrefs: mergedPrefs } : {}),
      }),
    );
    if (seq !== querySeq) return false;
    if (sc && sc.kpi) {
      hydrateFromPayload(sc);
      ok = true;
    } else {
      loading.value = false;
      errorMsg.value = "Empty response from Agent Pulse server.";
      if (!opts.silentErrorToast) pushToast(errorMsg.value, "err", 3400);
    }
  } catch (err) {
    if (seq !== querySeq) return false;
    loading.value = false;
    const msg = err instanceof Error ? err.message : String(err);
    errorMsg.value = msg;
    if (!opts.silentErrorToast) pushToast(msg, "err", 3400);
  }
  scheduleLivePoll();
  return ok;
}

const syncAction = createRefreshAction(async () => {
  const ok = await runQuery({ triggerSync: true, silentErrorToast: true });
  if (!ok && errorMsg.value) pushToast(errorMsg.value, "err", 3600);
  return ok;
});
export const syncRefreshing = syncAction.refreshing;
export const syncDone = syncAction.done;
export const triggerManualSync = syncAction.trigger;

export function clearBucketSelection(): void {
  selectedBucketKey.value = null;
  selectedBucketLabel.value = null;
  logStartMs.value = null;
  logEndMs.value = null;
}

export function clearCustomWindow(): void {
  customStartMs.value = null;
  customEndMs.value = null;
  customWindowLabel.value = null;
}

export function stepPeriod(dir: -1 | 1): void {
  const DAY = 86_400_000;
  const r = range.value;
  if (r === "all" || r === "24h") return;
  const spanDays = r === "7d" ? 7 : r === "30d" ? 30 : 1;
  const spanMs = spanDays * DAY;
  const d = data.value;
  const curStart = customStartMs.value ?? d?.startMs;
  const curEnd = customEndMs.value ?? d?.endMs;
  if (curStart === undefined || curEnd === undefined) return;

  const tzOffsetMin = -new Date().getTimezoneOffset();
  const tzMs = tzOffsetMin * 60_000;
  const nowShifted = Date.now() + tzMs;
  const todayStart = Math.floor(nowShifted / DAY) * DAY - tzMs;
  const todayEnd = todayStart + DAY - 1;

  const nextStart = curStart + dir * spanMs;
  const nextEnd = nextStart + spanMs - 1;
  if (nextStart > todayStart) return;

  clearBucketSelection();
  expandedLogUid.value = null;
  page.value = 1;

  const fmtDay = (ms: number) => {
    const s = new Date(ms + tzMs);
    return `${String(s.getUTCMonth() + 1).padStart(2, "0")}-${String(s.getUTCDate()).padStart(2, "0")}`;
  };

  if (nextEnd >= todayEnd) {
    clearCustomWindow();
    range.value = r === "yesterday" ? "today" : r;
    void runQuery({ savePrefs: { range: range.value } });
  } else if (spanDays === 1 && nextStart === todayStart - DAY) {
    clearCustomWindow();
    range.value = "yesterday";
    void runQuery({ savePrefs: { range: "yesterday" } });
  } else {
    customStartMs.value = nextStart;
    customEndMs.value = nextEnd;
    customWindowLabel.value =
      spanDays === 1 ? fmtDay(nextStart) : `${fmtDay(nextStart)}–${fmtDay(nextEnd)}`;
    void runQuery();
  }
}

export function activeFilterCount(): number {
  let n = 0;
  if (range.value !== "today" || customStartMs.value !== null) n += 1;
  if (agentFilter.value !== "all") n += 1;
  if (modelFilter.value !== "") n += 1;
  if (subagentFilter.value !== "all") n += 1;
  if (sessionFilter.value !== "") n += 1;
  if (selectedBucketKey.value !== null) n += 1;
  if (tab.value === "logs") {
    if (logsSort.value.by !== null) n += 1;
  } else if (aggSort.value[tab.value].by !== null) {
    n += 1;
  }
  return n;
}

export function hasActiveFilters(): boolean {
  return activeFilterCount() > 0;
}

export function shouldShowResetFilters(): boolean {
  const cnt = activeFilterCount();
  if (cnt === 0) return false;
  // Hide Reset when the only active filter already renders its own dismissible × chip.
  if (cnt === 1 && (selectedBucketKey.value !== null || sessionFilter.value !== "")) {
    return false;
  }
  return true;
}

export function resetFilters(): void {
  range.value = "today";
  clearCustomWindow();
  agentFilter.value = "all";
  modelFilter.value = "";
  subagentFilter.value = "all";
  sessionFilter.value = "";
  clearBucketSelection();
  logsSort.value = { by: null, dir: "desc" };
  aggSort.value = {
    providers: { by: null, dir: "desc" },
    models: { by: null, dir: "desc" },
  };
  expandedLogUid.value = null;
  page.value = 1;
  void runQuery({ savePrefs: { range: "today", subagentFilter: "all" } });
}

export function persistPrefs(entries: Record<string, unknown>): void {
  if (data.value) {
    data.value = { ...data.value, prefs: { ...data.value.prefs, ...entries } };
  }
  if (pendingPayload) {
    pendingPayload.prefs = { ...pendingPayload.prefs, ...entries };
  }
  pendingPrefs = { ...pendingPrefs, ...entries };
  const snapshot = { ...entries };
  void callUiQuery<PrefsResultPayload>({ action: "set_prefs", setPrefs: snapshot })
    .then(() => {
      for (const [k, v] of Object.entries(snapshot)) {
        if (pendingPrefs[k] === v) delete pendingPrefs[k];
      }
    })
    .catch(() => {});
}

const pricingDoneAction = createRefreshAction(async () => true);
export const pricingDone = pricingDoneAction.done;

export async function triggerPricingUpdate(source: PricingSourceId = "all"): Promise<boolean> {
  if (pricingBusySource.value !== null) return false;
  const seq = ++querySeq;
  pendingPayload = null;
  pricingBusySource.value = source;
  pricingError.value = null;
  let ok = false;
  try {
    const sc = await callUiQuery<DashboardPayload>(
      buildQueryArgs({ action: "update_pricing", pricingSource: source }),
    );
    if (seq !== querySeq) return false;
    if (sc && sc.kpi) {
      hydrateFromPayload(sc);
      const upd = sc.pricingUpdate;
      if (upd?.ok) {
        const failed = (upd.sources ?? []).filter((s) => !s.ok);
        if (failed.length > 0) {
          pricingError.value = `${failed.map((f) => f.label).join(", ")} unreachable`;
          pushToast(
            `Updated ${upd.count ?? 0} models (${failed.length} source failed)`,
            "warn",
            3200,
          );
        } else {
          pricingError.value = null;
          pushToast(`Pricing updated · ${upd.count ?? 0} models`, "ok", 2200);
        }
        ok = true;
        if (source === "all") void pricingDoneAction.trigger();
      } else {
        const msg = upd?.error || "Pricing update failed";
        pricingError.value = msg;
        pushToast("Pricing update failed — check Sources", "err", 3400);
      }
    } else {
      pushToast("Empty response from server", "err", 2800);
    }
  } catch (err) {
    if (seq !== querySeq) return false;
    const msg = err instanceof Error ? err.message : String(err);
    pricingError.value = msg;
    pushToast("Pricing update failed — check Sources", "err", 3400);
  } finally {
    pricingBusySource.value = null;
    scheduleLivePoll();
  }
  return ok;
}
