import { Collapse } from "../kit";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import {
  bucketBounds,
  computeMonotoneRuns,
  niceCeil,
  valueForMode,
  type PlotPoint,
} from "../charts/geometry";
import {
  fmtBucketRangeLabel,
  fmtSpeed,
  fmtTok,
  fmtTtft,
  fmtUsd,
} from "../format";
import { UiIcon } from "../icons";
import { cacheTone, toneClass } from "../metrics";
import {
  chartCollapsed,
  chartMode,
  clearBucketSelection,
  expandedLogUid,
  loading,
  logEndMs,
  logStartMs,
  page,
  persistPrefs,
  phoneNarrow,
  runQuery,
  selectedBucketKey,
  selectedBucketLabel,
  showPrevOverlay,
  syncRefreshing,
  tab,
  wideSplit,
  type ChartMode,
} from "../state";
import type { DashboardPayload, SeriesBucket } from "../types";

const CHART_METRIC_TITLES: Record<ChartMode, string> = {
  cost: "Cost",
  tokens: "Tokens",
  cache: "Cache",
  requests: "Requests",
};

function fmtPrimaryBucketValue(
  b: SeriesBucket,
  mode: ChartMode,
): { text: string; toneCls: string } {
  if (mode === "cost") return { text: fmtUsd(b.costMicroUsd), toneCls: "" };
  if (mode === "requests") return { text: `${b.reqCount.toLocaleString()} requests`, toneCls: "" };
  if (mode === "cache") {
    const inTot = b.freshIn + b.cacheHit + b.cacheWrite;
    if (inTot <= 0) return { text: "No requests", toneCls: " ap-cell-dim" };
    const pct = (b.cacheHit / inTot) * 100;
    return { text: `${Math.round(pct)}% cache`, toneCls: toneClass(cacheTone(pct, inTot)) };
  }
  const tot = b.freshIn + b.cacheHit + b.cacheWrite + b.outTotal;
  return { text: `${fmtTok(tot)} tokens`, toneCls: "" };
}

function fmtCompactPeak(val: number, mode: ChartMode): string {
  if (mode === "cache") return `${Math.round(val)}%`;
  if (mode === "requests") return Math.round(val).toLocaleString();
  if (mode === "cost") return val >= 100 ? `$${Math.round(val)}` : `$${val.toFixed(2)}`;
  return fmtTok(Math.round(val));
}

function fmtPrevBucketValue(b: SeriesBucket, mode: ChartMode): string {
  if (mode === "cost") return fmtUsd(b.costMicroUsd);
  if (mode === "requests") return b.reqCount.toLocaleString();
  if (mode === "cache") {
    const pin = b.freshIn + b.cacheHit + b.cacheWrite;
    return pin > 0 ? `${Math.round((b.cacheHit / pin) * 100)}%` : "No requests";
  }
  return fmtTok(b.freshIn + b.cacheHit + b.cacheWrite + b.outTotal);
}

/** SVG bar path rounded strictly at top-left/top-right, sitting flat on baselineY. */
function topRoundedBarPath(x: number, y: number, w: number, baseY: number, r: number): string {
  const h = Math.max(2, baseY - y);
  const topY = baseY - h;
  const rad = Math.min(r, w / 2, h);
  return (
    `M${x.toFixed(2)},${baseY.toFixed(2)} ` +
    `V${(topY + rad).toFixed(2)} ` +
    `Q${x.toFixed(2)},${topY.toFixed(2)} ${(x + rad).toFixed(2)},${topY.toFixed(2)} ` +
    `H${(x + w - rad).toFixed(2)} ` +
    `Q${(x + w).toFixed(2)},${topY.toFixed(2)} ${(x + w).toFixed(2)},${(topY + rad).toFixed(2)} ` +
    `V${baseY.toFixed(2)} Z`
  );
}

