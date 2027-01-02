import { CustomSelect, SegmentedTabs, type SelectOption } from "../kit";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { fmtSharePct } from "../charts/geometry";
import {
  fmtSpeed,
  fmtTok,
  fmtUsdRow,
  modelFamily,
  variantShortLabel,
} from "../format";
import { ModelBrandIcon } from "../icons";
import { cacheBarColor, cacheTone, toneClass } from "../metrics";
import {
  agentFilter,
  breakdownGroup,
  breakdownSort,
  chartMode,
  expandedLogUid,
  modelFilter,
  page,
  persistPrefs,
  runQuery,
  type BreakdownGroup,
  type BreakdownSort,
} from "../state";
import type { AggregateRow, DashboardPayload } from "../types";

const BREAKDOWN_OPTIONS: ReadonlyArray<{ value: BreakdownGroup; label: string }> = [
  { value: "variants", label: "Models" },
  { value: "family", label: "Family" },
];

const SORT_OPTIONS: ReadonlyArray<SelectOption<BreakdownSort>> = [
  { value: "auto", label: "Sort: Auto" },
  { value: "cost", label: "Cost" },
  { value: "tokens", label: "Tokens" },
  { value: "reqs", label: "Requests" },
  { value: "cache", label: "Cache" },
  { value: "tps", label: "Speed" },
];

const CAT_VARS = [
  "--model-1",
  "--model-2",
  "--model-3",
  "--model-4",
  "--model-5",
  "--model-6",
] as const;

interface BreakdownEntry {
  key: string;
  label: string;
  titleLabel: string;
  filterModel: string;
  displayVal: string;
  displayToneCls: string;
  share: number;
  barPct: number;
  barColor: string;
  tokenSharePct: number;
  reqCount: number;
  cachePct: number;
  cacheToneCls: string;
  hasIn: boolean;
  medianTpsX10: number | null;
  est: boolean;
  isSelected: boolean;
}

