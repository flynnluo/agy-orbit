import {
  fmtDateTimeFull,
  fmtDur,
  fmtUsdDetail,
  formatTimingTier,
  shortSessionId,
} from "../format";
import { UiIcon } from "../icons";
import { cacheTone, copyTextWithToast, toneClass } from "../metrics";
import { expandedLogUid, modelFilter, page, runQuery, sessionFilter } from "../state";
import type { LogRow } from "../types";

const fmtExactInt = (n: number): string => Math.round(n).toLocaleString("en-US");

function formatInspectorSource(agentLabel: string, providerTag: string): string {
  const p = providerTag.trim();
  const agyMatch = /^Antigravity \(([^)]+)\)$/i.exec(p);
  if (agyMatch) return `Antigravity / ${agyMatch[1]}`;
  if (!p || p === "Session logs" || p.toLowerCase() === agentLabel.trim().toLowerCase()) {
    return agentLabel;
  }
  return `${agentLabel} / ${p}`;
}

interface StatCell {
  label: string;
  subLabel?: string;
  subTone?: string;
  value: string;
  emphasis?: boolean;
  tone?: string;
}

export function LogInspector({ row: r, isStream }: { row: LogRow; isStream: boolean }) {
  const inTot = r.freshIn + r.cacheHit + r.cacheWrite;
  const outTot = r.outVisible + r.outThought;
  const totTok = inTot + outTot;
  const streamMs =
    r.durationMs !== null && r.ttftMs !== null && r.durationMs >= r.ttftMs
      ? r.durationMs - r.ttftMs
      : null;
  const perMillionMicro =
    r.costSource !== "unpriced" && totTok > 0
      ? Math.round((r.costMicroUsd * 1_000_000) / totTok)
      : null;
  const isEst = r.timingTier !== 1;
  const tierInfo = formatTimingTier(r.timingTier);
  const isUnpriced = r.costSource === "unpriced";
  const isSessionActive = Boolean(r.sessionId) && sessionFilter.value === r.sessionId;
  const isModelActive = modelFilter.value === r.canonicalModel;
  const displayRawModel = r.rawModel || r.canonicalModel;
  const showCanonical = Boolean(r.canonicalModel) && r.canonicalModel !== displayRawModel;
  const fullSubRole = r.isSubagent ? (r.subagentType.trim() || "subagent") : "";
  const hitPctNum = inTot > 0 ? (r.cacheHit / inTot) * 100 : null;
  const hitPctText = hitPctNum !== null ? `${hitPctNum.toFixed(1)}%` : null;
  const hitToneCls = hitPctNum !== null ? toneClass(cacheTone(hitPctNum, inTot)) : "";
  const sourceText = formatInspectorSource(r.agentLabel, r.providerTag);

  const tokenCells: StatCell[] = [
    {
      label: "Hit",
      subLabel: hitPctText ?? undefined,
      subTone: hitToneCls || undefined,
      value: fmtExactInt(r.cacheHit),
    },
    { label: "Fresh", value: fmtExactInt(r.freshIn) },
    ...(r.cacheWrite > 0 ? [{ label: "Write", value: fmtExactInt(r.cacheWrite) }] : []),
    { label: "Out", value: fmtExactInt(r.outVisible) },
    ...(r.outThought > 0 ? [{ label: "Think", value: fmtExactInt(r.outThought) }] : []),
    {
      label: "Total",
      value: fmtExactInt(totTok),
      emphasis: true,
    },
  ];

  // Narrow stream mode: 4 items fit on 1×4 row; 5 items add Cache % to form a full 3×2 grid
  const narrowTokensFinal: StatCell[] =
    tokenCells.length === 5 && hitPctText
      ? [
          { label: "Hit", value: fmtExactInt(r.cacheHit) },
          ...tokenCells.slice(1, -1),
          { label: "Cache", value: hitPctText, tone: hitToneCls || undefined },
          tokenCells[tokenCells.length - 1],
        ]
      : tokenCells;

  const timingCells: StatCell[] = [
    { label: "Stream", value: streamMs !== null ? fmtDur(streamMs) : "—" },
    { label: "Dur", value: r.durationMs !== null ? fmtDur(r.durationMs) : "—" },
  ];

  const costCells: StatCell[] = [
    {
      label: "Cost",
      value: isUnpriced ? "Unpriced" : fmtUsdDetail(r.costMicroUsd),
      emphasis: true,
      tone: isUnpriced ? " ap-tone-warn" : undefined,
    },
    ...(perMillionMicro !== null
      ? [{ label: "Rate", value: `${fmtUsdDetail(perMillionMicro)}/1M` }]
      : []),
  ];

  const subBadge = fullSubRole ? (
    <span class="ap-insp-sub-pill">
      <span class="ap-insp-sub-k">subagent:</span>
      <span class="ap-insp-sub-v ap-mono">{fullSubRole}</span>
    </span>
  ) : null;

  const renderCell = (item: StatCell) => (
    <div class="ap-insp-cell" key={item.label}>
      <span class="ap-insp-cell-k">
        <span>{item.label}</span>
        {item.subLabel && (
          <span class={`ap-insp-cell-sub${item.subTone ?? ""}`}>{item.subLabel}</span>
        )}
      </span>
      <span class={`ap-insp-cell-v${item.emphasis ? " is-emph" : ""}${item.tone ?? ""}`}>
        {item.value}
      </span>
    </div>
  );

  const actions = (
    <div class="ap-inspector-actions">
      {r.sessionId && (
        <span class="ap-ghost-group">
          <button
            type="button"
            class={`ap-ghost-action${isSessionActive ? " is-active" : ""}`}
            title={r.sessionId}
            onClick={(e) => {
              e.stopPropagation();
              sessionFilter.value = isSessionActive ? "" : r.sessionId;
              expandedLogUid.value = null;
              page.value = 1;
              void runQuery();
            }}
          >
            <span class="ap-mono">Session {shortSessionId(r.sessionId)}</span>
          </button>
          <button
            type="button"
            class="ap-ghost-action ap-ghost-action--icon"
            title="Copy Session ID"
            aria-label="Copy Session ID"
            onClick={(e) => {
              e.stopPropagation();
              void copyTextWithToast(r.sessionId);
            }}
          >
            <UiIcon kind="copy" size={11} />
          </button>
        </span>
      )}
      <button
        type="button"
        class={`ap-ghost-action${isModelActive ? " is-active" : ""}`}
        onClick={(e) => {
          e.stopPropagation();
          modelFilter.value = isModelActive ? "" : r.canonicalModel;
          expandedLogUid.value = null;
          page.value = 1;
          void runQuery();
        }}
      >
        <UiIcon kind="filter" size={11} />
        <span>{isModelActive ? "Filtered" : "Filter model"}</span>
      </button>
    </div>
  );

  if (isStream) {
    const isFourCol = narrowTokensFinal.length === 4;
    const narrowTimingCost = [...timingCells, ...costCells];
    const isTimingFourCol = narrowTimingCost.length === 4;
    return (
      <div class="ap-inspector is-stream">
        <div class="ap-insp-head">
          <div class="ap-insp-model-row">
            <span class="ap-insp-model-inline">
              <span class="ap-insp-model ap-mono">{displayRawModel}</span>
              <button
                type="button"
                class="ap-insp-icon-btn"
                title="Copy model ID"
                aria-label="Copy model ID"
                onClick={(e) => {
                  e.stopPropagation();
                  void copyTextWithToast(displayRawModel, "Copied model ID");
                }}
              >
                <UiIcon kind="copy" size={11.5} />
              </button>
            </span>
            {subBadge}
          </div>
          <div class="ap-insp-meta ap-num">
            {showCanonical && (
              <span class="ap-insp-meta-item" title="Canonical model alias">
                <span class="ap-insp-meta-k">→</span>
                <span class="ap-mono">{r.canonicalModel}</span>
              </span>
            )}
            <span class="ap-insp-meta-item">{sourceText}</span>
            <span class="ap-insp-meta-item">{fmtDateTimeFull(r.tsMs)}</span>
            {isEst && (
              <span class="ap-insp-flag" title={tierInfo.title}>
                {tierInfo.label}
              </span>
            )}
            {isUnpriced && (
              <span class="ap-insp-flag is-warn" title="No matching pricing rule found">
                Unpriced
              </span>
            )}
          </div>
        </div>

        <div class={`ap-insp-cells${isFourCol ? " is-cols-4" : ""} ap-num`}>
          {narrowTokensFinal.map(renderCell)}
        </div>

        <div
          class={`ap-insp-cells ap-insp-cells--timing${isTimingFourCol ? " is-cols-4" : ""} ap-num`}
        >
          {narrowTimingCost.map(renderCell)}
        </div>

        <div class="ap-inspector-foot">{actions}</div>
      </div>
    );
  }

  return (
    <div class="ap-inspector is-wide">
      {/* Row 1: model + subagent pill + metadata on left, softened actions on right */}
      <div class="ap-insp-bar">
        <div class="ap-insp-id ap-num">
          <span class="ap-insp-model-inline">
            <span class="ap-insp-model ap-mono">{displayRawModel}</span>
            <button
              type="button"
              class="ap-insp-icon-btn"
              title="Copy model ID"
              aria-label="Copy model ID"
              onClick={(e) => {
                e.stopPropagation();
                void copyTextWithToast(displayRawModel, "Copied model ID");
              }}
            >
              <UiIcon kind="copy" size={12} />
            </button>
          </span>
          {subBadge}
          {showCanonical && (
            <span class="ap-insp-meta-item" title="Canonical model alias">
              <span class="ap-insp-meta-k">→</span>
              <span class="ap-mono">{r.canonicalModel}</span>
            </span>
          )}
          <span class="ap-insp-meta-item">{sourceText}</span>
          <span class="ap-insp-meta-item">{fmtDateTimeFull(r.tsMs)}</span>
          {isEst && (
            <span class="ap-insp-flag" title={tierInfo.title}>
              {tierInfo.label}
            </span>
          )}
          {isUnpriced && (
            <span class="ap-insp-flag is-warn" title="No matching pricing rule found">
              Unpriced
            </span>
          )}
        </div>
        {actions}
      </div>

      {/* Row 2: left-anchored high-density editorial stat bar (Tokens | Duration | Cost) */}
      <div class="ap-insp-statbar ap-num">
        <div class="ap-insp-zone">{tokenCells.map(renderCell)}</div>
        <span class="ap-insp-zdiv" aria-hidden="true" />
        <div class="ap-insp-zone">{timingCells.map(renderCell)}</div>
        <span class="ap-insp-zdiv" aria-hidden="true" />
        <div class="ap-insp-zone ap-insp-zone--cost">{costCells.map(renderCell)}</div>
      </div>
    </div>
  );
}
