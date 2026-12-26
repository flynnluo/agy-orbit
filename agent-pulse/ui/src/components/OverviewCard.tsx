import { SegmentedTabs } from "../kit";
import { useMemo, useState } from "preact/hooks";
import { fmtSpeed, fmtTok, fmtTtft, fmtUsd } from "../format";
import { UiIcon } from "../icons";
import {
  chartCollapsed,
  chartMetric,
  compactLayout,
  expandedLogUid,
  loading,
  logEndMs,
  logStartMs,
  page,
  persistPrefs,
  runQuery,
  selectedBucketKey,
  subagentFilter,
  tab,
} from "../state";
import type { DashboardPayload, SubagentFilter } from "../types";

const SUB_OPTIONS: ReadonlyArray<{ value: SubagentFilter; label: string }> = [
  { value: "all", label: "All" },
  { value: "main", label: "Main" },
  { value: "subagent", label: "Sub" },
];

function niceCeil(val: number, isCost = false): number {
  if (val <= 0) return isCost ? 1 : 1000;
  const pow = Math.pow(10, Math.floor(Math.log10(val)));
  const frac = val / pow;
  const step = frac <= 1 ? 1 : frac <= 2 ? 2 : frac <= 4 ? 4 : frac <= 5 ? 5 : frac <= 8 ? 8 : 10;
  return step * pow;
}

function buildMonotonePath(
  pts: Array<{ x: number; y: number }>,
  baselineY: number,
): { line: string; area: string } {
  const n = pts.length;
  if (n === 0) return { line: "", area: "" };
  if (n === 1) {
    return { line: `M${pts[0].x.toFixed(2)},${pts[0].y.toFixed(2)}`, area: "" };
  }
  const dx: number[] = [];
  const dy: number[] = [];
  const m: number[] = [];
  for (let i = 0; i < n - 1; i += 1) {
    dx.push(pts[i + 1].x - pts[i].x || 1);
    dy.push(pts[i + 1].y - pts[i].y);
    m.push(dy[i] / dx[i]);
  }
  const tang: number[] = new Array(n).fill(0);
  tang[0] = m[0];
  tang[n - 1] = m[n - 2];
  for (let i = 1; i < n - 1; i += 1) {
    tang[i] = m[i - 1] * m[i] <= 0 ? 0 : (m[i - 1] + m[i]) / 2;
  }
  for (let i = 0; i < n - 1; i += 1) {
    if (m[i] === 0) {
      tang[i] = 0;
      tang[i + 1] = 0;
    } else {
      const a = tang[i] / m[i];
      const b = tang[i + 1] / m[i];
      const sum = a * a + b * b;
      if (sum > 9) {
        const t = 3 / Math.sqrt(sum);
        tang[i] = t * a * m[i];
        tang[i + 1] = t * b * m[i];
      }
    }
  }
  const clampY = (y: number) => Math.max(0, Math.min(baselineY, y));
  let line = `M${pts[0].x.toFixed(2)},${pts[0].y.toFixed(2)}`;
  for (let i = 0; i < n - 1; i += 1) {
    const hStep = dx[i] / 3;
    const c1x = pts[i].x + hStep;
    const c1y = clampY(pts[i].y + tang[i] * hStep);
    const c2x = pts[i + 1].x - hStep;
    const c2y = clampY(pts[i + 1].y - tang[i + 1] * hStep);
    line += ` C${c1x.toFixed(2)},${c1y.toFixed(2)} ${c2x.toFixed(2)},${c2y.toFixed(2)} ${pts[i + 1].x.toFixed(2)},${pts[i + 1].y.toFixed(2)}`;
  }
  const first = pts[0];
  const last = pts[n - 1];
  const area = `${line} L${last.x.toFixed(2)},${baselineY.toFixed(2)} L${first.x.toFixed(2)},${baselineY.toFixed(2)} Z`;
  return { line, area };
}

