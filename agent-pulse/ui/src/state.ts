import { callToolJson, createOrbitBridge, createRefreshAction, pushToast } from "./kit";
import { signal } from "@preact/signals";
import { defaultColOrder, defaultCols, loadColOrderFromPrefs, loadColsFromPrefs } from "./format";
import type {
  AgentSlug,
  AppQueryArgs,
  DashboardPayload,
  DashboardTab,
  PrefsResultPayload,
  SortState,
  SubagentFilter,
  TimeRangePreset,
  UnchangedPayload,
} from "./types";

declare const __APP_VERSION__: string | undefined;

export const APP_VERSION =
  typeof __APP_VERSION__ === "string" && __APP_VERSION__.trim() ? __APP_VERSION__.trim() : "0.0.0";

export const bridge = createOrbitBridge({
  name: "Agent Pulse",
  version: APP_VERSION,
  defaultTimeoutMs: 30_000,
});

const PAGE_SIZE = 30;
const LIVE_POLL_BASE_MS = 2_000;
const LIVE_POLL_STEP_MS = 1_000;
const LIVE_POLL_MAX_MS = 6_000;

export const data = signal<DashboardPayload | null>(null);
export const loading = signal(true);
export const hostReady = signal(false);
export const showSkeleton = signal(false);
export const errorMsg = signal<string | null>(null);
export const range = signal<TimeRangePreset>("today");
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
export const chartMetric = signal<"tokens" | "cost">("tokens");
export const chartCollapsed = signal(false);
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
export const logStartMs = signal<number | null>(null);
export const logEndMs = signal<number | null>(null);

export const sourcesOpen = signal(false);
export const colsOpen = signal(false);
export const compactLayout = signal<boolean>(
  typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia("(max-width: 680px)").matches
    : false,
);

if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
  const mq = window.matchMedia("(max-width: 680px)");
  const onChange = (e: MediaQueryListEvent) => {
    compactLayout.value = e.matches;
  };
  if (typeof mq.addEventListener === "function") {
    mq.addEventListener("change", onChange);
  }
}

let querySeq = 0;
let liveTimer: number | null = null;
let liveInFlight = false;
let liveDelayMs = LIVE_POLL_BASE_MS;
let pendingPayload: DashboardPayload | null = null;

function shouldDeferLiveHydrate(): boolean {
  return sourcesOpen.value || colsOpen.value || colDragging.value;
}

export function flushPendingPayload(): void {
  if (!shouldDeferLiveHydrate() && pendingPayload) {
    const p = pendingPayload;
    pendingPayload = null;
    hydrateFromPayload(p);
  }
}

export function closeAllPopovers(flushPending = true): void {
  sourcesOpen.value = false;
  colsOpen.value = false;
  if (flushPending) flushPendingPayload();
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
    ...extra,
  };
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

export function hydrateFromPayload(payload: DashboardPayload): void {
  data.value = payload;
  range.value = payload.range;
  tab.value = payload.tab;
  page.value = payload.page;
  splitModelsBySource.value = payload.splitModelsBySource;
  lastSyncMs.value = payload.lastSyncMs;
  dataRev.value = payload.dataRev;
  if (typeof payload.prefs?.liveSync === "boolean") liveSync.value = payload.prefs.liveSync;
  if (payload.prefs?.chartMetric === "cost" || payload.prefs?.chartMetric === "tokens") {
    chartMetric.value = payload.prefs.chartMetric;
  }
  if (typeof payload.prefs?.chartCollapsed === "boolean") {
    chartCollapsed.value = payload.prefs.chartCollapsed;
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
        hydrateFromPayload(payload);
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
  try {
    const sc = await callUiQuery<DashboardPayload>(
      buildQueryArgs({
        action: "query",
        triggerSync: opts.triggerSync === true,
        ...(opts.savePrefs ? { setPrefs: opts.savePrefs } : {}),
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

export function hasActiveFilters(): boolean {
  return (
    range.value !== "today" ||
    agentFilter.value !== "all" ||
    modelFilter.value !== "" ||
    subagentFilter.value !== "all" ||
    sessionFilter.value !== "" ||
    selectedBucketKey.value !== null ||
    logsSort.value.by !== null ||
    aggSort.value.providers.by !== null ||
    aggSort.value.models.by !== null
  );
}

export function resetFilters(): void {
  range.value = "today";
  agentFilter.value = "all";
  modelFilter.value = "";
  subagentFilter.value = "all";
  sessionFilter.value = "";
  selectedBucketKey.value = null;
  logStartMs.value = null;
  logEndMs.value = null;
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
  void callUiQuery<PrefsResultPayload>({ action: "set_prefs", setPrefs: entries }).catch(() => {});
}

const pricingAction = createRefreshAction(async () => {
  const seq = ++querySeq;
  pendingPayload = null;
  loading.value = true;
  errorMsg.value = null;
  let ok = false;
  try {
    const sc = await callUiQuery<DashboardPayload>(buildQueryArgs({ action: "update_pricing" }));
    if (seq !== querySeq) return false;
    if (sc && sc.kpi) {
      hydrateFromPayload(sc);
      if (sc.pricingUpdate?.ok) {
        pushToast(`Updated ${sc.pricingUpdate.count ?? 0} models (${sc.pricingUpdate.version})`, "ok");
        ok = true;
      } else {
        const msg = sc.pricingUpdate?.error || "Pricing update failed";
        errorMsg.value = msg;
        pushToast(msg, "err", 3800);
      }
    } else {
      loading.value = false;
      pushToast("Empty response from server", "err");
    }
  } catch (err) {
    if (seq !== querySeq) return false;
    loading.value = false;
    const msg = err instanceof Error ? err.message : String(err);
    errorMsg.value = msg;
    pushToast(msg, "err", 3800);
  }
  scheduleLivePoll();
  return ok;
});
export const pricingRefreshing = pricingAction.refreshing;
export const pricingDone = pricingAction.done;
export const triggerPricingUpdate = pricingAction.trigger;
