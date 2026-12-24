import type { SessionStats } from "./types";

export interface UsageSpan {
  text: string;
  cls?: string;
}

export interface ContextMetrics {
  tokens: number;
  window: number;
  pctExact: number;
}

export function formatTps(tps?: number): string {
  if (tps === undefined || !Number.isFinite(tps) || tps <= 0) return "--";
  return tps >= 100 ? `${Math.round(tps)} t/s` : `${tps.toFixed(1)} t/s`;
}

export function formatCtxPct(pctExact: number): string {
  if (pctExact <= 0) return "0%";
  if (pctExact < 10) return `${pctExact.toFixed(1)}%`;
  return `${Math.round(pctExact)}%`;
}

export function getCacheHitRate(st: SessionStats): { pct: number; promptTotal: number } | null {
  const promptTotal = st.input + st.cacheRead + st.cacheWrite;
  if (promptTotal <= 0 || (st.cacheRead <= 0 && st.cacheWrite <= 0)) return null;
  return { pct: Math.min(100, (st.cacheRead / promptTotal) * 100), promptTotal };
}

export function shouldShowAvgTps(st: SessionStats, running: boolean): boolean {
  if (running || !st.avgDecodeTps || !Number.isFinite(st.avgDecodeTps) || st.avgDecodeTps <= 0) {
    return false;
  }
  return st.lastDecodeTps === undefined || formatTps(st.avgDecodeTps) !== formatTps(st.lastDecodeTps);
}

export function formatTpsForRail(st: SessionStats, running: boolean): string | null {
  if (running && st.liveDecodeTps !== undefined && Number.isFinite(st.liveDecodeTps) && st.liveDecodeTps > 0) {
    return `~${formatTps(st.liveDecodeTps)}`;
  }
  if (st.lastDecodeTps !== undefined && Number.isFinite(st.lastDecodeTps) && st.lastDecodeTps > 0) {
    return formatTps(st.lastDecodeTps);
  }
  return null;
}

export function getCtxToneClass(pctExact: number): "u-ctx" | "u-ctx warn" | "u-ctx danger" {
  if (pctExact >= 90) return "u-ctx danger";
  if (pctExact >= 70) return "u-ctx warn";
  return "u-ctx";
}

export function buildUsageRailParts(
  st: SessionStats,
  ctx: ContextMetrics | null,
  running: boolean,
  fmtElapsed: (startedAt: number) => string,
  fmtDuration: (ms?: number) => string,
  activeStartedAt?: number,
): UsageSpan[][] {
  const groups: UsageSpan[][] = [];
  if (ctx) {
    groups.push([
      { text: "ctx ", cls: "u-lbl" },
      { text: formatCtxPct(ctx.pctExact), cls: getCtxToneClass(ctx.pctExact) },
    ]);
  }
  if (running || st.totalTokens > 0 || st.toolCount > 0) {
    const toolSpans: UsageSpan[] = [
      { text: String(st.toolCount), cls: "u-tools" },
      { text: ` tool${st.toolCount === 1 ? "" : "s"}`, cls: "u-lbl" },
    ];
    if (st.toolErrors > 0) {
      toolSpans.push(
        { text: "(", cls: "u-lbl" },
        { text: `${st.toolErrors} err`, cls: "u-err" },
        { text: ")", cls: "u-lbl" },
      );
    }
    groups.push(toolSpans);
  }
  const isLiveTps =
    running && st.liveDecodeTps !== undefined && Number.isFinite(st.liveDecodeTps) && st.liveDecodeTps > 0;
  const tpsText = formatTpsForRail(st, running);
  if (tpsText) groups.push([{ text: tpsText, cls: isLiveTps ? "u-speed is-live" : "u-speed" }]);
  if (shouldShowAvgTps(st, running)) {
    groups.push([
      { text: "avg ", cls: "u-lbl" },
      { text: formatTps(st.avgDecodeTps), cls: "u-speed" },
    ]);
  }
  const hitInfo = getCacheHitRate(st);
  if (hitInfo) {
    groups.push([
      { text: "hit ", cls: "u-lbl" },
      { text: `${Math.round(hitInfo.pct)}%`, cls: "u-hit" },
    ]);
  }
  if (running && activeStartedAt) {
    groups.push([{ text: fmtElapsed(activeStartedAt), cls: "u-dur is-live" }]);
  } else if (st.lastDurationMs) {
    groups.push([{ text: fmtDuration(st.lastDurationMs), cls: "u-dur" }]);
  }
  return groups;
}

export function flattenUsageRailParts(groups: UsageSpan[][]): UsageSpan[] {
  const flat: UsageSpan[] = [];
  for (let i = 0; i < groups.length; i += 1) {
    if (i > 0) flat.push({ text: " · ", cls: "u-sep" });
    flat.push(...groups[i]);
  }
  return flat;
}
