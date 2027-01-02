import { Button, SegmentedTabs } from "../kit";
import { Fragment } from "preact";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import {
  TAB_COLS,
  fmtBucketRangeLabel,
  fmtDateShort,
  fmtDateTimeFull,
  fmtDur,
  fmtSpeed,
  fmtTime,
  fmtTok,
  fmtTtft,
  fmtUsdAlignedParts,
  fmtUsdRow,
  formatSourceLabel,
  formatSubagentParts,
  formatSubagentPill,
  normalizeColOrder,
  type ColDef,
} from "../format";
import { AgentIcon, ModelBrandIcon, UiIcon } from "../icons";
import {
  SUB_OPTIONS,
  cacheTone,
  toneClass,
  ttftTone,
} from "../metrics";
import {
  aggSort,
  agentFilter,
  colDragging,
  colOrder,
  colsOpen,
  expandedLogUid,
  loading,
  logsSort,
  modelFilter,
  narrowStream,
  newRowUids,
  page,
  phoneNarrow,
  runQuery,
  selectedBucketKey,
  selectedBucketLabel,
  sourcesOpen,
  splitModelsBySource,
  subagentFilter,
  tab,
  visibleCols,
} from "../state";
import type {
  AggregateRow,
  DashboardPayload,
  DashboardTab,
  LogRow,
  SortState,
  SubagentFilter,
} from "../types";
import { ColumnPopover } from "./ColumnPopover";
import { ActiveFilterChips, ModelSelect, ResetFiltersButton } from "./FilterBar";
import { LogInspector } from "./LogInspector";

function getAggSortValue(row: AggregateRow, id: string): string | number | null {
  switch (id) {
    case "app":
    case "model":
      return row.label;
    case "source":
      return row.sources.map((s) => s.label).join(",");
    case "reqs":
      return row.reqCount;
    case "tokens":
      return row.tokensProcessed;
    case "freshIn":
      return row.freshIn;
    case "output":
      return row.outVisible + row.outThought;
    case "thinking":
      return row.outThought;
    case "cacheHit":
      return row.cacheHit;
    case "cacheWrite":
      return row.cacheWrite;
    case "hitRate":
      return row.cacheHitRatePct;
    case "cost":
      return row.costMicroUsd;
    case "speed":
      return row.medianTpsX10;
    case "ttft":
      return row.medianTtftMs;
    default:
      return null;
  }
}