export function BreakdownCard({ payload }: { payload: DashboardPayload }) {
  const [hoverBdKey, setHoverBdKey] = useState<string | null>(null);
  const [scrollFade, setScrollFade] = useState({ top: false, bot: false, below: 0 });
  const listRef = useRef<HTMLDivElement>(null);

  const { kpi } = payload;
  const mode = chartMode.value;
  const groupMode = breakdownGroup.value;
  const sortMode = breakdownSort.value;
  const activeModel = modelFilter.value.trim();
  const activeAgent = agentFilter.value;

  const fmtMetric = (val: number, unpricedAll = false) =>
    mode === "cost"
      ? fmtUsdRow(val, unpricedAll)
      : mode === "tokens"
        ? fmtTok(val)
        : mode === "requests"
          ? val.toLocaleString()
          : `${val.toFixed(1)}%`;

  const breakdown = useMemo(() => {
    const pickVal = (r: AggregateRow) =>
      mode === "cost"
        ? r.costMicroUsd
        : mode === "tokens"
          ? r.tokensProcessed
          : mode === "requests"
            ? r.reqCount
            : r.cacheHitRatePct;

    const pickSortVal = (r: AggregateRow): number => {
      if (sortMode === "cost") return r.costMicroUsd;
      if (sortMode === "tokens") return r.tokensProcessed;
      if (sortMode === "reqs") return r.reqCount;
      if (sortMode === "cache") return r.cacheHitRatePct;
      if (sortMode === "tps") return r.medianTpsX10 ?? -1;
      return mode === "cache" ? r.tokensProcessed : pickVal(r);
    };

    const isDrill = Boolean(activeModel);
    const activeFamily = isDrill ? modelFamily(activeModel) : "";
    const activeAgentLabel =
      activeAgent !== "all"
        ? payload.availableAgents.find((a) => a.slug === activeAgent)?.label ?? activeAgent
        : "";

    const uniqueFamilies = new Set(payload.models.map((m) => modelFamily(m.label))).size;
    const hasMultiVariant = !isDrill && payload.models.length > uniqueFamilies;
    const effectiveGroup: BreakdownGroup = !isDrill && hasMultiVariant ? groupMode : "variants";

    let sourceRows: AggregateRow[];
    if (isDrill) {
      sourceRows =
        payload.familySiblings && payload.familySiblings.length > 0
          ? payload.familySiblings
          : payload.models;
    } else if (effectiveGroup === "family" && payload.familyRows && payload.familyRows.length > 0) {
      sourceRows = payload.familyRows;
    } else {
      sourceRows = payload.models;
    }

    const filterTargetForFamily = (famName: string): string => {
      let best: AggregateRow | null = null;
      for (const m of payload.models) {
        if (modelFamily(m.label) !== famName) continue;
        if (
          !best ||
          (mode === "cost"
            ? m.costMicroUsd > best.costMicroUsd
            : m.tokensProcessed > best.tokensProcessed)
        ) {
          best = m;
        }
      }
      return best?.label ?? famName;
    };

    const sorted = [...sourceRows].sort((a, b) => {
      const diff = pickSortVal(b) - pickSortVal(a);
      if (diff !== 0) return diff;
      return b.tokensProcessed - a.tokensProcessed;
    });

    const totalVal = sorted.reduce((s, r) => s + pickVal(r), 0);
    const totalTok = sorted.reduce((s, r) => s + r.tokensProcessed, 0);

    const isFamilyView = effectiveGroup === "family";
    const entries: BreakdownEntry[] = sorted.map((item, idx) => {
      const mv = pickVal(item);
      const inTot = item.freshIn + item.cacheHit + item.cacheWrite;
      const cTone = cacheTone(item.cacheHitRatePct, inTot);
      const cToneCls = toneClass(cTone);
      const tokenSharePct = totalTok > 0 ? (item.tokensProcessed / totalTok) * 100 : 0;
      const share = mode === "cache" ? mv : totalVal > 0 ? (mv / totalVal) * 100 : 0;
      const barPct =
        mode === "cache"
          ? inTot > 0
            ? Math.max(0, Math.min(100, item.cacheHitRatePct))
            : 0
          : share;
      const barColor =
        mode === "cache" ? cacheBarColor(cTone) : `var(${CAT_VARS[idx % CAT_VARS.length]})`;
      const est = item.estimatedSharePct >= 50;
      const unpricedAll = item.unpricedCount === item.reqCount && item.costMicroUsd === 0;

      return {
        key: item.key,
        label: isDrill ? variantShortLabel(item.label, activeFamily) : item.label,
        titleLabel: item.label,
        filterModel: isFamilyView ? filterTargetForFamily(item.label) : item.label,
        displayVal: mode === "cache" && inTot <= 0 ? "—" : fmtMetric(mv, unpricedAll),
        displayToneCls:
          mode === "cache" ? cToneCls : mode === "cost" && unpricedAll ? " ap-tone-warn" : "",
        share,
        barPct,
        barColor,
        tokenSharePct,
        reqCount: item.reqCount,
        cachePct: item.cacheHitRatePct,
        cacheToneCls: cToneCls,
        hasIn: inTot > 0,
        medianTpsX10: item.medianTpsX10,
        est,
        isSelected: isDrill && item.label === activeModel,
      };
    });

    const title = isDrill ? activeFamily : activeAgentLabel || "Models";
    const singleVariant = isDrill && sorted.length === 1;
    const totalLabel =
      mode === "cache"
        ? `Overall ${kpi.cacheHitRatePct.toFixed(1)}%`
        : mode === "requests"
          ? `${totalVal.toLocaleString()} requests`
          : `Total ${fmtMetric(totalVal)}`;

    return {
      title,
      isDrill,
      singleVariant,
      hasMultiVariant,
      effectiveGroup,
      entries,
      totalLabel,
      totalCount: sorted.length,
    };
  }, [
    payload.models,
    payload.familyRows,
    payload.familySiblings,
    payload.availableAgents,
    activeModel,
    activeAgent,
    groupMode,
    sortMode,
    mode,
    kpi.cacheHitRatePct,
  ]);

  const updateScrollFade = () => {
    const el = listRef.current;
    if (!el) return;
    const max = el.scrollHeight - el.clientHeight;
    const bot = max > 4 && el.scrollTop < max - 4;
    let below = 0;
    if (bot) {
      const listBottom = el.getBoundingClientRect().bottom;
      const rows = el.querySelectorAll(".ap-bd-row");
      for (let i = 0; i < rows.length; i += 1) {
        const rect = rows[i].getBoundingClientRect();
        if (rect.top + rect.height * 0.5 > listBottom) below += 1;
      }
    }
    setScrollFade({ top: el.scrollTop > 4, bot, below });
  };

  useEffect(() => {
    updateScrollFade();
    const el = listRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(updateScrollFade);
    ro.observe(el);
    return () => ro.disconnect();
  }, [breakdown.entries.length, mode, sortMode, groupMode]);

  const listCls = [
    "ap-bd-list",
    scrollFade.top ? "has-fade-top" : "",
    scrollFade.bot ? "has-fade-bot" : "",
  ]
    .filter(Boolean)
    .join(" ");

  const sortShort =
    sortMode === "auto"
      ? "Auto"
      : sortMode === "reqs"
        ? "Req"
        : sortMode === "tps"
          ? "TPS"
          : sortMode.charAt(0).toUpperCase() + sortMode.slice(1);

  return (
    <div class="ap-bd-anchor">
      <aside class="ap-card ap-breakdown-card">
        <div class="ap-bd-head">
          <span class="ap-bd-title" title={breakdown.title}>
            {breakdown.title}
          </span>
          <div class="ap-bd-head-tools">
            {breakdown.totalCount > 1 && (
              <CustomSelect<BreakdownSort>
                class="ap-bd-sort"
                ariaLabel="Sort models"
                align="end"
                displayLabel={sortShort}
                value={sortMode}
                onChange={(next) => {
                  breakdownSort.value = next;
                }}
                options={SORT_OPTIONS}
              />
            )}
            {breakdown.isDrill ? (
              <span class="ap-bd-badge ap-num">
                {breakdown.totalCount} {breakdown.totalCount === 1 ? "var" : "vars"}
              </span>
            ) : breakdown.hasMultiVariant ? (
              <SegmentedTabs<BreakdownGroup>
                ariaLabel="Grouping"
                class="ap-mini-tabs"
                value={groupMode}
                onChange={(next) => {
                  breakdownGroup.value = next;
                  persistPrefs({ breakdownGroup: next });
                }}
                options={BREAKDOWN_OPTIONS}
              />
            ) : null}
          </div>
        </div>

        {breakdown.entries.length === 0 ? (
          <div class="ap-bd-empty">No activity</div>
        ) : (
          <div class="ap-bd-body">
            {!breakdown.singleVariant && mode !== "cache" && (
              <div class="ap-bd-bar" aria-hidden="true">
                {breakdown.entries.map((entry) => {
                  const isDim =
                    (breakdown.isDrill && !entry.isSelected && !hoverBdKey) ||
                    (hoverBdKey !== null && hoverBdKey !== entry.key);
                  const isHi = hoverBdKey === entry.key;
                  return (
                    <span
                      key={entry.key}
                      class={`ap-bd-seg${isDim ? " is-dim" : ""}${isHi ? " is-hi" : ""}`}
                      style={{
                        width: `${Math.max(1.5, entry.barPct)}%`,
                        background: entry.barColor,
                      }}
                      title={`${entry.titleLabel} · ${entry.displayVal}`}
                    />
                  );
                })}
              </div>
            )}

            <div
              ref={listRef}
              class={listCls}
              onScroll={updateScrollFade}
              onMouseLeave={() => setHoverBdKey(null)}
            >
              {breakdown.entries.map((entry) => (
                <button
                  key={entry.key}
                  type="button"
                  class={`ap-bd-row${entry.isSelected ? " is-selected" : ""}${hoverBdKey === entry.key ? " is-hovered" : ""}`}
                  title={`${entry.titleLabel} · ${entry.reqCount.toLocaleString()} requests`}
                  onMouseEnter={() => setHoverBdKey(entry.key)}
                  onClick={() => {
                    modelFilter.value = entry.isSelected ? "" : entry.filterModel;
                    expandedLogUid.value = null;
                    page.value = 1;
                    void runQuery();
                  }}
                >
                  <div class="ap-bd-row-main">
                    <span class="ap-bd-row-left">
                      <span
                        class="ap-bd-dot"
                        style={{ background: entry.barColor }}
                        aria-hidden="true"
                      />
                      {!breakdown.isDrill && <ModelBrandIcon model={entry.titleLabel} size={13} />}
                      <span class="ap-bd-name">{entry.label}</span>
                    </span>
                    <span class="ap-bd-row-right ap-num">
                      <span class={`ap-bd-val${entry.displayToneCls}`}>{entry.displayVal}</span>
                      {mode !== "cache" && (
                        <span class="ap-bd-pct">{fmtSharePct(entry.share)}</span>
                      )}
                    </span>
                  </div>
                  <div class="ap-bd-row-meta ap-num">
                    {mode !== "requests" && (
                      <span>{entry.reqCount.toLocaleString()} req</span>
                    )}
                    {mode === "cache" ? (
                      <>
                        <span class="ap-sep-dot">·</span>
                        <span>{fmtSharePct(entry.tokenSharePct)} tok</span>
                      </>
                    ) : (
                      entry.hasIn && (
                        <>
                          {mode !== "requests" && <span class="ap-sep-dot">·</span>}
                          <span class={entry.cacheToneCls}>{entry.cachePct.toFixed(1)}% cache</span>
                        </>
                      )
                    )}
                    {entry.medianTpsX10 !== null && (
                      <>
                        <span class="ap-sep-dot">·</span>
                        <span>{fmtSpeed(entry.medianTpsX10, entry.est)}</span>
                      </>
                    )}
                  </div>
                  <div class="ap-bd-micro-track" aria-hidden="true">
                    <span
                      class="ap-bd-micro-fill"
                      style={{
                        width: `${entry.barPct > 0 ? Math.max(2, Math.min(100, entry.barPct)) : 0}%`,
                        background: entry.barColor,
                      }}
                    />
                  </div>
                </button>
              ))}
            </div>

            <div class="ap-bd-foot ap-num">
              <span class="ap-bd-foot-count">
                {breakdown.totalCount}{" "}
                {breakdown.isDrill
                  ? breakdown.totalCount === 1
                    ? "variant"
                    : "variants"
                  : breakdown.effectiveGroup === "family"
                    ? breakdown.totalCount === 1
                      ? "family"
                      : "families"
                    : breakdown.totalCount === 1
                      ? "model"
                      : "models"}
                {scrollFade.bot && scrollFade.below > 0 && (
                  <span class="ap-bd-more"> · ↓{scrollFade.below} more</span>
                )}
              </span>
              <span>{breakdown.totalLabel}</span>
            </div>
          </div>
        )}
      </aside>
    </div>
  );
}