export function TrendChart({ payload }: { payload: DashboardPayload }) {
  const [hoverIdx, setHoverIdx] = useState<number>(-1);
  const [tipLeftPx, setTipLeftPx] = useState<number | null>(null);
  const plotRef = useRef<HTMLDivElement>(null);
  const tipRef = useRef<HTMLDivElement>(null);
  const kpiTrackRef = useRef<HTMLDivElement>(null);
  const kpiSlotRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const kpiMeasured = useRef(false);
  const [kpiAnim, setKpiAnim] = useState(false);
  const [kpiThumb, setKpiThumb] = useState({ x: 0, y: 0, w: 0, h: 0, ready: false });

  const { kpi, prevKpi, prevLabel, series } = payload;
  const prevSeries = payload.prevSeries ?? [];
  const canShowPrev = payload.hasPrevData || prevSeries.length > 0;
  const isWide = wideSplit.value;
  const isPhone = phoneNarrow.value;
  const isCollapsed = chartCollapsed.value;
  const mode = chartMode.value;
  const showGhost = showPrevOverlay.value && prevSeries.length > 0;
  const kpiEst = kpi.estimatedSharePct >= 50;

  const totalIn = kpi.freshIn + kpi.cacheHit + kpi.cacheWrite;
  const kpiCacheToneCls = toneClass(cacheTone(kpi.cacheHitRatePct, totalIn));

  const W = 720;
  const H = 152;
  const padT = 20;
  const padB = 2;
  const baseY = H - padB;
  const usableH = baseY - padT;
  const count = series.length;
  const isTodayHourly =
    payload.range === "today" && payload.bucketMode === "hourly" && count === 24;
  const curHour = isTodayHourly
    ? Math.max(
        0,
        Math.min(23, new Date(payload.generatedMs + payload.tzOffsetMin * 60_000).getUTCHours()),
      )
    : Math.max(0, count - 1);
  const activeCount = count === 0 ? 0 : Math.min(count, curHour + 1);
  const isBarMode = mode === "requests";

  const xAt = (i: number) => (count <= 1 ? W / 2 : ((i + 0.5) / count) * W);
  const xPctAt = (i: number) => (count <= 1 ? 50 : ((i + 0.5) / count) * 100);

  const chartData = useMemo(() => {
    const curVals = series.map((b) => valueForMode(b, mode));
    const alignedPrev =
      showGhost && prevSeries.length > 0
        ? series.map((_, i) => (i < prevSeries.length ? valueForMode(prevSeries[i], mode) : null))
        : [];
    const maxCur = curVals
      .slice(0, activeCount)
      .reduce<number>((m, v) => (v !== null ? Math.max(m, v) : m), 0);
    const maxPrev = alignedPrev.reduce<number>((m, v) => (v !== null ? Math.max(m, v) : m), 0);
    const ceil = niceCeil(Math.max(maxCur, maxPrev), mode);
    const yAt = (v: number) => (ceil > 0 ? baseY - (v / ceil) * usableH : baseY);

    let peakIdx = -1;
    let peakVal = 0;
    let activeSum = 0;
    let activeNonZero = 0;
    for (let i = 0; i < activeCount; i += 1) {
      const v = curVals[i];
      if (v !== null && v > 0) {
        activeSum += v;
        activeNonZero += 1;
        if (v > peakVal) {
          peakVal = v;
          peakIdx = i;
        }
      }
    }
    const meanVal = mode !== "cache" && activeNonZero >= 2 ? activeSum / activeNonZero : null;

    const pts: Array<PlotPoint | null> = curVals.map((v, i) =>
      v === null ? null : { x: xAt(i), y: yAt(v) },
    );
    const activePts = pts.slice(0, activeCount);
    const prevPts: Array<PlotPoint | null> = alignedPrev.map((v, i) =>
      v === null ? null : { x: xAt(i), y: yAt(v) },
    );
    const curPaths = computeMonotoneRuns(activePts, baseY);
    const prevPaths = computeMonotoneRuns(prevPts, baseY);

    return {
      curVals,
      alignedPrev,
      maxY: ceil,
      pts,
      runs: curPaths.runs,
      areas: curPaths.areas,
      singles: curPaths.singles,
      prevRuns: prevPaths.runs,
      prevSingles: prevPaths.singles,
      guideY: mode === "cache" ? yAt(90) : meanVal !== null ? yAt(meanVal) : null,
      guidePrefix: mode === "cache" ? null : meanVal !== null ? "avg" : null,
      guideValue:
        mode === "cache"
          ? "90%"
          : meanVal !== null
            ? `${fmtCompactPeak(meanVal, mode)}/${payload.bucketMode === "daily" ? "d" : "h"}`
            : null,
      peakIdx,
      peakVal,
      peakPt: peakIdx >= 0 ? pts[peakIdx] : null,
    };
  }, [series, prevSeries, showGhost, mode, count, activeCount, baseY, usableH]);

  const idxFromClientX = (clientX: number): number => {
    const el = plotRef.current;
    if (!el || count <= 1) return 0;
    const rect = el.getBoundingClientRect();
    const frac = Math.max(0, Math.min(0.9999, (clientX - rect.left) / Math.max(1, rect.width)));
    return Math.min(count - 1, Math.max(0, Math.floor(frac * count)));
  };

  const applyBucketClick = (idx: number) => {
    const b = series[idx];
    if (!b) return;
    if (selectedBucketKey.value === b.bucketKey) {
      clearBucketSelection();
      expandedLogUid.value = null;
      page.value = 1;
      void runQuery();
      return;
    }
    if (b.reqCount <= 0) return;
    const bounds = bucketBounds(payload, b);
    if (!bounds) return;

    selectedBucketKey.value = b.bucketKey;
    selectedBucketLabel.value = fmtBucketRangeLabel(b.bucketKey, payload.bucketMode);
    logStartMs.value = bounds.start;
    logEndMs.value = bounds.end;
    tab.value = "logs";
    page.value = 1;
    expandedLogUid.value = null;
    void runQuery();
  };

  const selectedIdx = useMemo(() => {
    const key = selectedBucketKey.value;
    if (!key) return -1;
    return series.findIndex((s) => s.bucketKey === key);
  }, [selectedBucketKey.value, series]);

  const selPct = selectedIdx >= 0 ? xPctAt(selectedIdx) : -1;
  const selPt = selectedIdx >= 0 && selectedIdx < activeCount ? chartData.pts[selectedIdx] : null;
  const selLabel =
    selectedIdx >= 0
      ? selectedBucketLabel.value ?? fmtBucketRangeLabel(series[selectedIdx].bucketKey, payload.bucketMode)
      : "";

  const hoverBucket = hoverIdx >= 0 ? series[hoverIdx] : undefined;
  const prevHoverBucket = hoverIdx >= 0 && hoverIdx < prevSeries.length ? prevSeries[hoverIdx] : undefined;
  const hoverPct = hoverIdx >= 0 ? xPctAt(hoverIdx) : 50;
  const isHoverFuture = isTodayHourly && hoverIdx > curHour;
  const isHoverSelectable = Boolean(
    hoverBucket && !isHoverFuture && (hoverBucket.reqCount > 0 || selectedIdx === hoverIdx),
  );
  const hoverPt = hoverIdx >= 0 && hoverIdx < activeCount ? chartData.pts[hoverIdx] : null;

  useLayoutEffect(() => {
    if (isPhone || hoverIdx < 0 || !plotRef.current || !tipRef.current) {
      setTipLeftPx(null);
      return;
    }
    const plotW = plotRef.current.clientWidth;
    const tipW = tipRef.current.offsetWidth;
    const anchorX = (hoverPct / 100) * plotW;
    const preferRight = anchorX + 12 + tipW <= plotW - 4;
    const rawLeft = preferRight ? anchorX + 12 : anchorX - tipW - 12;
    const clamped = Math.max(4, Math.min(Math.max(4, plotW - tipW - 4), rawLeft));
    setTipLeftPx(Math.round(clamped));
  }, [isPhone, hoverIdx, hoverPct, mode, showGhost]);

  const tickIdxs = useMemo(() => {
    const idxs: number[] = [];
    if (count <= 1) idxs.push(0);
    else if (payload.bucketMode === "hourly" && count === 24) {
      idxs.push(0, 6, 12, 18, 23);
    } else {
      const steps = Math.min(4, count - 1);
      for (let k = 0; k <= steps; k += 1) {
        const idx = Math.round((k / steps) * (count - 1));
        if (!idxs.includes(idx)) idxs.push(idx);
      }
    }
    return idxs;
  }, [count, payload.bucketMode]);

  const fmtTick = (v: number) => {
    if (mode === "cache") return `${Math.round(v)}%`;
    if (mode === "requests") return v === 0 ? "0" : Math.round(v).toLocaleString();
    if (mode === "cost") {
      if (v === 0) return "$0";
      if (v < 0.01) return `$${v.toFixed(4)}`;
      if (v < 1) return `$${v.toFixed(2)}`;
      return `$${Math.round(v)}`;
    }
    return v === 0 ? "0" : fmtTok(Math.round(v));
  };

  const setMode = (next: ChartMode) => {
    chartMode.value = next;
    persistPrefs({ chartMetric: next });
  };

  const showEndDot =
    isTodayHourly &&
    !isBarMode &&
    activeCount > 0 &&
    chartData.pts[curHour] !== null &&
    chartData.pts[curHour] !== undefined &&
    hoverIdx !== curHour &&
    selectedIdx !== curHour;

  const showPeakLabel =
    chartData.peakIdx >= 0 &&
    chartData.peakPt !== null &&
    hoverIdx !== chartData.peakIdx &&
    chartData.peakVal > 0 &&
    !(mode === "cache" && chartData.peakVal >= 99.5);

  const kpiItems: ReadonlyArray<{
    id: ChartMode;
    label: string;
    value: string;
    valCls?: string;
    title: string;
  }> = [
    {
      id: "cost",
      label: "Cost",
      value: fmtUsd(kpi.totalCostMicroUsd),
      title: prevLabel && prevKpi ? `${prevLabel}: ${fmtUsd(prevKpi.totalCostMicroUsd)}` : "Show cost trend",
    },
    {
      id: "tokens",
      label: "Tokens",
      value: fmtTok(kpi.tokensProcessed),
      title: prevLabel && prevKpi ? `${prevLabel}: ${fmtTok(prevKpi.tokensProcessed)}` : "Show tokens trend",
    },
    {
      id: "cache",
      label: "Cache",
      value: totalIn > 0 ? `${kpi.cacheHitRatePct.toFixed(1)}%` : "—",
      valCls: kpiCacheToneCls,
      title: prevLabel && prevKpi ? `${prevLabel}: ${prevKpi.cacheHitRatePct.toFixed(1)}%` : "Show cache trend",
    },
    {
      id: "requests",
      label: "Requests",
      value: kpi.totalRequests.toLocaleString(),
      title: prevLabel && prevKpi ? `${prevLabel}: ${prevKpi.totalRequests.toLocaleString()}` : "Show requests trend",
    },
  ];

  const activeKpiIdx = kpiItems.findIndex((item) => item.id === mode);
  const kpiKey = `${activeKpiIdx}:${isWide}:${isPhone}:${kpi.totalCostMicroUsd}:${kpi.totalRequests}`;

  const measureKpiThumb = () => {
    const track = kpiTrackRef.current;
    const el = activeKpiIdx >= 0 ? kpiSlotRefs.current[activeKpiIdx] : null;
    if (!track || !el) {
      setKpiThumb((p) => ({ ...p, ready: false }));
      return;
    }
    const tr = track.getBoundingClientRect();
    const er = el.getBoundingClientRect();
    setKpiThumb({
      x: Math.round(er.left - tr.left - track.clientLeft),
      y: Math.round(er.top - tr.top - track.clientTop),
      w: Math.round(er.width),
      h: Math.round(er.height),
      ready: true,
    });
    if (!kpiMeasured.current) {
      kpiMeasured.current = true;
      window.requestAnimationFrame(() => setKpiAnim(true));
    }
  };

  useLayoutEffect(measureKpiThumb, [kpiKey]);
  useEffect(() => {
    const track = kpiTrackRef.current;
    if (!track || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measureKpiThumb);
    ro.observe(track);
    return () => ro.disconnect();
  }, [activeKpiIdx]);

  const hoverPrimary = hoverBucket ? fmtPrimaryBucketValue(hoverBucket, mode) : null;
  const selectedBucket = selectedIdx >= 0 ? series[selectedIdx] : undefined;
  const selectedPrimary = selectedBucket ? fmtPrimaryBucketValue(selectedBucket, mode) : null;
  const peakBucket = chartData.peakIdx >= 0 ? series[chartData.peakIdx] : undefined;
  const medianCostTitle =
    kpi.meanPaidCostMicroUsd !== null
      ? `Mean $/req (paid): ${fmtUsd(kpi.meanPaidCostMicroUsd)}`
      : undefined;
  const peakPct = chartData.peakIdx >= 0 ? xPctAt(chartData.peakIdx) : 50;

  // Center-anchored avg/90% label on the dashed guide line; nudge minimally outward from 50% if blocked
  const guidePlacement = useMemo((): { left: string; cls: string } => {
    const gy = chartData.guideY;
    if (gy === null) return { left: "50%", cls: "" };
    const pts = chartData.pts.slice(0, activeCount);
    const halfW = isPhone ? 13 : 8.5;
    const minC = isPhone ? 16 : 12;
    const maxC = isPhone ? 84 : 88;
    const lastPt = curHour >= 0 ? chartData.pts[curHour] : null;
    const lastPct = curHour >= 0 ? xPctAt(curHour) : -100;

    const collisionCost = (c: number): number => {
      const lo = c - halfW;
      const hi = c + halfW;
      let cost = 0;
      for (let i = 0; i < pts.length; i += 1) {
        const pt = pts[i];
        if (!pt) continue;
        const xp = xPctAt(i);
        if (xp >= lo && xp <= hi) {
          const dy = Math.abs(pt.y - gy);
          if (dy <= 20) cost += 25 - dy;
        }
        if (i > 0 && pts[i - 1]) {
          const prevPt = pts[i - 1]!;
          const prevX = xPctAt(i - 1);
          if (
            ((prevX >= lo && prevX <= hi) || (xp >= lo && xp <= hi) || (prevX < lo && xp > hi)) &&
            Math.min(prevPt.y, pt.y) - 18 <= gy &&
            Math.max(prevPt.y, pt.y) + 18 >= gy
          ) {
            cost += 18;
          }
        }
      }
      if (chartData.peakPt && peakPct >= lo - 4 && peakPct <= hi + 4 && Math.abs(chartData.peakPt.y - gy) <= 28) {
        cost += 40;
      }
      if (showEndDot && lastPt && lastPct >= lo - 3 && lastPct <= hi + 3 && Math.abs(lastPt.y - gy) <= 24) {
        cost += 60;
      }
      return cost;
    };

    let bestC = 50;
    let bestCost = Number.POSITIVE_INFINITY;
    for (let offset = 0; offset <= 40; offset += 2) {
      const tries = offset === 0 ? [50] : [50 - offset, 50 + offset];
      for (const c of tries) {
        if (c < minC || c > maxC) continue;
        const cost = collisionCost(c);
        if (cost === 0) return { left: `${c}%`, cls: "" };
        if (cost < bestCost) {
          bestCost = cost;
          bestC = c;
        }
      }
    }
    return { left: `${bestC}%`, cls: "" };
  }, [chartData.guideY, chartData.pts, chartData.peakPt, activeCount, count, peakPct, curHour, showEndDot, isPhone]);

  return (
    <section
      data-metric={mode}
      class={`ap-card ap-hero-card${loading.value ? " ap-is-refetching" : ""}${syncRefreshing.value ? " is-syncing" : ""}`}
    >
      <div ref={kpiTrackRef} class="ap-kpi-four" role="tablist" aria-label="Metrics">
        <span
          class="ap-kpi-thumb"
          aria-hidden="true"
          style={{
            display: kpiThumb.ready ? undefined : "none",
            width: `${kpiThumb.w}px`,
            height: `${kpiThumb.h}px`,
            transform: `translate(${kpiThumb.x}px, ${kpiThumb.y}px)`,
            transition: kpiAnim ? undefined : "none",
          }}
        />
        {kpiItems.map((item, idx) => {
          const active = mode === item.id;
          return (
            <button
              key={item.id}
              ref={(n) => {
                kpiSlotRefs.current[idx] = n;
              }}
              type="button"
              role="tab"
              aria-selected={active}
              data-metric={item.id}
              class={`ap-kpi-tile${active ? " is-active" : ""}`}
              title={item.title}
              onClick={() => setMode(item.id)}
            >
              <span class="ap-kpi-label">{item.label}</span>
              <span class={`ap-kpi-val ap-num${item.valCls ?? ""}`}>{item.value}</span>
            </button>
          );
        })}
      </div>

      <div class={`ap-chart-sec${isCollapsed ? " is-collapsed" : ""}`}>
        <div class="ap-chart-bar">
          <div class="ap-chart-bar-left">
            <button
              type="button"
              class="ap-chart-title-btn"
              aria-expanded={!isCollapsed}
              title={isCollapsed ? "Expand chart" : "Collapse chart"}
              onClick={() => {
                const next = !chartCollapsed.value;
                chartCollapsed.value = next;
                setHoverIdx(-1);
                persistPrefs({ chartCollapsed: next });
              }}
            >
              <UiIcon kind="chevron" size={13} class={`ap-chart-chev${isCollapsed ? "" : " is-open"}`} />
              <span class="ap-chart-title">
                {CHART_METRIC_TITLES[mode]} · {payload.bucketMode === "hourly" ? "Hourly" : "Daily"}
              </span>
            </button>

            {selectedIdx >= 0 && selLabel && (
              <button
                type="button"
                class="ap-chart-sel-pill ap-num"
                title="Clear time filter"
                onClick={() => {
                  clearBucketSelection();
                  expandedLogUid.value = null;
                  page.value = 1;
                  void runQuery();
                }}
              >
                <span>{selLabel}</span>
                <UiIcon kind="close" size={9} />
              </button>
            )}
          </div>

          {!isCollapsed && canShowPrev && (
            <div class="ap-chart-bar-right">
              <button
                type="button"
                class={`ap-ghost-toggle${showPrevOverlay.value ? " is-on" : ""}`}
                aria-pressed={showPrevOverlay.value}
                title={`Overlay ${prevLabel ?? "prior period"}`}
                onClick={() => {
                  const next = !showPrevOverlay.value;
                  showPrevOverlay.value = next;
                  persistPrefs({ showPrevOverlay: next });
                  if (next && prevSeries.length === 0) {
                    void runQuery();
                  }
                }}
              >
                <span class="ap-dash-swatch" aria-hidden="true" />
                <span>{prevLabel ?? "Prior"}</span>
              </button>
            </div>
          )}
        </div>

        {/* Narrow panes (<520px): constant-height readout slot prevents vertical jump */}
        {!isCollapsed && isPhone && (
          <div class="ap-chart-readout ap-num" role="status" aria-live="polite">
            {hoverBucket && hoverPrimary ? (
              <>
                <span class="ap-readout-range">
                  {fmtBucketRangeLabel(hoverBucket.bucketKey, payload.bucketMode)}
                </span>
                {isHoverFuture ? (
                  <span class="ap-readout-sub">Upcoming</span>
                ) : (
                  <>
                    <span class={`ap-readout-val${hoverPrimary.toneCls}`}>{hoverPrimary.text}</span>
                    {hoverBucket.reqCount > 0 && mode !== "requests" && (
                      <span class="ap-readout-sub">
                        {mode === "cost"
                          ? `${hoverBucket.reqCount} req`
                          : `${hoverBucket.reqCount} req · ${fmtUsd(hoverBucket.costMicroUsd)}`}
                      </span>
                    )}
                  </>
                )}
              </>
            ) : selectedBucket && selectedPrimary ? (
              <>
                <span class="ap-readout-tag">Selected</span>
                <span class="ap-readout-range">{selLabel}</span>
                <span class={`ap-readout-val${selectedPrimary.toneCls}`}>{selectedPrimary.text}</span>
              </>
            ) : peakBucket && chartData.peakVal > 0 ? (
              <>
                <span class="ap-readout-tag">Peak</span>
                <span class="ap-readout-range">
                  {fmtBucketRangeLabel(peakBucket.bucketKey, payload.bucketMode)}
                </span>
                <span class="ap-readout-val">
                  {fmtCompactPeak(chartData.peakVal, mode)}
                </span>
                {mode !== "requests" && peakBucket.reqCount > 0 && (
                  <span class="ap-readout-sub">{peakBucket.reqCount} req</span>
                )}
              </>
            ) : (
              <span class="ap-readout-sub">No activity in window</span>
            )}
          </div>
        )}

        <Collapse open={!isCollapsed}>
          <div class="ap-chart-frame">
            <div class="ap-chart-y">
              <span>{fmtTick(chartData.maxY)}</span>
              <span>{fmtTick(chartData.maxY / 2)}</span>
              <span>{mode === "cache" ? "0%" : "0"}</span>
            </div>
            <div class="ap-chart-main">
              <div
                ref={plotRef}
                class={`ap-chart-plot${isHoverSelectable ? " is-clickable" : ""}`}
                onPointerMove={(e) => {
                  setHoverIdx(idxFromClientX((e as unknown as PointerEvent).clientX));
                }}
                onPointerLeave={() => {
                  setHoverIdx(-1);
                }}
                onClick={(e) => {
                  if (count === 0) return;
                  applyBucketClick(idxFromClientX((e as unknown as MouseEvent).clientX));
                }}
              >
                {hoverIdx >= 0 && count > 0 && (
                  <div
                    class="ap-chart-hover-band"
                    style={{
                      left: `${(hoverIdx / count) * 100}%`,
                      width: `${100 / count}%`,
                    }}
                    aria-hidden="true"
                  />
                )}

                {!isBarMode && selectedIdx >= 0 && selPt && (
                  <div
                    class="ap-chart-drop-line"
                    style={{
                      left: `${selPct}%`,
                      top: `${(selPt.y / H) * 100}%`,
                      bottom: `${(padB / H) * 100}%`,
                    }}
                    aria-hidden="true"
                  />
                )}

                {!isBarMode && hoverIdx >= 0 && hoverIdx !== selectedIdx && !isHoverFuture && hoverPt && (
                  <div
                    class="ap-chart-drop-line is-hover"
                    style={{
                      left: `${hoverPct}%`,
                      top: `${(hoverPt.y / H) * 100}%`,
                      bottom: `${(padB / H) * 100}%`,
                    }}
                    aria-hidden="true"
                  />
                )}

                <svg
                  key={mode}
                  viewBox={`0 0 ${W} ${H}`}
                  class="ap-chart-svg ap-chart-swap"
                  preserveAspectRatio="none"
                >
                  <defs>
                    <linearGradient id={`ap-area-${mode}`} x1="0%" y1="0%" x2="0%" y2="100%">
                      <stop offset="0%" stop-color="var(--ap-metric-color)" stop-opacity="0.26" />
                      <stop offset="60%" stop-color="var(--ap-metric-color)" stop-opacity="0.06" />
                      <stop offset="100%" stop-color="var(--ap-metric-color)" stop-opacity="0" />
                    </linearGradient>
                    <linearGradient id="ap-bar-g" x1="0%" y1="0%" x2="0%" y2="100%">
                      <stop offset="0%" stop-color="var(--ap-metric-color)" stop-opacity="0.92" />
                      <stop offset="100%" stop-color="var(--ap-metric-color)" stop-opacity="0.32" />
                    </linearGradient>
                    <linearGradient id="ap-bar-hi-g" x1="0%" y1="0%" x2="0%" y2="100%">
                      <stop offset="0%" stop-color="var(--ap-metric-color)" stop-opacity="1" />
                      <stop offset="100%" stop-color="var(--ap-metric-color)" stop-opacity="0.58" />
                    </linearGradient>
                  </defs>
                  {[padT, padT + usableH * 0.5, baseY].map((y) => (
                    <line key={y} x1="0" y1={y} x2={W} y2={y} class="ap-grid-line" />
                  ))}

                  {chartData.guideY !== null && (
                    <line
                      x1="0"
                      y1={chartData.guideY}
                      x2={W}
                      y2={chartData.guideY}
                      class="ap-guide-line"
                    />
                  )}

                  {showGhost && !isBarMode &&
                    chartData.prevRuns.map((d, i) => (
                      <path key={`pr-${i}`} d={d} class="ap-ghost-line" />
                    ))}

                  {isBarMode ? (
                    series.map((b, i) => {
                      const val = chartData.curVals[i] ?? 0;
                      const pVal = showGhost ? (chartData.alignedPrev[i] ?? 0) : 0;
                      const slotW = W / Math.max(count, 1);
                      const barW = Math.max(6, Math.min(22, slotW * 0.56));
                      const cx = xAt(i);
                      const bx = Math.max(0, Math.min(W - barW, cx - barW / 2));
                      const isHi = hoverIdx === i || selectedIdx === i;
                      const pt = chartData.pts[i];
                      return (
                        <g key={b.bucketKey}>
                          {pVal > 0 && chartData.maxY > 0 && (
                            <path
                              d={topRoundedBarPath(
                                bx,
                                baseY - (pVal / chartData.maxY) * usableH,
                                barW,
                                baseY,
                                4,
                              )}
                              class="ap-bar-ghost"
                            />
                          )}
                          {val > 0 && pt && (
                            <path
                              d={topRoundedBarPath(bx, pt.y, barW, baseY, 4)}
                              class={`ap-bar-rect${isHi ? " is-active" : ""}`}
                              fill={isHi ? "url(#ap-bar-hi-g)" : "url(#ap-bar-g)"}
                            />
                          )}
                        </g>
                      );
                    })
                  ) : (
                    <>
                      {chartData.areas.map((d, i) => (
                        <path key={`ca-${i}`} d={d} fill={`url(#ap-area-${mode})`} />
                      ))}
                      {chartData.runs.map((d, i) => (
                        <path key={`cl-${i}`} d={d} class="ap-line-path" />
                      ))}
                    </>
                  )}
                </svg>

                {chartData.guideY !== null && chartData.guideValue && (
                  <span
                    class={`ap-guide-label ap-num${guidePlacement.cls}`}
                    style={{
                      top: `${(chartData.guideY / H) * 100}%`,
                      left: guidePlacement.left,
                    }}
                    aria-hidden="true"
                  >
                    {chartData.guidePrefix && (
                      <span class="ap-guide-prefix">{chartData.guidePrefix}</span>
                    )}
                    <span class="ap-guide-val">{chartData.guideValue}</span>
                  </span>
                )}

                {showPeakLabel && chartData.peakPt && (
                  <span
                    class={`ap-peak-label ap-num${peakPct > 84 ? " is-end" : peakPct < 14 ? " is-start" : ""}`}
                    style={{
                      left: `${peakPct}%`,
                      top: `${Math.max(0, ((chartData.peakPt.y - 4) / H) * 100)}%`,
                    }}
                    aria-hidden="true"
                  >
                    {fmtCompactPeak(chartData.peakVal, mode)}
                  </span>
                )}

                {!isBarMode &&
                  showGhost &&
                  chartData.prevSingles.map((pt, i) => (
                    <div
                      key={`ps-${i}`}
                      class="ap-chart-ghost-dot"
                      style={{ left: `${(pt.x / W) * 100}%`, top: `${(pt.y / H) * 100}%` }}
                    />
                  ))}

                {!isBarMode &&
                  chartData.singles.map((pt, i) => (
                    <div
                      key={`cs-${i}`}
                      class="ap-chart-single-dot"
                      style={{ left: `${(pt.x / W) * 100}%`, top: `${(pt.y / H) * 100}%` }}
                    />
                  ))}

                {!isBarMode && selectedIdx >= 0 && selPt && hoverIdx !== selectedIdx && (
                  <div
                    class="ap-chart-node-dot is-selected"
                    style={{ left: `${selPct}%`, top: `${(selPt.y / H) * 100}%` }}
                  />
                )}

                {showEndDot && chartData.pts[curHour] && (
                  <div
                    class="ap-chart-end-dot"
                    style={{
                      left: `${xPctAt(curHour)}%`,
                      top: `${(chartData.pts[curHour]!.y / H) * 100}%`,
                    }}
                  />
                )}

                {!isBarMode && !isHoverFuture && hoverPt && (
                  <div
                    class="ap-chart-focus-dot"
                    style={{ left: `${hoverPct}%`, top: `${(hoverPt.y / H) * 100}%` }}
                  />
                )}

                {!isPhone && hoverBucket && hoverPrimary && (
                  <div
                    ref={tipRef}
                    class="ap-chart-float-tip"
                    style={{
                      left: tipLeftPx !== null ? `${tipLeftPx}px` : undefined,
                      visibility: tipLeftPx !== null ? "visible" : "hidden",
                    }}
                  >
                    <div class="ap-float-label">
                      {fmtBucketRangeLabel(hoverBucket.bucketKey, payload.bucketMode)}
                    </div>
                    {isHoverFuture ? (
                      <div class="ap-float-sub">Upcoming</div>
                    ) : (
                      <>
                        <div class={`ap-float-primary ap-num${hoverPrimary.toneCls}`}>
                          {hoverPrimary.text}
                        </div>
                        {hoverBucket.reqCount > 0 && (
                          <div class="ap-float-sub ap-num">
                            {mode === "cost"
                              ? `${hoverBucket.reqCount} requests · ${fmtTok(hoverBucket.freshIn + hoverBucket.cacheHit + hoverBucket.cacheWrite + hoverBucket.outTotal)}`
                              : mode === "requests"
                                ? `${fmtUsd(hoverBucket.costMicroUsd)} · ${fmtTok(hoverBucket.freshIn + hoverBucket.cacheHit + hoverBucket.cacheWrite + hoverBucket.outTotal)}`
                                : `${hoverBucket.reqCount} requests · ${fmtUsd(hoverBucket.costMicroUsd)}`}
                          </div>
                        )}
                      </>
                    )}
                    {showGhost && prevHoverBucket && (
                      <div class="ap-float-prev ap-num">
                        {prevLabel ?? "Prior"}: {fmtPrevBucketValue(prevHoverBucket, mode)}
                      </div>
                    )}
                  </div>
                )}
              </div>

              <div class="ap-chart-x">
                {tickIdxs.map((idx) => {
                  const b = series[idx];
                  const isActive = hoverIdx === idx || selectedIdx === idx;
                  const canClick = Boolean(b && (b.reqCount > 0 || selectedIdx === idx));
                  const edgeCls = idx === 0 ? " edge-start" : idx === count - 1 ? " edge-end" : "";
                  return (
                    <button
                      key={idx}
                      type="button"
                      disabled={!canClick}
                      class={`ap-chart-tick${edgeCls}${isActive ? " is-active" : ""}`}
                      style={{ left: idx === 0 ? "0%" : idx === count - 1 ? "100%" : `${xPctAt(idx)}%` }}
                      onPointerEnter={() => setHoverIdx(idx)}
                      onPointerLeave={() => setHoverIdx(-1)}
                      onClick={() => applyBucketClick(idx)}
                    >
                      {b?.label}
                    </button>
                  );
                })}
              </div>
            </div>
          </div>
        </Collapse>
      </div>

      {/* Compact single-line Token mix strip relocated from right Models card */}
      {kpi.tokensProcessed > 0 && (() => {
        const denom = Math.max(1, kpi.tokensProcessed);
        const hitPct = (kpi.cacheHit / denom) * 100;
        const freshPct = (kpi.freshIn / denom) * 100;
        const writePct = (kpi.cacheWrite / denom) * 100;
        const outPct = (kpi.outVisible / denom) * 100;
        const thinkPct = (kpi.outThought / denom) * 100;
        return (
          <div class="ap-hero-mix ap-num">
            <div class="ap-comp-bar ap-hero-mix-bar" aria-hidden="true">
              {hitPct > 0 && <span class="ap-comp-seg is-hit" style={{ width: `${hitPct}%` }} />}
              {freshPct > 0 && <span class="ap-comp-seg is-fresh" style={{ width: `${freshPct}%` }} />}
              {writePct > 0 && <span class="ap-comp-seg is-write" style={{ width: `${writePct}%` }} />}
              {outPct > 0 && <span class="ap-comp-seg is-out" style={{ width: `${outPct}%` }} />}
              {thinkPct > 0 && <span class="ap-comp-seg is-think" style={{ width: `${thinkPct}%` }} />}
            </div>
            <div class="ap-hero-mix-legend">
              <span class="ap-legend-item"><i class="ap-dot is-hit" />{fmtTok(kpi.cacheHit)} hit</span>
              <span class="ap-legend-item"><i class="ap-dot is-fresh" />{fmtTok(kpi.freshIn)} fresh</span>
              {kpi.cacheWrite > 0 && (
                <span class="ap-legend-item"><i class="ap-dot is-write" />{fmtTok(kpi.cacheWrite)} write</span>
              )}
              <span class="ap-legend-item"><i class="ap-dot is-out" />{fmtTok(kpi.outVisible)} out</span>
              {kpi.outThought > 0 && (
                <span class="ap-legend-item"><i class="ap-dot is-think" />{fmtTok(kpi.outThought)} think</span>
              )}
            </div>
          </div>
        );
      })()}

      <div class="ap-hero-foot ap-num">
        <span>
          <em>Speed</em> <b>{fmtSpeed(kpi.medianTpsX10, kpiEst)}</b>
        </span>
        <span class="ap-foot-sep" aria-hidden="true">·</span>
        <span>
          <em>First token</em> <b>{fmtTtft(kpi.medianTtftMs, kpiEst)}</b>
        </span>
        {kpi.p90TtftMs !== null && (
          <>
            <span class="ap-foot-sep" aria-hidden="true">·</span>
            <span>
              <em>P90</em> <b>{fmtTtft(kpi.p90TtftMs, kpiEst)}</b>
            </span>
          </>
        )}
        <span class="ap-foot-sep" aria-hidden="true">·</span>
        <span title={medianCostTitle}>
          <em>Median</em>{" "}
          <b>
            {kpi.medianCostMicroUsd !== null
              ? fmtUsd(kpi.medianCostMicroUsd)
              : kpi.paidRequests === 0 && kpi.totalRequests > 0
                ? "Free"
                : "—"}
          </b>
        </span>
        {kpi.unpricedRequests > 0 && (
          <>
            <span class="ap-foot-sep" aria-hidden="true">·</span>
            <span class="ap-tone-warn">{kpi.unpricedRequests} unpriced</span>
          </>
        )}
      </div>
    </section>
  );
}
