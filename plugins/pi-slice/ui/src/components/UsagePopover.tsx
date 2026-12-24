import { Button } from "@agy-orbit/ui";
import { formatDuration, formatElapsed, formatTokens } from "../render-utils";
import {
  compactActiveSession,
  currentDetail,
  isSessionRunning,
  modelsCatalog,
  tickSec,
  usagePopoverOpen,
  viewingHistorical,
} from "../state";
import type { SessionDetail } from "../types";
import {
  formatCtxPct,
  formatTps,
  getCacheHitRate,
  getCtxToneClass,
  shouldShowAvgTps,
  type ContextMetrics,
} from "../usage-format";

export function getContextMetrics(detail: SessionDetail): ContextMetrics | null {
  const modelList = detail.availableModels.length > 0 ? detail.availableModels : modelsCatalog.value;
  const ctxWin = detail.contextWindow || modelList.find((m) => m.fullId === detail.model)?.contextWindow;
  if (!ctxWin || ctxWin <= 0 || detail.contextTokens <= 0) return null;
  return { tokens: detail.contextTokens, window: ctxWin, pctExact: Math.min(100, (detail.contextTokens / ctxWin) * 100) };
}

export function UsagePopover() {
  if (!usagePopoverOpen.value) return null;
  const detail = currentDetail.value;
  const hist = !detail ? viewingHistorical.value : null;
  if (!detail && !hist) return null;
  void tickSec.value;

  const st = detail ? detail.stats : hist!.stats;
  const running = Boolean(detail && isSessionRunning(detail.status));
  const closed = Boolean(detail && detail.status === "closed");
  const ctx = detail ? getContextMetrics(detail) : null;
  const hitInfo = getCacheHitRate(st);

  return (
    <div
      class="orbit-glass-popover ps-usage-pop"
      role="dialog"
      aria-label="Usage details"
      onClick={(e) => e.stopPropagation()}
    >
      <div
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: "8px",
          paddingBottom: "5px",
          borderBottom: "1px solid var(--orbit-hairline)",
        }}
      >
        <strong style={{ fontSize: "var(--orbit-fs-xs)" }}>
          {ctx ? `Context · ${formatCtxPct(ctx.pctExact)}` : detail ? "Session Usage" : "History Usage"}
        </strong>
        {detail && (
          <Button
            variant="subtle"
            size="sm"
            disabled={running || closed}
            title={running ? "Wait for current run to finish before compacting" : "Compact session context"}
            onClick={() => void compactActiveSession()}
          >
            Compact
          </Button>
        )}
      </div>

      <div class="ps-usage-grid">
        {ctx && (
          <>
            <span class="ps-usage-lbl">Context</span>
            <span class="ps-usage-val">
              {formatTokens(ctx.tokens)} / {formatTokens(ctx.window)} (
              <span class={getCtxToneClass(ctx.pctExact)}>{formatCtxPct(ctx.pctExact)}</span>)
            </span>
          </>
        )}
        <span class="ps-usage-lbl">Tokens</span>
        <span class="ps-usage-val">
          in {formatTokens(st.input)} · out {formatTokens(st.output)} · total {formatTokens(st.totalTokens)}
        </span>
        {(st.cacheRead > 0 || st.cacheWrite > 0) && (
          <>
            <span class="ps-usage-lbl">Cache</span>
            <span class="ps-usage-val">
              read {formatTokens(st.cacheRead)} · write {formatTokens(st.cacheWrite)}
              {hitInfo ? ` (${hitInfo.pct.toFixed(1)}% hit)` : ""}
            </span>
          </>
        )}
        {running && st.liveDecodeTps !== undefined && st.liveDecodeTps > 0 ? (
          <>
            <span class="ps-usage-lbl">Speed</span>
            <span class="ps-usage-val">~{formatTps(st.liveDecodeTps)} (live est.)</span>
          </>
        ) : st.lastDecodeTps !== undefined || st.lastE2eTps !== undefined ? (
          <>
            <span class="ps-usage-lbl">Speed</span>
            <span class="ps-usage-val">
              {st.lastDecodeTps !== undefined ? formatTps(st.lastDecodeTps) : "--"}
              {st.lastE2eTps !== undefined ? ` (E2E ${formatTps(st.lastE2eTps)})` : ""}
            </span>
          </>
        ) : null}
        {shouldShowAvgTps(st, running) && (
          <>
            <span class="ps-usage-lbl">Avg speed</span>
            <span class="ps-usage-val">{formatTps(st.avgDecodeTps)}</span>
          </>
        )}
        {st.lastTtftMs !== undefined && (
          <>
            <span class="ps-usage-lbl">TTFT</span>
            <span class="ps-usage-val">{formatDuration(st.lastTtftMs)}</span>
          </>
        )}
        <span class="ps-usage-lbl">Run</span>
        <span class="ps-usage-val">
          {st.toolCount} tool{st.toolCount === 1 ? "" : "s"}
          {st.toolErrors > 0 && <span class="u-err"> ({st.toolErrors} err)</span>}
          {running && detail?.activeRun
            ? ` · ${formatElapsed(detail.activeRun.startedAt)} (running)`
            : st.lastDurationMs
              ? ` · ${formatDuration(st.lastDurationMs)}`
              : ""}
        </span>
        {st.costTotal > 0 && (
          <>
            <span class="ps-usage-lbl">Cost</span>
            <span class="ps-usage-val">${st.costTotal.toFixed(4)}</span>
          </>
        )}
      </div>
    </div>
  );
}