export function OverviewCard({ payload }: { payload: DashboardPayload }) {
  const [hoverIdx, setHoverIdx] = useState<number>(-1);
  const { kpi, series } = payload;
  const totalIn = kpi.freshIn + kpi.cacheHit + kpi.cacheWrite;
  const kpiEst = useMemo(() => {
    const totalReqForWeight = payload.providers.reduce((s, p) => s + p.reqCount, 0);
    const weightedEstPct =
      totalReqForWeight > 0
        ? payload.providers.reduce((s, p) => s + p.estimatedSharePct * p.reqCount, 0) / totalReqForWeight
        : 0;
    return weightedEstPct >= 50;
  }, [payload.providers]);

  const isCollapsed = chartCollapsed.value;
  const isCost = chartMetric.value === "cost";
  const W = 1000;
  const H = 76;
  const padT = 6;
  const padB = 2;
  const baseY = H - padB;
  const usableH = baseY - padT;
  const count = series.length;

  const { values, maxY, pts, line, area } = useMemo(() => {
    const vals = series.map((b) =>
      isCost ? b.costMicroUsd / 1_000_000 : b.freshIn + b.cacheHit + b.cacheWrite + b.outTotal,
    );
    const maxRaw = vals.reduce((m, v) => Math.max(m, v), 0);
    const ceil = niceCeil(maxRaw, isCost);
    const points = series.map((_, i) => ({
      x: count <= 1 ? W / 2 : (i / (count - 1)) * W,
      y: ceil > 0 ? baseY - (vals[i] / ceil) * usableH : baseY,
    }));
    const paths = buildMonotonePath(points, baseY);
    return { values: vals, maxY: ceil, pts: points, line: paths.line, area: paths.area };
  }, [series, isCost, count, baseY, usableH]);

  const idxFromEvent = (ev: MouseEvent): number => {
    if (count <= 1) return 0;
    const rect = (ev.currentTarget as HTMLElement).getBoundingClientRect();
    const frac = Math.max(0, Math.min(1, (ev.clientX - rect.left) / Math.max(1, rect.width)));
    return Math.round(frac * (count - 1));
  };

  const handleClick = (ev: MouseEvent) => {
    const idx = idxFromEvent(ev);
    const b = series[idx];
    if (!b) return;
    const total = b.freshIn + b.cacheHit + b.cacheWrite + b.outTotal;
    if (selectedBucketKey.value === b.bucketKey) {
      selectedBucketKey.value = null;
      logStartMs.value = null;
      logEndMs.value = null;
    } else if (total > 0) {
      const tzMs = payload.tzOffsetMin * 60_000;
      if (payload.bucketMode === "hourly" && payload.endMs - payload.startMs <= 90_000_000) {
        const hour = Number.parseInt(b.bucketKey, 10);
        const s = payload.startMs + hour * 3_600_000;
        selectedBucketKey.value = b.bucketKey;
        logStartMs.value = s;
        logEndMs.value = s + 3_600_000 - 1;
      } else if (payload.bucketMode === "daily") {
        const [yy, mm, dd] = b.bucketKey.split("-").map(Number);
        const s = Date.UTC(yy, mm - 1, dd) - tzMs;
        selectedBucketKey.value = b.bucketKey;
        logStartMs.value = s;
        logEndMs.value = s + 86_400_000 - 1;
      } else {
        return;
      }
      tab.value = "logs";
      page.value = 1;
    } else {
      return;
    }
    expandedLogUid.value = null;
    void runQuery();
  };

  const hoverBucket = hoverIdx >= 0 ? series[hoverIdx] : undefined;
  const hoverPct = hoverIdx >= 0 ? (count <= 1 ? 50 : (hoverIdx / (count - 1)) * 100) : 50;
  const padTip = compactLayout.value ? 18 : 11;
  const clampedTipPct = Math.max(padTip, Math.min(100 - padTip, hoverPct));
  const hoverTokTotal = hoverBucket
    ? hoverBucket.freshIn + hoverBucket.cacheHit + hoverBucket.cacheWrite + hoverBucket.outTotal
    : 0;
  const hoverIn = hoverBucket
    ? hoverBucket.freshIn + hoverBucket.cacheHit + hoverBucket.cacheWrite
    : 0;
  const hoverHr = hoverIn > 0 && hoverBucket ? Math.round((hoverBucket.cacheHit / hoverIn) * 100) : null;
  const pricedReqs = Math.max(0, kpi.totalRequests - kpi.unpricedRequests);
  const avgMicro = pricedReqs > 0 ? Math.round(kpi.totalCostMicroUsd / pricedReqs) : 0;
  const costSub =
    kpi.unpricedRequests > 0
      ? `${kpi.unpricedRequests} unpriced · ${pricedReqs > 0 ? `Avg ${fmtUsd(avgMicro)}/req` : "No priced reqs"}`
      : kpi.totalRequests > 0
        ? `Avg ${fmtUsd(avgMicro)}/req`
        : "No requests";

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

  const fmtTick = (v: number) =>
    isCost
      ? v === 0
        ? "$0"
        : v < 0.01
          ? `$${v.toFixed(4)}`
          : v < 1
            ? `$${v.toFixed(2)}`
            : `$${Math.round(v)}`
      : v === 0
        ? "0"
        : fmtTok(Math.round(v));

  return (
    <section class={`orbit-card ap-overview${loading.value ? " ap-is-refetching" : ""}`}>
      <div class="ap-kpi-grid">
        <div class="ap-kpi-cell">
          <div class="ap-kpi-label">Total Cost</div>
          <div class="ap-kpi-val">{fmtUsd(kpi.totalCostMicroUsd)}</div>
          <div class="ap-kpi-sub">{costSub}</div>
        </div>
        <div class="ap-kpi-cell">
          <div class="ap-kpi-label">Total Requests</div>
          <div class="ap-kpi-val">{kpi.totalRequests.toLocaleString()}</div>
          <div class="ap-kpi-sub">
            Med {fmtSpeed(kpi.medianTpsX10, kpiEst)} · TTFT {fmtTtft(kpi.medianTtftMs, kpiEst)}
          </div>
        </div>
        <div class="ap-kpi-cell">
          <div class="ap-kpi-label">Tokens Processed</div>
          <div class="ap-kpi-val">{fmtTok(kpi.tokensProcessed)}</div>
          <div
            class="ap-kpi-sub"
            title={`Fresh ${kpi.freshIn.toLocaleString()} · Hit ${kpi.cacheHit.toLocaleString()}${kpi.cacheWrite > 0 ? ` · Write ${kpi.cacheWrite.toLocaleString()}` : ""} · Vis ${kpi.outVisible.toLocaleString()} · Think ${kpi.outThought.toLocaleString()}`}
          >
            In {fmtTok(totalIn)} · Out {fmtTok(kpi.outTotal)}
          </div>
        </div>
        <div class="ap-kpi-cell">
          <div class="ap-kpi-label">Cache Hit Rate</div>
          <div class="ap-kpi-val">{kpi.cacheHitRatePct.toFixed(1)}%</div>
          <div class="ap-kpi-sub">
            Hit {fmtTok(kpi.cacheHit)} · Fresh {fmtTok(kpi.freshIn)}
            {kpi.cacheWrite > 0 ? ` · Wr ${fmtTok(kpi.cacheWrite)}` : ""}
          </div>
        </div>
      </div>

      <div class={`ap-chart-sec${isCollapsed ? " is-collapsed" : ""}`}>
        <div class="ap-chart-head">
          <div class="orbit-row ap-chart-head-left">
            <button
              type="button"
              class="ap-chart-toggle"
              aria-expanded={!isCollapsed}
              title={isCollapsed ? "Expand trend chart" : "Collapse trend chart"}
              onClick={() => {
                const next = !chartCollapsed.value;
                chartCollapsed.value = next;
                setHoverIdx(-1);
                persistPrefs({ chartCollapsed: next });
              }}
            >
              <UiIcon kind="chevron" size={12} class={`ap-chart-chev${isCollapsed ? "" : " is-open"}`} />
              <span class="ap-chart-title">
                {isCost ? "Cost" : "Tokens"} · {payload.bucketMode}
              </span>
            </button>
          </div>
          <div class="ap-chart-controls">
            {!isCollapsed && (
              <SegmentedTabs
                ariaLabel="Chart metric"
                value={chartMetric.value}
                onChange={(val) => {
                  chartMetric.value = val;
                  persistPrefs({ chartMetric: val });
                }}
                options={[
                  { value: "tokens", label: "Tokens" },
                  { value: "cost", label: "Cost" },
                ]}
              />
            )}
            <SegmentedTabs<SubagentFilter>
              ariaLabel="Subagent filter"
              value={subagentFilter.value}
              onChange={(next) => {
                subagentFilter.value = next;
                expandedLogUid.value = null;
                page.value = 1;
                void runQuery({ savePrefs: { subagentFilter: next } });
              }}
              options={SUB_OPTIONS}
            />
          </div>
        </div>

        {!isCollapsed && (
          <div class="ap-chart-frame">
          <div class="ap-chart-y">
            <span>{fmtTick(maxY)}</span>
            <span>{fmtTick(maxY / 2)}</span>
            <span>0</span>
          </div>
          <div class="ap-chart-main">
            <div
              class="ap-chart-plot"
              onMouseMove={(e) => setHoverIdx(idxFromEvent(e as unknown as MouseEvent))}
              onMouseLeave={() => setHoverIdx(-1)}
              onClick={(e) => handleClick(e as unknown as MouseEvent)}
            >
              <svg viewBox={`0 0 ${W} ${H}`} class="ap-chart-svg" preserveAspectRatio="none">
                {[padT, padT + usableH * 0.5, baseY].map((y) => (
                  <line key={y} x1="0" y1={y} x2={W} y2={y} class="ap-grid-line" />
                ))}
                {area && <path d={area} fill="url(#ap-area-g)" />}
                {line && <path d={line} class="ap-line-path" />}
              </svg>
              <div
                class={`ap-chart-crosshair${hoverIdx >= 0 ? " is-visible" : ""}`}
                style={{ left: `${hoverPct}%` }}
              />
              {hoverBucket && (
                <div
                  class="ap-chart-float-tip"
                  style={{ left: `${clampedTipPct}%` }}
                >
                  <div class="ap-float-label">{hoverBucket.label}</div>
                  <div class="ap-float-primary">
                    {isCost ? fmtUsd(hoverBucket.costMicroUsd) : `${fmtTok(hoverTokTotal)} tok`}
                  </div>
                  <div class="ap-float-sub">
                    {hoverBucket.reqCount} reqs · {isCost ? fmtTok(hoverTokTotal) : fmtUsd(hoverBucket.costMicroUsd)}
                    {hoverHr !== null ? ` · HR ${hoverHr}%` : ""}
                  </div>
                </div>
              )}
              {series.map((b, i) => {
                const xPct = count <= 1 ? 50 : (i / (count - 1)) * 100;
                const yPct = (pts[i].y / H) * 100;
                const active = hoverIdx === i || selectedBucketKey.value === b.bucketKey;
                const hidden = !active && (values[i] === 0 || (maxY > 0 && values[i] / maxY < 0.015));
                if (hidden) return null;
                return (
                  <div
                    key={b.bucketKey}
                    class={`ap-chart-dot${active ? " is-active" : ""}`}
                    style={{ left: `${xPct}%`, top: `${yPct}%` }}
                  />
                );
              })}
            </div>
            <div class="ap-chart-x">
              {tickIdxs.map((idx) => {
                const xPct = count <= 1 ? 50 : (idx / (count - 1)) * 100;
                const edge = idx === 0 ? "edge-start" : idx === count - 1 ? "edge-end" : "";
                return (
                  <span key={idx} class={edge} style={{ left: `${xPct}%` }}>
                    {series[idx]?.label}
                  </span>
                );
              })}
            </div>
          </div>
        </div>
        )}
      </div>
    </section>
  );
}
