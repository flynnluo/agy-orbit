import { Button, CustomSelect } from "@agy-orbit/ui";
import { useEffect, useId, useRef, useState } from "preact/hooks";
import { balanceLevel, ccuChartBounds, ccuScaleMax, fmtEta, runwayLevel } from "../format";
import { CheckIcon, GaugeBar, RefreshIcon } from "../icons";
import { diagDoneSig, diagRefreshingSig, overviewSig, refreshDiagnostics, saveSettings, triggerDiagnosticsRefresh } from "../state";
import type { CcuSample, ProbeIntervalSec } from "../types";

type DrawerKey = "auth" | "ssh" | "probe" | "guard" | "keepalive" | "stack" | null;

const AUTH_OPTIONS = [
  { value: "oauth2", label: "OAuth2" },
  { value: "adc", label: "ADC" },
] as const;

const PROBE_INTERVAL_OPTIONS = [
  { value: "0", label: "Off" },
  { value: "30", label: "30s" },
  { value: "60", label: "60s" },
  { value: "180", label: "3m" },
  { value: "300", label: "5m" },
] as const;

const KEEPALIVE_MODE_OPTIONS = [
  { value: "kernel", label: "Kernel (pass)" },
  { value: "ssh", label: "SSH (true)" },
] as const;

function CcuChart({ history }: { history: CcuSample[] }) {
  const rawId = useId().replace(/[^a-zA-Z0-9_-]/g, "");
  const clipId = `csPlotClip-${rawId}`;
  const gradId = `csAreaGrad-${rawId}`;
  const wrapRef = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 316, h: 136 });
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver((entries) => {
      const r = entries[0]?.contentRect;
      if (r && r.width > 100) setSize({ w: Math.round(r.width), h: 136 });
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  if (history.length < 2) {
    return <div class="empty-card">Collecting CCU samples…</div>;
  }

  const padL = 38;
  const padR = 10;
  const padT = 10;
  const padB = 20;
  const plotW = Math.max(1, size.w - padL - padR);
  const plotH = Math.max(1, size.h - padT - padB);
  const bottomY = padT + plotH;

  let rawMin = Infinity;
  let rawMax = -Infinity;
  for (const s of history) {
    if (s.balance < rawMin) rawMin = s.balance;
    if (s.balance > rawMax) rawMax = s.balance;
  }
  const isFlat = rawMax - rawMin < 0.005;

  const b = ccuChartBounds(history);
  const lastSample = history[history.length - 1];
  if (isFlat) {
    const v = lastSample.balance;
    const pad = v >= 100 ? 0.5 : 0.2;
    b.minBal = Math.max(0, v - pad);
    b.maxBal = v === 0 ? 1 : v + pad;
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
    { val: b.maxBal, y: padT + 3 },
    { val: midBal, y: padT + plotH / 2 + 3 },
    { val: b.minBal, y: bottomY - 1 },
  ];
  const barMaxH = plotH * 0.28;
  const barW = Math.max(2, Math.min(10, (plotW / history.length) * 0.62));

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
  const areaOpacity = isFlat ? "0.09" : "0.17";

  return (
    <div ref={wrapRef} class="chart-wrap">
      <div class="chart-readout">
        {hovered ? (
          <>
            <span>{fmtTs(hovered.timestamp)}</span>
            <span>
              <b>{hovered.balance.toFixed(2)} CCU</b> · {hovered.rateHourly.toFixed(2)}/h
            </span>
          </>
        ) : (
          <>
            <span>{fmtTs(b.minTs)} – {fmtTs(b.maxTs)}</span>
            <span>
              Now <b>{lastSample.balance.toFixed(2)}</b> · {lastSample.rateHourly.toFixed(2)}/h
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
            <stop offset="0%" stop-color="var(--orbit-brand)" stop-opacity={areaOpacity} />
            <stop offset="100%" stop-color="var(--orbit-brand)" stop-opacity="0" />
          </linearGradient>
        </defs>

        {yTicks.map((tk, i) => (
          <g key={i}>
            <line
              x1={padL}
              y1={i === 0 ? padT : i === 1 ? padT + plotH / 2 : bottomY}
              x2={size.w - padR}
              y2={i === 0 ? padT : i === 1 ? padT + plotH / 2 : bottomY}
              stroke="var(--orbit-hairline)"
              stroke-dasharray={i === 2 ? undefined : "3 3"}
            />
            <text class="y-tick" x={padL - 5} y={tk.y} font-size="9.5" fill="var(--orbit-fg-3)" text-anchor="end">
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
                fill="var(--orbit-info-fg)"
                opacity="0.28"
              />
            );
          })}
          <path class="ccu-area" d={areaD} fill={`url(#${gradId})`} />
          <polyline
            points={linePts.join(" ")}
            fill="none"
            stroke="var(--orbit-brand)"
            stroke-width="2"
            stroke-linejoin="round"
            stroke-linecap="round"
          />
        </g>

        <circle cx={lastX} cy={lastY} r="5.5" fill="var(--orbit-brand)" opacity="0.2" />
        <circle cx={lastX} cy={lastY} r="2.8" fill="var(--orbit-brand)" />

        {hovered && (
          <g>
            <line
              x1={xOf(hovered.timestamp)}
              y1={padT}
              x2={xOf(hovered.timestamp)}
              y2={bottomY}
              stroke="var(--orbit-hairline-strong)"
              stroke-dasharray="3 3"
            />
            <circle
              cx={xOf(hovered.timestamp)}
              cy={yOf(hovered.balance)}
              r="3.4"
              fill="var(--orbit-brand)"
              stroke="var(--orbit-bg)"
              stroke-width="1.5"
            />
          </g>
        )}

        <text x={padL} y={size.h - 4} font-size="9.5" fill="var(--orbit-fg-3)">{fmtTs(b.minTs)}</text>
        <text x={size.w - padR} y={size.h - 4} font-size="9.5" fill="var(--orbit-fg-3)" text-anchor="end">{fmtTs(b.maxTs)}</text>
      </svg>

      <div class="chart-legend">
        <span class="lg-item"><span class="lg-line" />Balance</span>
        <span class="lg-item"><span class="lg-bar" />Burn rate (/h)</span>
      </div>
    </div>
  );
}

export function MetricsPanel() {
  const ov = overviewSig.value;
  const [drawer, setDrawer] = useState<DrawerKey>(null);
  if (!ov) return null;

  const { usage, settings, diagnostics, ccuHistory } = ov;
  const bal = usage.ok && typeof usage.balance === "number" ? usage.balance : null;
  const balLvl = balanceLevel(bal, settings);
  const runLvl = runwayLevel(usage.estimatedHours, Boolean(usage.ok));
  const scaleMax = ccuScaleMax(bal, ccuHistory, settings.lowCcuWarnThreshold);
  const warnPct = Math.max(0, Math.min(100, (settings.lowCcuWarnThreshold / scaleMax) * 100));

  const delta = ccuHistory.length >= 2 ? ccuHistory[ccuHistory.length - 1].balance - ccuHistory[0].balance : null;
  const deltaTone = delta === null ? "muted" : delta > 0.01 ? "ok" : delta < -0.01 ? "warn" : "muted";
  const deltaText = delta === null ? null : `${delta > 0 ? "+" : ""}${delta.toFixed(2)} CCU`;

  const toggle = (k: Exclude<DrawerKey, null>) => {
    setDrawer((prev) => (prev === k ? null : k));
    if (!diagnostics && (k === "auth" || k === "ssh" || k === "stack")) {
      void refreshDiagnostics(true).catch(() => {});
    }
  };

  const probeLabel = settings.probeIntervalSec
    ? settings.probeIntervalSec >= 60 && settings.probeIntervalSec % 60 === 0
      ? `${settings.probeIntervalSec / 60}m`
      : `${settings.probeIntervalSec}s`
    : "Off";

  const cfgTiles: Array<{
    key: Exclude<DrawerKey, null>;
    title: string;
    value: string;
    led: "ok" | "warn" | "err" | "idle";
  }> = [
    {
      key: "auth",
      title: "Auth & API",
      value: settings.authProvider === "oauth2" ? "OAuth2" : "ADC",
      led: diagnostics?.auth?.ok ? "ok" : diagnostics?.auth ? "err" : "idle",
    },
    {
      key: "ssh",
      title: "SSH Bridge",
      value: diagnostics?.ssh?.usable ? "Ready" : diagnostics ? "Setup" : "Check",
      led: diagnostics?.ssh?.usable ? "ok" : diagnostics ? "warn" : "idle",
    },
    {
      key: "probe",
      title: "VM Probe",
      value: probeLabel,
      led: settings.probeIntervalSec ? "ok" : "idle",
    },
    {
      key: "guard",
      title: "CCU Guard",
      value: settings.lowCcuAutoStopEnabled ? `Auto ≤${settings.lowCcuAutoStopThreshold}` : "Warn only",
      led: settings.lowCcuAutoStopEnabled ? "ok" : "warn",
    },
    {
      key: "keepalive",
      title: "Keep-Alive",
      value: settings.defaultKeepAliveMode === "kernel" ? "Kernel" : "SSH",
      led: "ok",
    },
    {
      key: "stack",
      title: "Runtime",
      value: diagnostics?.pythonVersion ? `Py ${diagnostics.pythonVersion}` : "Inspect",
      led: diagnostics?.pythonVersion ? "ok" : "idle",
    },
  ];

  return (
    <div class="panel-body">
      <div class="kpi-grid">
        <div class={`kpi-card hero tone-${balLvl.tone}`}>
          <div class="kpi-lbl">
            <span>CCU Balance</span>
            <span class={`code-tag tone-${balLvl.tone}`}>{balLvl.tag}</span>
          </div>
          <div class="kpi-val">
            {bal !== null ? bal.toFixed(2) : "—"}
            <span class="unit">CCU</span>
          </div>
          <GaugeBar
            pct={bal !== null ? (bal / scaleMax) * 100 : 0}
            tone={balLvl.tone === "err" ? "err" : balLvl.tone === "warn" ? "warn" : "ok"}
            markPct={warnPct >= 3 && warnPct <= 97 ? warnPct : undefined}
            markTitle={`Warn threshold: ${settings.lowCcuWarnThreshold} CCU`}
          />
          <div class="kpi-scale">
            <span class="scale-left">
              <span>0</span>
              <span class="scale-sep">·</span>
              <span>Warn &lt; {settings.lowCcuWarnThreshold}</span>
            </span>
            <span>Ref {scaleMax}</span>
          </div>
        </div>

        <div class="kpi-card">
          <div class="kpi-lbl"><span>Burn Rate</span></div>
          <div class="kpi-val">
            {usage.ok ? (usage.rateHourly || 0).toFixed(2) : "—"}
            <span class="unit">/h</span>
          </div>
          <div class="kpi-sub">{ov.sessions.length} active · {ov.orphans.length} orphan</div>
        </div>

        <div class={`kpi-card tone-${runLvl.tone}`}>
          <div class="kpi-lbl">
            <span>Est. Runway</span>
            <span class={`code-tag tone-${runLvl.tone}`}>{runLvl.tag}</span>
          </div>
          <div class="kpi-val">
            {usage.ok ? (usage.estimatedHours != null ? usage.estimatedHours.toFixed(1) : "∞") : "—"}
            {usage.ok && usage.estimatedHours != null && <span class="unit">h</span>}
          </div>
          <div class="kpi-sub">{fmtEta(usage.estimatedHours, Boolean(usage.ok))}</div>
        </div>

        <button class="guard-strip" onClick={() => toggle("guard")} title="Configure CCU Guard">
          <span class="guard-left">
            <span class="guard-lbl">Guard</span>
            <span class={`code-tag tone-${settings.lowCcuAutoStopEnabled ? "ok" : "warn"}`}>
              {settings.lowCcuAutoStopEnabled ? `AUTO ≤${settings.lowCcuAutoStopThreshold}` : "WARN-ONLY"}
            </span>
          </span>
          <span class="guard-right">Warn &lt; {settings.lowCcuWarnThreshold} CCU</span>
        </button>
      </div>

      <section class="card">
        <div class="card-head">
          <span class="row-gap">
            <span>CCU Trend</span>
            {deltaText && <span class={`code-tag tone-${deltaTone}`}>{deltaText}</span>}
          </span>
          <span class="muted xs-txt tabular">{ccuHistory.length} pts</span>
        </div>
        <CcuChart history={ccuHistory} />
      </section>

      <section class="cfg-section">
        <div class="cfg-head">
          <span>Runtime &amp; Config</span>
          <Button
            variant="ghost"
            iconOnly
            size="xs"
            class={diagDoneSig.value ? "orbit-btn-done" : undefined}
            aria-busy={diagRefreshingSig.value}
            onClick={() => void triggerDiagnosticsRefresh()}
            title="Refresh diagnostics"
            aria-label="Refresh diagnostics"
          >
            {diagDoneSig.value && !diagRefreshingSig.value ? (
              <CheckIcon size={12} class="orbit-check-pop" />
            ) : (
              <RefreshIcon size={12} class={diagRefreshingSig.value ? "orbit-spin-smooth" : undefined} />
            )}
          </Button>
        </div>

        <div class="cfg-grid">
          {cfgTiles.map((t) => (
            <button
              key={t.key}
              class={`cfg-tile ${drawer === t.key ? "active" : ""}`}
              onClick={() => toggle(t.key)}
              aria-expanded={drawer === t.key}
            >
              <span class="cfg-t-row">
                <span class="cfg-t">{t.title}</span>
                <span class="cfg-chev">{drawer === t.key ? "▾" : "▸"}</span>
              </span>
              <span class="cfg-v-row">
                <span class={`led ${t.led}`} />
                <span class="cfg-v">{t.value}</span>
              </span>
            </button>
          ))}
        </div>

        {drawer === "auth" && (
          <div class="cfg-drawer">
            <div class="field-row">
              <label>Provider</label>
              <CustomSelect
                options={AUTH_OPTIONS}
                value={settings.authProvider}
                ariaLabel="Auth provider"
                onChange={(val) => void saveSettings({ authProvider: val })}
              />
              <Button variant="ghost" size="xs" onClick={() => void refreshDiagnostics(false)}>Re-check</Button>
            </div>
            {diagnostics?.auth && (
              <div class="muted-note">
                {diagnostics.auth.ok ? `OK · ${diagnostics.auth.email || ""} (${diagnostics.auth.expiresInMin ?? "?"}m)` : diagnostics.auth.error}
              </div>
            )}
          </div>
        )}

        {drawer === "ssh" && (
          <div class="cfg-drawer">
            <div class="muted-note">
              {diagnostics?.ssh?.usable
                ? `Ready · keys: ${diagnostics.ssh.keys.length} (max ${diagnostics.ssh.maxConcurrent})`
                : diagnostics?.ssh?.warning || "Click Re-check to inspect ~/.ssh/ keys."}
            </div>
            <Button variant="ghost" size="xs" onClick={() => void refreshDiagnostics(false)}>Re-check</Button>
          </div>
        )}

        {drawer === "probe" && (
          <div class="cfg-drawer">
            <div class="field-row">
              <label>Interval</label>
              <CustomSelect
                options={PROBE_INTERVAL_OPTIONS}
                value={String(settings.probeIntervalSec)}
                ariaLabel="Probe interval"
                onChange={(val) => void saveSettings({ probeIntervalSec: Number(val) as ProbeIntervalSec })}
              />
              <label class="check-lbl">
                <input
                  type="checkbox"
                  checked={settings.preferSshProbe}
                  onChange={(e) => void saveSettings({ preferSshProbe: (e.target as HTMLInputElement).checked })}
                />
                SSH-first
              </label>
            </div>
          </div>
        )}

        {drawer === "guard" && (
          <div class="cfg-drawer">
            <div class="field-row">
              <label>Warn &lt;</label>
              <input
                type="number"
                class="input xs num"
                value={settings.lowCcuWarnThreshold}
                onChange={(e) => void saveSettings({ lowCcuWarnThreshold: Number((e.target as HTMLInputElement).value) })}
              />
              <label class="check-lbl">
                <input
                  type="checkbox"
                  checked={settings.lowCcuAutoStopEnabled}
                  onChange={(e) => void saveSettings({ lowCcuAutoStopEnabled: (e.target as HTMLInputElement).checked })}
                />
                Auto-stop ≤
              </label>
              <input
                type="number"
                class="input xs num"
                value={settings.lowCcuAutoStopThreshold}
                onChange={(e) => void saveSettings({ lowCcuAutoStopThreshold: Number((e.target as HTMLInputElement).value) })}
              />
            </div>
          </div>
        )}

        {drawer === "keepalive" && (
          <div class="cfg-drawer">
            <div class="field-row">
              <CustomSelect
                options={KEEPALIVE_MODE_OPTIONS}
                value={settings.defaultKeepAliveMode}
                ariaLabel="Default keep-alive mode"
                onChange={(val) => void saveSettings({ defaultKeepAliveMode: val })}
              />
              <input
                type="number"
                class="input xs num"
                min={2}
                max={30}
                value={settings.defaultKeepAliveIntervalMin}
                onChange={(e) => void saveSettings({ defaultKeepAliveIntervalMin: Number((e.target as HTMLInputElement).value) })}
              />
              <span class="muted">min</span>
              <input
                type="number"
                class="input xs num"
                min={0.5}
                max={24}
                step={0.5}
                value={settings.defaultKeepAliveMaxHours}
                onChange={(e) => void saveSettings({ defaultKeepAliveMaxHours: Number((e.target as HTMLInputElement).value) })}
              />
              <span class="muted">h max</span>
            </div>
          </div>
        )}

        {drawer === "stack" && (
          <div class="cfg-drawer">
            <div class="muted-note">
              Python {diagnostics?.pythonVersion || "—"} · colab-cli {diagnostics?.colabCliVersion || "—"} · jkc {diagnostics?.jkcVersion || "—"}
            </div>
            <Button variant="ghost" size="xs" onClick={() => void refreshDiagnostics(false)}>Re-check</Button>
          </div>
        )}
      </section>
    </div>
  );
}
