import { SegmentedTabs } from "../kit";
import { useEffect, useId, useMemo, useRef, useState } from "preact/hooks";
import { balanceLevel, ccuChartBounds, ccuScaleMax, fmtEta, runwayLevel } from "../format";
import { ChevronIcon, GaugeBar } from "../icons";
import { drawerTabSig, overviewSig, settingsSectionSig } from "../state";
import type { CcuSample } from "../types";

type TrendRange = "24h" | "7d" | "all";

const RANGE_OPTIONS: ReadonlyArray<{ value: TrendRange; label: string }> = [
  { value: "24h", label: "24h" },
  { value: "7d", label: "7d" },
  { value: "all", label: "All" },
];

const RANGE_MS: Record<Exclude<TrendRange, "all">, number> = {
  "24h": 24 * 3_600_000,
  "7d": 7 * 24 * 3_600_000,
};

function filterHistoryByRange(history: CcuSample[], range: TrendRange): CcuSample[] {
  if (range === "all" || history.length <= 2) return history;
  const lastTs = history[history.length - 1].timestamp;
  const cutoff = lastTs - RANGE_MS[range];
  const filtered = history.filter((s) => s.timestamp >= cutoff);
  if (filtered.length >= 2) return filtered;
  return history.slice(-Math.min(history.length, 2));
}

function formatSplitDecimal(val: number): { intPart: string; fracPart: string } {
  const fixed = val.toFixed(2);
  const dot = fixed.indexOf(".");
  return dot >= 0
    ? { intPart: fixed.slice(0, dot), fracPart: fixed.slice(dot) }
    : { intPart: fixed, fracPart: "" };
}

