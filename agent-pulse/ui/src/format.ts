import type { DashboardTab, TimeRangePreset } from "./types";

function formatDurationMs(ms: number | null | undefined, empty = "—"): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms)) return empty;
  return ms >= 1000 ? `${(ms / 1000).toFixed(1)}s` : `${Math.round(ms)}ms`;
}

function formatClockTime(tsMs: number): string {
  const d = new Date(tsMs);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}:${String(d.getSeconds()).padStart(2, "0")}`;
}

function formatRelativeAge(
  tsMs: number | null | undefined,
  opts?: { now?: number; prefix?: string; empty?: string; justNowSec?: number; compactHours?: boolean },
): string {
  if (!tsMs) return opts?.empty ?? "—";
  const now = opts?.now ?? Date.now();
  const sec = Math.max(0, Math.floor((now - tsMs) / 1000));
  const prefix = opts?.prefix ?? "";
  if (sec < (opts?.justNowSec ?? 5)) return prefix ? `${prefix}just now` : "just now";
  if (sec < 60) return `${prefix}${sec}s ago`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${prefix}${min}m ago`;
  const hrs = Math.floor(min / 60);
  if (opts?.compactHours === false) return `${prefix}${hrs}h ${min % 60}m ago`;
  return `${prefix}${hrs}h ago`;
}

export const fmtUsd = (micro: number): string => {
  const usd = micro / 1_000_000;
  if (usd === 0) return "$0.00";
  return usd < 1 ? `$${usd.toFixed(4)}` : `$${usd.toFixed(2)}`;
};