export function DataTableCard({ payload }: { payload: DashboardPayload }) {
  const activeTab = tab.value;
  const isStream = narrowStream.value;
  const isPhone = phoneNarrow.value;
  const wrapRef = useRef<HTMLDivElement>(null);
  const tableRef = useRef<HTMLTableElement>(null);
  const stickyTrackRef = useRef<HTMLDivElement>(null);
  const [hasLeft, setHasLeft] = useState(false);
  const [hasRight, setHasRight] = useState(false);
  const [colWidths, setColWidths] = useState<number[]>([]);

  const activeSessionId = useMemo(() => {
    const uid = expandedLogUid.value;
    if (!uid || activeTab !== "logs") return null;
    const hit = payload.logs.find((r) => r.eventUid === uid);
    return hit && hit.sessionId ? hit.sessionId : null;
  }, [expandedLogUid.value, activeTab, payload.logs]);

  const syncStickyHeader = () => {
    const el = wrapRef.current;
    if (stickyTrackRef.current && el) {
      stickyTrackRef.current.style.transform = `translateX(${-el.scrollLeft}px)`;
    }
  };

  const measureColWidths = () => {
    const tbl = tableRef.current;
    if (!tbl) return;
    const ths = Array.from(tbl.querySelectorAll<HTMLTableCellElement>("thead th"));
    if (ths.length === 0) return;
    setColWidths(ths.map((th) => th.getBoundingClientRect().width));
  };

  const updateFades = () => {
    const el = wrapRef.current;
    if (!el) return;
    el.style.setProperty("--ap-viewport-w", `${el.clientWidth}px`);
    const max = el.scrollWidth - el.clientWidth;
    setHasLeft(el.scrollLeft > 2);
    setHasRight(max > 2 && el.scrollLeft < max - 2);
    syncStickyHeader();
  };

  const currentSort: SortState =
    activeTab === "logs" ? logsSort.value : aggSort.value[activeTab];

  const rawAggRows = activeTab === "providers" ? payload.providers : payload.models;
  const aggRows = useMemo(() => {
    if (activeTab === "logs") return rawAggRows;
    const st = aggSort.value[activeTab];
    if (!st.by) return rawAggRows;
    const sortCol = st.by;
    const mul = st.dir === "asc" ? 1 : -1;
    return [...rawAggRows].sort((a, b) => {
      const va = getAggSortValue(a, sortCol);
      const vb = getAggSortValue(b, sortCol);
      if (va === null && vb === null) return b.costMicroUsd - a.costMicroUsd;
      if (va === null) return 1;
      if (vb === null) return -1;
      let cmp = 0;
      if (typeof va === "string" && typeof vb === "string") {
        cmp = va.localeCompare(vb) * mul;
      } else {
        cmp = ((va as number) - (vb as number)) * mul;
      }
      if (cmp !== 0) return cmp;
      return b.costMicroUsd - a.costMicroUsd;
    });
  }, [activeTab, rawAggRows, aggSort.value]);

  const maxAggCost = useMemo(
    () => (activeTab === "logs" ? 0 : aggRows.reduce((m, r) => Math.max(m, r.costMicroUsd), 0)),
    [activeTab, aggRows],
  );

  const maxAggTok = useMemo(
    () => (activeTab === "logs" ? 0 : aggRows.reduce((m, r) => Math.max(m, r.tokensProcessed), 0)),
    [activeTab, aggRows],
  );

  const totalPages = Math.max(1, Math.ceil(payload.totalRows / payload.pageSize));
  const curPage = page.value;
  const logsLen = payload.logs.length;

  useEffect(() => {
    if (isStream) return;
    const el = wrapRef.current;
    if (!el) return;
    updateFades();
    measureColWidths();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => {
      updateFades();
      measureColWidths();
    });
    ro.observe(el);
    if (tableRef.current) ro.observe(tableRef.current);
    return () => ro.disconnect();
  }, [isStream, activeTab, logsLen > 0, aggRows.length > 0]);

  useEffect(() => {
    if (!isStream) {
      updateFades();
      window.requestAnimationFrame(measureColWidths);
    }
  }, [isStream, activeTab, curPage, logsLen, visibleCols.value, colOrder.value, expandedLogUid.value]);

  useEffect(() => {
    if (activeTab !== "logs") return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
      if (sourcesOpen.value || colsOpen.value || loading.value) return;
      const target = e.target as HTMLElement | null;
      if (target) {
        const tag = target.tagName;
        if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable) return;
      }
      if ((e.key === "ArrowLeft" || e.key === "[") && totalPages > 1 && page.value > 1) {
        e.preventDefault();
        expandedLogUid.value = null;
        page.value = Math.max(1, page.value - 1);
        void runQuery();
      } else if ((e.key === "ArrowRight" || e.key === "]") && totalPages > 1 && page.value < totalPages) {
        e.preventDefault();
        expandedLogUid.value = null;
        page.value = Math.min(totalPages, page.value + 1);
        void runQuery();
      } else if ((e.key === "ArrowUp" || e.key === "ArrowDown") && payload.logs.length > 0) {
        const idx =
          expandedLogUid.value !== null
            ? payload.logs.findIndex((r) => r.eventUid === expandedLogUid.value)
            : -1;
        const nextIdx =
          idx === -1
            ? e.key === "ArrowDown"
              ? 0
              : payload.logs.length - 1
            : e.key === "ArrowUp"
              ? idx - 1
              : idx + 1;
        if (nextIdx >= 0 && nextIdx < payload.logs.length) {
          e.preventDefault();
          const nextUid = payload.logs[nextIdx].eventUid;
          expandedLogUid.value = nextUid;
          window.requestAnimationFrame(() => {
            const row = document.querySelector(`[data-uid="${CSS.escape(nextUid)}"]`);
            if (row && "scrollIntoView" in row) {
              (row as HTMLElement).scrollIntoView({ block: "nearest" });
            }
          });
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeTab, totalPages, payload.logs]);

  const logsCount =
    activeTab === "logs" && selectedBucketKey.value ? payload.totalRows : payload.kpi.totalRequests;
  const defMap = useMemo(() => {
    const map = new Map<string, ColDef>();
    for (const c of TAB_COLS[activeTab]) map.set(c.id, c);
    return map;
  }, [activeTab]);

  const orderedIds = normalizeColOrder(activeTab, colOrder.value[activeTab]);
  const orderedColDefs = orderedIds.map((id) => defMap.get(id)).filter((c): c is ColDef => Boolean(c));
  const visSet = visibleCols.value[activeTab];
  const activeCols = orderedColDefs.filter((c) => visSet.has(c.id));

  const handleSortClick = (colId: string) => {
    if (activeTab === "logs") {
      const cur = logsSort.value;
      const next: SortState =
        colId === "time"
          ? cur.by === "time" && cur.dir === "asc"
            ? { by: null, dir: "desc" }
            : { by: "time", dir: "asc" }
          : cur.by !== colId
            ? { by: colId, dir: "desc" }
            : cur.dir === "desc"
              ? { by: colId, dir: "asc" }
              : { by: null, dir: "desc" };
      logsSort.value = next;
      expandedLogUid.value = null;
      page.value = 1;
      void runQuery();
    } else {
      const cur = aggSort.value[activeTab];
      const next: SortState =
        colId === "cost"
          ? cur.by === "cost" && cur.dir === "asc"
            ? { by: null, dir: "desc" }
            : { by: "cost", dir: "asc" }
          : cur.by !== colId
            ? { by: colId, dir: "desc" }
            : cur.dir === "desc"
              ? { by: colId, dir: "asc" }
              : { by: null, dir: "desc" };
      aggSort.value = { ...aggSort.value, [activeTab]: next };
    }
  };

  const renderTh = (c: ColDef) => {
    const isIconCol = activeTab === "models" && c.id === "source";
    const isSorted = currentSort.by === c.id;
    const classes = [
      "ap-th",
      c.num ? "num" : isIconCol ? "col-icon" : c.id === "model" ? "col-model" : c.id === "app" ? "col-app" : "",
      isSorted ? "is-sorted" : "",
    ]
      .filter(Boolean)
      .join(" ");

    return (
      <th
        key={c.id}
        class={classes}
        title="Sort"
        aria-sort={isSorted ? (currentSort.dir === "asc" ? "ascending" : "descending") : "none"}
        onClick={() => handleSortClick(c.id)}
      >
        <span class={`ap-th-inner${c.num ? " is-num" : isIconCol ? " is-center" : ""}`}>
          <span>{c.label}</span>
          {isSorted && (
            <UiIcon
              kind={currentSort.dir === "asc" ? "sortAsc" : "sortDesc"}
              size={10}
              class="ap-th-sort-icon"
            />
          )}
        </span>
      </th>
    );
  };

  const renderLogCell = (r: LogRow, id: string) => {
    const est = r.timingTier !== 1;
    const inTot = r.freshIn + r.cacheHit + r.cacheWrite;
    const hitPct = inTot > 0 ? (r.cacheHit / inTot) * 100 : 0;
    const outTot = r.outVisible + r.outThought;
    switch (id) {
      case "time":
        return (
          <td class="ap-cell-dim" title={fmtDateTimeFull(r.tsMs)}>
            {payload.bucketMode === "daily" ? fmtDateShort(r.tsMs) : fmtTime(r.tsMs)}
          </td>
        );
      case "app":
        return (
          <td class="col-app" title={formatSourceLabel(r.agentLabel, r.providerTag)}>
            <span class="ap-app-cell">
              <AgentIcon slug={r.agentSlug} size={13} />
              <span class="ap-app-name">{r.agentLabel}</span>
            </span>
          </td>
        );
      case "model": {
        const sub = r.isSubagent ? formatSubagentParts(r.subagentType) : null;
        return (
          <td class="col-model">
            <span class="ap-model-cell">
              <ModelBrandIcon model={r.canonicalModel} size={13} />
              <span class="ap-model-name" title={r.canonicalModel}>
                {r.canonicalModel}
              </span>
              {sub && (
                <span
                  class={`ap-sub-tag${sub.role ? "" : " is-solo"}`}
                  title={formatSubagentPill(r.subagentType)}
                >
                  <span class="ap-sub-prefix">sub</span>
                  {sub.role && (
                    <>
                      <span class="ap-sub-colon">:</span>
                      <span class="ap-sub-role">{sub.role}</span>
                    </>
                  )}
                </span>
              )}
            </span>
          </td>
        );
      }
      case "cost": {
        const isUnp = r.costSource === "unpriced";
        const parts = fmtUsdAlignedParts(r.costMicroUsd, isUnp);
        return (
          <td class={`num ${isUnp ? "ap-tone-warn" : "ap-cell-dim"}`}>
            {parts.main}
            {parts.pad && <span class="ap-usd-pad">{parts.pad}</span>}
          </td>
        );
      }
      case "freshIn":
        return <td class="num ap-cell-dim">{fmtTok(r.freshIn)}</td>;
      case "output":
        return (
          <td class="num ap-cell-dim" title={`Output ${fmtTok(r.outVisible)} · Thinking ${fmtTok(r.outThought)}`}>
            {fmtTok(outTot)}
          </td>
        );
      case "thinking":
        return <td class="num ap-cell-dim">{r.outThought > 0 ? fmtTok(r.outThought) : "—"}</td>;
      case "cacheHit":
        return <td class="num ap-cell-dim">{r.cacheHit > 0 ? fmtTok(r.cacheHit) : "—"}</td>;
      case "cacheWrite":
        return <td class="num ap-cell-dim">{r.cacheWrite > 0 ? fmtTok(r.cacheWrite) : "—"}</td>;
      case "hitRate":
        return (
          <td class={`num ap-cell-focus${toneClass(cacheTone(hitPct, inTot))}`}>
            {inTot > 0 ? `${hitPct.toFixed(1)}%` : "—"}
          </td>
        );
      case "speed":
        return (
          <td class="num ap-cell-focus">
            {fmtSpeed(r.tpsX10, est)}
          </td>
        );
      case "ttft":
        return <td class={`num ap-cell-focus${toneClass(ttftTone(r.ttftMs), est)}`}>{fmtTtft(r.ttftMs, est)}</td>;
      case "totalTime":
        return <td class="num ap-cell-dim">{fmtDur(r.durationMs)}</td>;
      default:
        return <td>—</td>;
    }
  };

  const renderAggCell = (r: AggregateRow, id: string) => {
    const est = r.estimatedSharePct >= 50;
    const isUnpricedAll = r.unpricedCount === r.reqCount && r.costMicroUsd === 0;
    const inTot = r.freshIn + r.cacheHit + r.cacheWrite;
    const sharePct =
      maxAggCost > 0
        ? (r.costMicroUsd / maxAggCost) * 100
        : maxAggTok > 0
          ? (r.tokensProcessed / maxAggTok) * 100
          : 0;
    switch (id) {
      case "source":
        return (
          <td class="col-icon">
            <span class="ap-row" style={{ gap: "4px" }}>
              {r.sources.length === 0
                ? "—"
                : r.sources.map((src) => (
                    <span
                      key={src.slug}
                      title={`${src.label}: ${src.reqCount} requests`}
                      style={{ display: "inline-flex" }}
                    >
                      <AgentIcon slug={src.slug} size={13} />
                    </span>
                  ))}
            </span>
          </td>
        );
      case "app":
        return (
          <td class="col-app">
            <span class="ap-app-cell">
              {r.sources[0] && <AgentIcon slug={r.sources[0].slug} size={13} />}
              <span class="ap-model-name">{r.label}</span>
            </span>
          </td>
        );
      case "model":
        return (
          <td class="col-model">
            <span class="ap-model-cell">
              <ModelBrandIcon model={r.label} size={13} />
              <span class="ap-model-name" title={r.label}>
                {r.label}
              </span>
            </span>
          </td>
        );
      case "reqs":
        return <td class="num">{r.reqCount.toLocaleString()}</td>;
      case "tokens":
        return <td class="num">{fmtTok(r.tokensProcessed)}</td>;
      case "freshIn":
        return <td class="num ap-cell-dim">{fmtTok(r.freshIn)}</td>;
      case "output":
        return <td class="num ap-cell-dim">{fmtTok(r.outVisible + r.outThought)}</td>;
      case "thinking":
        return <td class="num ap-cell-dim">{r.outThought > 0 ? fmtTok(r.outThought) : "—"}</td>;
      case "cacheHit":
        return <td class="num ap-cell-dim">{r.cacheHit > 0 ? fmtTok(r.cacheHit) : "—"}</td>;
      case "cacheWrite":
        return <td class="num ap-cell-dim">{r.cacheWrite > 0 ? fmtTok(r.cacheWrite) : "—"}</td>;
      case "hitRate":
        return (
          <td class={`num${toneClass(cacheTone(r.cacheHitRatePct, inTot))}`}>
            {inTot > 0 ? `${r.cacheHitRatePct.toFixed(1)}%` : "—"}
          </td>
        );
      case "cost":
        return (
          <td class={`num ${isUnpricedAll ? "ap-tone-warn" : "ap-cell-strong"}`}>
            <span class="ap-cost-share-wrap">
              <span>{fmtUsdRow(r.costMicroUsd, isUnpricedAll)}</span>
              {sharePct > 0 && (
                <span class="ap-row-share-track" aria-hidden="true">
                  <span
                    class="ap-row-share-fill"
                    style={{ width: `${Math.min(100, Math.max(3, sharePct))}%` }}
                  />
                </span>
              )}
            </span>
          </td>
        );
      case "speed":
        return (
          <td class="num">
            {fmtSpeed(r.medianTpsX10, est)}
          </td>
        );
      case "ttft":
        return <td class={`num ap-cell-dim${toneClass(ttftTone(r.medianTtftMs), est)}`}>{fmtTtft(r.medianTtftMs, est)}</td>;
      default:
        return <td>—</td>;
    }
  };

  const bucketBadgeLabel =
    selectedBucketLabel.value ??
    (selectedBucketKey.value
      ? fmtBucketRangeLabel(selectedBucketKey.value, payload.bucketMode)
      : null);

  const onAggClick = (r: AggregateRow) => {
    if (activeTab === "providers" && r.sources[0]) {
      agentFilter.value = r.sources[0].slug;
    } else {
      modelFilter.value = r.label;
      if (splitModelsBySource.value && r.sources[0]) {
        agentFilter.value = r.sources[0].slug;
      }
    }
    tab.value = "logs";
    expandedLogUid.value = null;
    page.value = 1;
    void runQuery();
  };

  const scopeTabs = (
    <SegmentedTabs<SubagentFilter>
      ariaLabel="Scope"
      class="ap-mini-tabs"
      value={subagentFilter.value}
      onChange={(next) => {
        subagentFilter.value = next;
        expandedLogUid.value = null;
        page.value = 1;
        void runQuery({ savePrefs: { subagentFilter: next } });
      }}
      options={SUB_OPTIONS}
    />
  );

  const renderStickyHead = () => {
    if (colWidths.length !== activeCols.length) return null;
    const totalW = colWidths.reduce((s, w) => s + w, 0);
    return (
      <div class="ap-sticky-head-clip" aria-hidden="false">
        <div ref={stickyTrackRef} class="ap-sticky-head-track" style={{ width: `${totalW}px` }}>
          <table class="ap-table ap-sticky-table" style={{ width: `${totalW}px` }}>
            <colgroup>
              {colWidths.map((w, i) => (
                <col key={activeCols[i].id} style={{ width: `${w}px` }} />
              ))}
            </colgroup>
            <thead>
              <tr>{activeCols.map((c) => renderTh(c))}</tr>
            </thead>
          </table>
        </div>
      </div>
    );
  };

  return (
    <section
      class={`ap-card ap-explorer${loading.value ? " ap-is-refetching" : ""}${colDragging.value ? " ap-is-col-dragging" : ""}`}
    >
      <div class="ap-explorer-head">
        <SegmentedTabs<DashboardTab>
          ariaLabel="View"
          class="ap-mini-tabs"
          value={activeTab}
          onChange={(next) => {
            tab.value = next;
            if (next === "logs") page.value = 1;
            expandedLogUid.value = null;
            colsOpen.value = false;
            void runQuery();
          }}
          options={[
            {
              value: "logs",
              label: (
                <span class="ap-tab-lbl">
                  <span>Logs</span>
                  <span class="ap-tab-cnt ap-num">{logsCount.toLocaleString()}</span>
                </span>
              ),
            },
            {
              value: "providers",
              label: (
                <span class="ap-tab-lbl">
                  <span>Providers</span>
                  <span class="ap-tab-cnt ap-num">{payload.providers.length}</span>
                </span>
              ),
            },
            {
              value: "models",
              label: (
                <span class="ap-tab-lbl">
                  <span>Models</span>
                  <span class="ap-tab-cnt ap-num">{payload.models.length}</span>
                </span>
              ),
            },
          ]}
        />

        <div class="ap-explorer-tools">
          {!isStream && (
            <>
              <ActiveFilterChips bucketLabel={activeTab === "logs" ? bucketBadgeLabel : null} />
              <ModelSelect payload={payload} align="end" />
              <ResetFiltersButton />
              {scopeTabs}
              <ColumnPopover
                activeTab={activeTab}
                orderedColDefs={orderedColDefs}
                visSet={visSet}
              />
            </>
          )}
        </div>
      </div>

      {/* Narrow (<900px): [Model] (+ [All/Main/Sub] on <520px) [Reset] + wrapped chips */}
      {isStream && (
        <div class="ap-stream-subbar">
          <ModelSelect payload={payload} align="start" />
          {isPhone && scopeTabs}
          <ResetFiltersButton />
          <ActiveFilterChips bucketLabel={activeTab === "logs" ? bucketBadgeLabel : null} />
        </div>
      )}

      {/* Dual-Mode Data Content */}
      {isStream ? (
        activeTab === "logs" ? (
          payload.logs.length === 0 ? (
            <div class="ap-empty">No requests in this window.</div>
          ) : (
            <div class="ap-stream-list">
              {payload.logs.map((r) => {
                const expanded = expandedLogUid.value === r.eventUid;
                const isFresh = newRowUids.value.has(r.eventUid);
                const est = r.timingTier !== 1;
                const inTot = r.freshIn + r.cacheHit + r.cacheWrite;
                const outTot = r.outVisible + r.outThought;
                const totTok = inTot + outTot;
                const hitPct = inTot > 0 ? (r.cacheHit / inTot) * 100 : 0;
                const sub = r.isSubagent ? formatSubagentParts(r.subagentType) : null;
                const isDim = Boolean(activeSessionId && !expanded && r.sessionId !== activeSessionId);
                return (
                  <div
                    key={r.eventUid}
                    data-uid={r.eventUid}
                    class={`ap-stream-item${expanded ? " is-expanded" : ""}${isFresh ? " is-new" : ""}${isDim ? " is-session-dim" : ""}`}
                  >
                    <div class="ap-stream-clip">
                      <button
                        type="button"
                        class="ap-stream-row"
                        onClick={() => {
                          expandedLogUid.value = expanded ? null : r.eventUid;
                        }}
                      >
                        <div class="ap-stream-main">
                          <div class="ap-stream-top">
                            <span class="ap-stream-model-wrap">
                              <AgentIcon slug={r.agentSlug} size={13} />
                              <ModelBrandIcon model={r.canonicalModel} size={13} />
                              <span class="ap-stream-model">{r.canonicalModel}</span>
                              {sub && (
                                <span
                                  class={`ap-sub-tag${sub.role ? "" : " is-solo"}`}
                                  title={formatSubagentPill(r.subagentType)}
                                >
                                  <span class="ap-sub-prefix">sub</span>
                                  {sub.role && (
                                    <>
                                      <span class="ap-sub-colon">:</span>
                                      <span class="ap-sub-role">{sub.role}</span>
                                    </>
                                  )}
                                </span>
                              )}
                            </span>
                          </div>
                          <div class="ap-stream-meta ap-num">
                            <span title={fmtDateTimeFull(r.tsMs)}>
                              {payload.bucketMode === "daily" ? fmtDateShort(r.tsMs) : fmtTime(r.tsMs)}
                            </span>
                            {r.durationMs !== null && (
                              <>
                                <span class="ap-sep-dot">·</span>
                                <span title="Total duration">{fmtDur(r.durationMs)}</span>
                              </>
                            )}
                            {totTok > 0 && (
                              <>
                                <span class="ap-sep-dot">·</span>
                                <span title="Total tokens">{fmtTok(totTok)}</span>
                              </>
                            )}
                            <span class="ap-sep-dot">·</span>
                            <span
                              title="Cost"
                              class={r.costSource === "unpriced" ? "ap-tone-warn" : undefined}
                            >
                              {fmtUsdRow(r.costMicroUsd, r.costSource === "unpriced")}
                            </span>
                          </div>
                        </div>
                        <div class="ap-stream-perf ap-num">
                          <span
                            class={`ap-stream-tps${r.tpsX10 === null ? " is-empty" : ""}`}
                          >
                            {fmtSpeed(r.tpsX10, est)}
                          </span>
                          <span class="ap-stream-perf-sub">
                            {inTot > 0 && (
                              <>
                                <span
                                  title="Cache hit rate"
                                  class={`ap-stream-cache${toneClass(cacheTone(hitPct, inTot))}`}
                                >
                                  {hitPct.toFixed(1)}%
                                </span>
                                <span class="ap-sep-dot">·</span>
                              </>
                            )}
                            <span
                              title="First token (TTFT)"
                              class={`ap-stream-ttft${toneClass(ttftTone(r.ttftMs), est)}`}
                            >
                              {fmtTtft(r.ttftMs, est)}
                            </span>
                          </span>
                        </div>
                      </button>
                      {expanded && (
                        <div class="ap-stream-inspector">
                          <div class="ap-inspector-shell">
                            <LogInspector row={r} isStream />
                          </div>
                        </div>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )
        ) : aggRows.length === 0 ? (
          <div class="ap-empty">No data in this window.</div>
        ) : (
          <div class="ap-stream-list">
            {aggRows.map((r) => {
              const est = r.estimatedSharePct >= 50;
              const isUnpricedAll = r.unpricedCount === r.reqCount && r.costMicroUsd === 0;
              const inTot = r.freshIn + r.cacheHit + r.cacheWrite;
              const sharePct =
                maxAggCost > 0
                  ? (r.costMicroUsd / maxAggCost) * 100
                  : maxAggTok > 0
                    ? (r.tokensProcessed / maxAggTok) * 100
                    : 0;
              return (
                <button
                  key={r.key}
                  type="button"
                  class="ap-stream-item ap-stream-row ap-stream-row--agg"
                  onClick={() => onAggClick(r)}
                >
                  <div class="ap-stream-top">
                    <span class="ap-stream-model-wrap">
                      {activeTab === "providers"
                        ? r.sources[0] && <AgentIcon slug={r.sources[0].slug} size={14} />
                        : <ModelBrandIcon model={r.label} size={13} />}
                      <span class="ap-stream-model">{r.label}</span>
                    </span>
                    <span class={`ap-stream-cost ap-num${isUnpricedAll ? " ap-tone-warn" : ""}`}>
                      {fmtUsdRow(r.costMicroUsd, isUnpricedAll)}
                    </span>
                  </div>
                  <div class="ap-stream-meta ap-num">
                    <span>{r.reqCount.toLocaleString()} requests</span>
                    <span class="ap-sep-dot">·</span>
                    <span>{fmtTok(r.tokensProcessed)} tokens</span>
                    {inTot > 0 && (
                      <>
                        <span class="ap-sep-dot">·</span>
                        <span class={toneClass(cacheTone(r.cacheHitRatePct, inTot))}>
                          {r.cacheHitRatePct.toFixed(1)}% cache
                        </span>
                      </>
                    )}
                    {r.medianTpsX10 !== null && (
                      <>
                        <span class="ap-sep-dot">·</span>
                        <span>{fmtSpeed(r.medianTpsX10, est)}</span>
                      </>
                    )}
                  </div>
                  {sharePct > 0 && (
                    <div class="ap-stream-share-track" aria-hidden="true">
                      <span
                        class="ap-stream-share-fill"
                        style={{ width: `${Math.min(100, Math.max(2, sharePct))}%` }}
                      />
                    </div>
                  )}
                </button>
              );
            })}
          </div>
        )
      ) : activeTab === "logs" ? (
        payload.logs.length === 0 ? (
          <div class="ap-empty">No requests in this window.</div>
        ) : (
          <div class={`ap-table-shell${hasLeft ? " has-left" : ""}${hasRight ? " has-right" : ""}`}>
            {renderStickyHead()}
            <div ref={wrapRef} class="ap-table-wrap" onScroll={updateFades}>
              <table ref={tableRef} class="ap-table">
                <thead>
                  <tr>{activeCols.map((c) => renderTh(c))}</tr>
                </thead>
                <tbody>
                  {payload.logs.map((r) => {
                    const expanded = expandedLogUid.value === r.eventUid;
                    const isFresh = newRowUids.value.has(r.eventUid);
                    const isDim = Boolean(activeSessionId && !expanded && r.sessionId !== activeSessionId);
                    return (
                      <Fragment key={r.eventUid}>
                        <tr
                          data-uid={r.eventUid}
                          class={`data-row${expanded ? " is-expanded" : ""}${isFresh ? " is-new" : ""}${isDim ? " is-session-dim" : ""}`}
                          onClick={() => {
                            expandedLogUid.value = expanded ? null : r.eventUid;
                          }}
                        >
                          {activeCols.map((c) => renderLogCell(r, c.id))}
                        </tr>
                        {expanded && (
                          <tr key={`${r.eventUid}:detail`} class="ap-detail-row">
                            <td colSpan={activeCols.length}>
                              <div class="ap-inspector-viewport">
                                <div class="ap-inspector-shell">
                                  <LogInspector row={r} isStream={false} />
                                </div>
                              </div>
                            </td>
                          </tr>
                        )}
                      </Fragment>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </div>
        )
      ) : aggRows.length === 0 ? (
        <div class="ap-empty">No data in this window.</div>
      ) : (
        <div class={`ap-table-shell${hasLeft ? " has-left" : ""}${hasRight ? " has-right" : ""}`}>
          {renderStickyHead()}
          <div ref={wrapRef} class="ap-table-wrap" onScroll={updateFades}>
            <table ref={tableRef} class="ap-table">
              <thead>
                <tr>{activeCols.map((c) => renderTh(c))}</tr>
              </thead>
              <tbody>
                {aggRows.map((r) => (
                  <tr
                    key={r.key}
                    class="data-row"
                    title="Filter logs"
                    onClick={() => onAggClick(r)}
                  >
                    {activeCols.map((c) => renderAggCell(r, c.id))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}

      {activeTab === "logs" && payload.totalRows > payload.pageSize && (
        <div class="ap-pager">
          <span class="ap-num">
            Page {page.value} / {totalPages} · {payload.totalRows.toLocaleString()} rows
          </span>
          <div class="ap-row" style={{ gap: "4px" }}>
            <Button
              variant="subtle"
              size="sm"
              class="ap-pager-btn"
              disabled={page.value <= 1 || loading.value}
              onClick={() => {
                expandedLogUid.value = null;
                page.value = Math.max(1, page.value - 1);
                void runQuery();
              }}
            >
              Previous
            </Button>
            <Button
              variant="subtle"
              size="sm"
              class="ap-pager-btn"
              disabled={page.value >= totalPages || loading.value}
              onClick={() => {
                expandedLogUid.value = null;
                page.value = Math.min(totalPages, page.value + 1);
                void runQuery();
              }}
            >
              Next
            </Button>
          </div>
        </div>
      )}
    </section>
  );
}