function CcuChart({
  history,
  range,
}: {
  history: CcuSample[];
  range: TrendRange;
}) {
  const rawId = useId().replace(/[^a-zA-Z0-9_-]/g, "");
  const clipId = `csPlotClip-${rawId}`;
  const gradId = `csAreaGrad-${rawId}`;
  const wrapRef = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 344, h: 150 });
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  useEffect(() => {
    setHoverIdx(null);
  }, [range]);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver((entries) => {
      const r = entries[0]?.contentRect;
      if (r && r.width > 100) setSize({ w: Math.round(r.width), h: 150 });
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  if (history.length < 2) {
    return <div class="empty-card">Collecting CCU samples…</div>;
  }

  const padL = 42;
  const padR = 10;
  const padT = 12;
  const padB = 22;
  const plotW = Math.max(1, size.w - padL - padR);
  const plotH = Math.max(1, size.h - padT - padB);
  const bottomY = padT + plotH;

  let rawMin = Infinity;
  let rawMax = -Infinity;
  for (const s of history) {
    if (s.balance < rawMin) rawMin = s.balance;
    if (s.balance > rawMax) rawMax = s.balance;
  }
  const rawSpan = rawMax - rawMin;
  const isFlat = rawSpan < 0.005;

  const b = ccuChartBounds(history);
  const lastSample = history[history.length - 1];
  if (isFlat) {
    const v = lastSample.balance;
    const pad = v >= 100 ? 0.5 : 0.2;
    b.minBal = Math.max(0, v - pad);
    b.maxBal = v === 0 ? 1 : v + pad;
  } else {
    // Give generous vertical breathing room so flat tails float cleanly instead of hugging the bottom axis.
    const pad = Math.max(0.45, rawSpan * 0.26);
    b.minBal = Math.max(0, rawMin - pad);
    b.maxBal = rawMax + pad;
  }
  const spanTs = Math.max(1, b.maxTs - b.minTs);
  const spanBal = Math.max(0.01, b.maxBal - b.minBal);
  const xOf = (ts: number) => padL + ((ts - b.minTs) / spanTs) * plotW;
  const yOf = (bal: number) => padT + (1 - (bal - b.minBal) / spanBal) * plotH;

  const linePts = history.map((s) => `${xOf(s.timestamp).toFixed(1)},${yOf(s.balance).toFixed(1)}`);
  const firstX = xOf(history[0].timestamp).toFixed(1);
  const lastX = xOf(lastSample.timestamp).toFixed(1);
  const lastY = yOf(lastSample.balance).toFixed(1);
  const areaD = `M ${firstX},${bottomY.toFixed(1)} L ${linePts.join(" L ")} L ${lastX},${bottomY.toFixed(1)} Z`;

  const midBal = (b.maxBal + b.minBal) / 2;
  const yTicks = [
    { val: b.maxBal, y: padT + 4 },
    { val: midBal, y: padT + plotH / 2 + 3.5 },
    { val: b.minBal, y: bottomY - 1 },
  ];
  const barMaxH = plotH * 0.26;
  const barW = Math.max(2, Math.min(9, (plotW / history.length) * 0.58));

  const crossDay = new Date(b.minTs).toDateString() !== new Date(b.maxTs).toDateString();
  const fmtTs = (ts: number) => {
    const d = new Date(ts);
    const hm = `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
    return crossDay ? `${d.getMonth() + 1}/${d.getDate()} ${hm}` : hm;
  };
  const hovered = hoverIdx !== null ? history[hoverIdx] : null;
  let tickDec = isFlat ? 1 : 0;
  if (!isFlat) {
    for (const d of [0, 1, 2]) {
      const a = b.maxBal.toFixed(d);
      const m = midBal.toFixed(d);
      const l = b.minBal.toFixed(d);
      if (a !== m && m !== l && a !== l) {
        tickDec = d;
        break;
      }
      tickDec = 2;
    }
  }
  const fmtY = (v: number) => v.toFixed(tickDec);
  const areaOpacity = isFlat ? "0.10" : "0.18";

  return (
    <div ref={wrapRef} class="chart-wrap">
      <div class="chart-readout">
        {hovered ? (
          <>
            <span class="chart-ro-time">{fmtTs(hovered.timestamp)}</span>
            <span class="chart-ro-val">
              <b>{hovered.balance.toFixed(2)} CCU</b>
              <span class="chart-ro-sep">·</span>
              <span>{hovered.rateHourly.toFixed(2)}/h</span>
            </span>
          </>
        ) : (
          <>
            <span class="chart-ro-muted">{history.length} samples</span>
            <span class="chart-ro-muted">
              Range {rawMin.toFixed(2)} – {rawMax.toFixed(2)}
            </span>
          </>
        )}
      </div>

      <svg
        class="chart-svg"
        width="100%"
        height={size.h}
        viewBox={`0 0 ${size.w} ${size.h}`}
        onMouseMove={(e) => {
          const rect = (e.currentTarget as SVGSVGElement).getBoundingClientRect();
          const scale = size.w / Math.max(1, rect.width);
          const relX = (e.clientX - rect.left) * scale - padL;
          const t = Math.max(0, Math.min(1, relX / plotW));
          const targetTs = b.minTs + t * spanTs;
          let best = 0;
          let bestDist = Infinity;
          for (let i = 0; i < history.length; i++) {
            const d = Math.abs(history[i].timestamp - targetTs);
            if (d < bestDist) {
              bestDist = d;
              best = i;
            }
          }
          setHoverIdx(best);
        }}
        onMouseLeave={() => setHoverIdx(null)}
      >
        <defs>
          <clipPath id={clipId}>
            <rect x={padL} y={padT} width={plotW} height={plotH} />
          </clipPath>
          <linearGradient id={gradId} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stop-color="var(--cs-accent)" stop-opacity={areaOpacity} />
            <stop offset="100%" stop-color="var(--cs-accent)" stop-opacity="0" />
          </linearGradient>
        </defs>

        {yTicks.map((tk, i) => (
          <g key={i}>
            <line
              x1={padL}
              y1={i === 0 ? padT : i === 1 ? padT + plotH / 2 : bottomY}
              x2={size.w - padR}
              y2={i === 0 ? padT : i === 1 ? padT + plotH / 2 : bottomY}
              stroke="var(--border-secondary)"
              stroke-opacity={i === 2 ? "0.9" : "0.55"}
              stroke-dasharray={i === 2 ? undefined : "2 3"}
            />
            <text class="y-tick" x={padL - 7} y={tk.y} font-size="10.5" fill="var(--cs-text-subtle)" text-anchor="end">
              {fmtY(tk.val)}
            </text>
          </g>
        ))}

        <g clip-path={`url(#${clipId})`}>
          {history.map((s, idx) => {
            const bh = b.maxRate > 0 ? Math.max(0, (s.rateHourly / b.maxRate) * barMaxH) : 0;
            if (bh < 0.5) return null;
            return (
              <rect
                key={idx}
                class="rate-bar"
                x={xOf(s.timestamp) - barW / 2}
                y={bottomY - bh}
                width={barW}
                height={bh}
                rx="1"
                fill="var(--text-info)"
                opacity="0.32"
              />
            );
          })}
          <path class="ccu-area" d={areaD} fill={`url(#${gradId})`} />
          <polyline
            points={linePts.join(" ")}
            fill="none"
            stroke="var(--cs-accent)"
            stroke-width="1.85"
            stroke-linejoin="round"
            stroke-linecap="round"
          />
        </g>

        <circle cx={lastX} cy={lastY} r="5.5" fill="var(--cs-accent)" opacity="0.2" />
        <circle cx={lastX} cy={lastY} r="2.7" fill="var(--cs-accent)" />

        {hovered && (
          <g>
            <line
              x1={xOf(hovered.timestamp)}
              y1={padT}
              x2={xOf(hovered.timestamp)}
              y2={bottomY}
              stroke="var(--border-primary)"
              stroke-dasharray="2 3"
            />
            <circle
              cx={xOf(hovered.timestamp)}
              cy={yOf(hovered.balance)}
              r="3.5"
              fill="var(--cs-accent)"
              stroke="var(--bg-primary)"
              stroke-width="1.6"
            />
          </g>
        )}

        <text x={padL} y={size.h - 4} font-size="10.5" fill="var(--cs-text-subtle)">{fmtTs(b.minTs)}</text>
        <text x={size.w - padR} y={size.h - 4} font-size="10.5" fill="var(--cs-text-subtle)" text-anchor="end">{fmtTs(b.maxTs)}</text>
      </svg>

      <div class="chart-legend">
        <span class="lg-item"><span class="lg-line" />Balance</span>
        <span class="lg-item"><span class="lg-bar" />Burn rate (/h)</span>
      </div>
    </div>
  );
}

export function UsagePanel() {
  const ov = overviewSig.value;
  const [range, setRange] = useState<TrendRange>("all");

  const ccuHistory = ov?.ccuHistory || [];
  const rangedHistory = useMemo(() => filterHistoryByRange(ccuHistory, range), [ccuHistory, range]);

  if (!ov) return null;

  const { usage, settings } = ov;
  const bal = usage.ok && typeof usage.balance === "number" ? usage.balance : null;
  const balLvl = balanceLevel(bal, settings);
  const runLvl = runwayLevel(usage.estimatedHours, Boolean(usage.ok));
  const scaleMax = ccuScaleMax(bal, ccuHistory, settings.lowCcuWarnThreshold);
  const warnPct = Math.max(0, Math.min(100, (settings.lowCcuWarnThreshold / scaleMax) * 100));

  const delta = rangedHistory.length >= 2
    ? rangedHistory[rangedHistory.length - 1].balance - rangedHistory[0].balance
    : null;
  const deltaTone = delta === null ? "muted" : delta > 0.01 ? "ok" : delta < -0.01 ? "warn" : "muted";
  const deltaText = delta === null ? null : `${delta > 0 ? "+" : ""}${delta.toFixed(2)} CCU`;

  const balStatusText =
    balLvl.tag === "OK"
      ? "Healthy"
      : balLvl.tag === "LOW"
        ? "Low balance"
        : balLvl.tag === "STOP"
          ? "Critical"
          : "Unavailable";

  const balSplit = bal !== null ? formatSplitDecimal(bal) : null;
  const rate = usage.ok ? usage.rateHourly || 0 : null;
  const gpus = usage.eligibleGpus || [];
  const tpus = usage.eligibleTpus || [];
  const hasHardware = gpus.length > 0 || tpus.length > 0;

  const openGuardSettings = () => {
    settingsSectionSig.value = "guard";
    drawerTabSig.value = "settings";
  };

  return (
    <div class="set-panel">
      {/* 1. UNIFIED HERO TELEMETRY CARD */}
      <div class="set-section">
        <div class={`usage-hero tone-${balLvl.tone}`}>
          <div class="usage-hero-main">
            <div class="usage-hero-top">
              <span class="usage-hero-lbl">CCU Balance</span>
              <span class={`usage-status-pill tone-${balLvl.tone}`}>
                <span class="usage-status-dot" aria-hidden="true" />
                <span>{balStatusText}</span>
              </span>
            </div>

            <div class="usage-hero-val">
              {balSplit ? (
                <>
                  <span class="usage-val-int">{balSplit.intPart}</span>
                  <span class="usage-val-frac">{balSplit.fracPart}</span>
                </>
              ) : (
                <span class="usage-val-int">—</span>
              )}
              <span class="usage-val-unit">CCU</span>
            </div>

            <GaugeBar
              pct={bal !== null ? (bal / scaleMax) * 100 : 0}
              tone={balLvl.tone === "err" ? "err" : balLvl.tone === "warn" ? "warn" : "ok"}
              markPct={warnPct >= 2 && warnPct <= 97 ? warnPct : undefined}
              markTitle={`Warn threshold: ${settings.lowCcuWarnThreshold} CCU`}
            />

            <div class="usage-gauge-meta">
              <span>Warn &lt; {settings.lowCcuWarnThreshold} CCU</span>
              {bal !== null && <span>{Math.min(100, Math.round((bal / scaleMax) * 100))}% of {scaleMax}</span>}
            </div>
          </div>

          <div class="usage-metrics-row">
            <div class="usage-metric-cell">
              <span class="usage-metric-lbl">Burn Rate</span>
              <div class={`usage-metric-val${rate && rate > 0 ? " is-active" : ""}`}>
                {rate !== null ? rate.toFixed(2) : "—"}
                <span class="usage-metric-unit">/h</span>
              </div>
              <span class="usage-metric-sub">
                {ov.sessions.length} active · {ov.orphans.length} orphan
              </span>
            </div>

            <div class="usage-metric-cell">
              <div class="usage-metric-head">
                <span class="usage-metric-lbl">Est. Runway</span>
                {runLvl.tag !== "OK" && runLvl.tag !== "IDLE" && (
                  <span class={`usage-mini-status tone-${runLvl.tone}`}>{runLvl.tag}</span>
                )}
              </div>
              <div class="usage-metric-val">
                {usage.ok ? (usage.estimatedHours != null ? usage.estimatedHours.toFixed(1) : "∞") : "—"}
                {usage.ok && usage.estimatedHours != null && <span class="usage-metric-unit">h</span>}
              </div>
              <span class="usage-metric-sub">{fmtEta(usage.estimatedHours, Boolean(usage.ok))}</span>
            </div>
          </div>

          <button type="button" class="usage-guard-row" onClick={openGuardSettings} title="Configure CCU Guard in Settings">
            <span class="usage-guard-left">
              <span class={`usage-guard-dot tone-${settings.lowCcuAutoStopEnabled ? "ok" : "warn"}`} aria-hidden="true" />
              <span class="usage-guard-name">CCU Guard</span>
              <span class="usage-guard-summary">
                {settings.lowCcuAutoStopEnabled
                  ? `Auto-stop ≤ ${settings.lowCcuAutoStopThreshold} CCU`
                  : `Warn < ${settings.lowCcuWarnThreshold} CCU`}
              </span>
            </span>
            <span class="usage-guard-act">
              <span>Edit</span>
              <ChevronIcon size={11} dir="right" />
            </span>
          </button>
        </div>
      </div>

      {/* 2. INTERACTIVE CCU TREND */}
      <div class="set-section">
        <div class="set-eyebrow-row">
          <span class="row-gap">
            <span class="set-eyebrow">CCU Trend</span>
            {deltaText && <span class={`usage-delta tone-${deltaTone}`}>{deltaText}</span>}
          </span>
          <SegmentedTabs
            options={RANGE_OPTIONS}
            value={range}
            ariaLabel="CCU trend range"
            class="usage-range-tabs"
            onChange={setRange}
          />
        </div>
        <div class="set-group usage-chart-card">
          <CcuChart history={rangedHistory} range={range} />
        </div>
      </div>

      {/* 3. GROUPED ELIGIBLE HARDWARE */}
      {hasHardware && (
        <div class="set-section">
          <div class="set-eyebrow-row">
            <span class="set-eyebrow">Eligible Hardware</span>
            <span class="set-eyebrow-meta">
              {gpus.length > 0 ? `${gpus.length} GPU` : ""}
              {gpus.length > 0 && tpus.length > 0 ? " · " : ""}
              {tpus.length > 0 ? `${tpus.length} TPU` : ""}
            </span>
          </div>
          <div class="set-group">
            {gpus.length > 0 && (
              <div class="hw-elig-row">
                <span class="hw-elig-kind">GPU</span>
                <div class="hw-elig-chips">
                  {gpus.map((g) => (
                    <span key={`g-${g}`} class="hw-chip">
                      <span class="hw-chip-dot is-gpu" aria-hidden="true" />
                      <span>{g}</span>
                    </span>
                  ))}
                </div>
              </div>
            )}
            {tpus.length > 0 && (
              <div class="hw-elig-row">
                <span class="hw-elig-kind">TPU</span>
                <div class="hw-elig-chips">
                  {tpus.map((t) => (
                    <span key={`t-${t}`} class="hw-chip">
                      <span class="hw-chip-dot is-tpu" aria-hidden="true" />
                      <span>{t.toLowerCase()}</span>
                    </span>
                  ))}
                </div>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