export const fmtTok = (n: number): string => {
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2)}B`;
  if (n >= 1_000_000) return `${n >= 100_000_000 ? (n / 1_000_000).toFixed(0) : (n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${n >= 100_000 ? (n / 1_000).toFixed(0) : (n / 1_000).toFixed(1)}K`;
  return String(n);
};

export const fmtDur = (ms: number | null): string => formatDurationMs(ms);

export const fmtTime = (tsMs: number): string => formatClockTime(tsMs);

export const fmtDateShort = (tsMs: number): string => {
  const d = new Date(tsMs);
  return `${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")} ${fmtTime(tsMs)}`;
};

export const fmtDateTimeFull = (tsMs: number): string => {
  const d = new Date(tsMs);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")} ${fmtTime(tsMs)}`;
};

export const fmtUsdDetail = (micro: number): string => {
  const usd = micro / 1_000_000;
  if (usd === 0) return "$0.00";
  if (usd < 0.0001) return `$${usd.toFixed(6)}`;
  if (usd < 0.001) return `$${usd.toFixed(5)}`;
  if (usd < 1) return `$${usd.toFixed(4)}`;
  return `$${usd.toFixed(2)}`;
};

export const shortSessionId = (id: string): string => {
  const t = id.trim();
  return t.length <= 10 ? t : t.slice(0, 8);
};

export const formatSourceLabel = (agentLabel: string, providerTag: string): string => {
  const p = providerTag.trim();
  const agyMatch = /^Antigravity \(([^)]+)\)$/i.exec(p);
  if (agyMatch) return `Antigravity · ${agyMatch[1]}`;
  if (!p || p === "Session logs" || p.toLowerCase() === agentLabel.toLowerCase()) return agentLabel;
  return `${agentLabel} · ${p}`;
};

export const formatSubagentPill = (subagentType: string): string => {
  const t = subagentType.trim();
  if (t && t.toLowerCase() !== "subagent") return `Subagent · ${t}`;
  return "Subagent";
};

export const formatTimingTier = (tier: 1 | 2 | 3): { label: string; title: string } => {
  if (tier === 1) return { label: "Exact", title: "Tier 1 · Exact native telemetry" };
  if (tier === 2) return { label: "Projected", title: "Tier 2 · Block-projected timing" };
  return { label: "Estimated", title: "Tier 3 · Kinetic estimated timing" };
};

export const fmtSpeed = (tpsX10: number | null, est: boolean): string =>
  tpsX10 === null ? "—" : `${est ? "≈" : ""}${(tpsX10 / 10).toFixed(tpsX10 >= 1000 ? 0 : 1)} tok/s`;

export const fmtTtft = (ms: number | null, est: boolean): string =>
  ms === null ? "—" : `${est ? "≈" : ""}${fmtDur(ms)}`;

export const fmtAgo = (tsMs: number | null): string =>
  formatRelativeAge(tsMs, { prefix: "Synced ", empty: "Not synced", justNowSec: 10 });

export const fmtAgoCompact = (tsMs: number | null): string | null => {
  if (!tsMs) return null;
  const sec = Math.max(0, Math.floor((Date.now() - tsMs) / 1000));
  if (sec < 10) return "now";
  if (sec < 60) return `${sec}s`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}m`;
  return `${Math.floor(min / 60)}h`;
};

export const shortenHomePath = (path: string): string =>
  path.replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, "~");

export const RANGE_LABELS: Record<TimeRangePreset, string> = {
  today: "Today",
  yesterday: "Yesterday",
  "7d": "Last 7 Days",
  "30d": "Last 30 Days",
  all: "All Time",
};

export interface ColDef {
  id: string;
  label: string;
  shortLabel?: string;
  defaultOn: boolean;
  locked?: boolean;
  pinnedFirst?: boolean;
  num?: boolean;
}

export const TAB_COLS: Record<DashboardTab, ColDef[]> = {
  logs: [
    { id: "time", label: "Time", defaultOn: true, locked: true, pinnedFirst: true },
    { id: "app", label: "App", defaultOn: true },
    { id: "model", label: "Model", defaultOn: true },
    { id: "hitRate", label: "Hit Rate", shortLabel: "HR", defaultOn: true, num: true },
    { id: "speed", label: "Speed", defaultOn: true, num: true },
    { id: "ttft", label: "First token", shortLabel: "TTFT", defaultOn: true, num: true },
    { id: "cacheHit", label: "Cache Hit", shortLabel: "C.Hit", defaultOn: true, num: true },
    { id: "cost", label: "Cost", defaultOn: true, num: true },
    { id: "freshIn", label: "Fresh Input", shortLabel: "In", defaultOn: true, num: true },
    { id: "output", label: "Output", defaultOn: true, num: true },
    { id: "provider", label: "Provider", defaultOn: false },
    { id: "thinking", label: "Thinking", defaultOn: false, num: true },
    { id: "cacheWrite", label: "Cache Write", shortLabel: "C.Wr", defaultOn: false, num: true },
    { id: "totalTime", label: "Total Time", shortLabel: "Dur", defaultOn: false, num: true },
  ],
  providers: [
    { id: "app", label: "App / Source", shortLabel: "App", defaultOn: true, locked: true, pinnedFirst: true },
    { id: "reqs", label: "Reqs", defaultOn: true, num: true },
    { id: "tokens", label: "Tokens", defaultOn: true, num: true },
    { id: "freshIn", label: "Fresh Input", shortLabel: "In", defaultOn: false, num: true },
    { id: "output", label: "Output", defaultOn: false, num: true },
    { id: "thinking", label: "Thinking", defaultOn: false, num: true },
    { id: "cacheHit", label: "Cache Hit", shortLabel: "C.Hit", defaultOn: false, num: true },
    { id: "cacheWrite", label: "Cache Write", shortLabel: "C.Wr", defaultOn: false, num: true },
    { id: "hitRate", label: "Hit Rate", shortLabel: "HR", defaultOn: true, num: true },
    { id: "cost", label: "Cost", defaultOn: true, num: true },
    { id: "speed", label: "Med Speed", shortLabel: "TPS", defaultOn: true, num: true },
    { id: "ttft", label: "Med TTFT", shortLabel: "TTFT", defaultOn: true, num: true },
  ],
  models: [
    { id: "source", label: "Source", defaultOn: true },
    { id: "model", label: "Model", defaultOn: true, locked: true },
    { id: "reqs", label: "Reqs", defaultOn: true, num: true },
    { id: "tokens", label: "Tokens", defaultOn: true, num: true },
    { id: "freshIn", label: "Fresh Input", shortLabel: "In", defaultOn: false, num: true },
    { id: "output", label: "Output", defaultOn: false, num: true },
    { id: "thinking", label: "Thinking", defaultOn: false, num: true },
    { id: "cacheHit", label: "Cache Hit", shortLabel: "C.Hit", defaultOn: false, num: true },
    { id: "cacheWrite", label: "Cache Write", shortLabel: "C.Wr", defaultOn: false, num: true },
    { id: "hitRate", label: "Hit Rate", shortLabel: "HR", defaultOn: true, num: true },
    { id: "cost", label: "Cost", defaultOn: true, num: true },
    { id: "speed", label: "Med Speed", shortLabel: "TPS", defaultOn: true, num: true },
    { id: "ttft", label: "Med TTFT", shortLabel: "TTFT", defaultOn: true, num: true },
  ],
};

export function defaultCols(tab: DashboardTab): Set<string> {
  return new Set(TAB_COLS[tab].filter((c) => c.defaultOn).map((c) => c.id));
}

export function serializeCols(cols: Record<DashboardTab, Set<string>>): Record<DashboardTab, string[]> {
  return {
    logs: Array.from(cols.logs),
    providers: Array.from(cols.providers),
    models: Array.from(cols.models),
  };
}

export function loadColsFromPrefs(raw: unknown): Record<DashboardTab, Set<string>> {
  const out: Record<DashboardTab, Set<string>> = {
    logs: defaultCols("logs"),
    providers: defaultCols("providers"),
    models: defaultCols("models"),
  };
  if (!raw || typeof raw !== "object") return out;
  const obj = raw as Partial<Record<DashboardTab, unknown>>;
  for (const tab of ["logs", "providers", "models"] as DashboardTab[]) {
    const arr = obj[tab];
    if (!Array.isArray(arr)) continue;
    const valid = new Set(TAB_COLS[tab].map((c) => c.id));
    const next = new Set<string>(arr.filter((v): v is string => typeof v === "string" && valid.has(v)));
    for (const c of TAB_COLS[tab]) if (c.locked) next.add(c.id);
    if (next.size > 0) out[tab] = next;
  }
  return out;
}

export function defaultColOrder(tab: DashboardTab): string[] {
  return TAB_COLS[tab].map((c) => c.id);
}

export function normalizeColOrder(tab: DashboardTab, raw: unknown): string[] {
  const defs = TAB_COLS[tab];
  const valid = new Set(defs.map((c) => c.id));
  const pinnedId = defs.find((c) => c.pinnedFirst)?.id;
  const seen = new Set<string>();
  const out: string[] = [];
  if (pinnedId) {
    out.push(pinnedId);
    seen.add(pinnedId);
  }
  if (Array.isArray(raw)) {
    for (const v of raw) {
      if (typeof v === "string" && valid.has(v) && !seen.has(v)) {
        out.push(v);
        seen.add(v);
      }
    }
  }
  for (const c of defs) {
    if (!seen.has(c.id)) {
      out.push(c.id);
      seen.add(c.id);
    }
  }
  return out;
}

export function loadColOrderFromPrefs(raw: unknown): Record<DashboardTab, string[]> {
  const obj = raw && typeof raw === "object" ? (raw as Partial<Record<DashboardTab, unknown>>) : {};
  return {
    logs: normalizeColOrder("logs", obj.logs),
    providers: normalizeColOrder("providers", obj.providers),
    models: normalizeColOrder("models", obj.models),
  };
}

export function serializeColOrder(order: Record<DashboardTab, string[]>): Record<DashboardTab, string[]> {
  return {
    logs: [...order.logs],
    providers: [...order.providers],
    models: [...order.models],
  };
}

export function reorderColIds(
  tab: DashboardTab,
  order: string[],
  fromId: string,
  toId: string,
  placeAfter: boolean,
): string[] {
  if (fromId === toId) return order;
  const pinnedId = TAB_COLS[tab].find((c) => c.pinnedFirst)?.id;
  if (fromId === pinnedId) return order;
  const next = normalizeColOrder(tab, order).filter((id) => id !== fromId);
  const targetIdx = next.indexOf(toId);
  if (targetIdx === -1) return order;
  let insertIdx = placeAfter ? targetIdx + 1 : targetIdx;
  if (pinnedId && insertIdx === 0) insertIdx = 1;
  next.splice(insertIdx, 0, fromId);
  return next;
}
