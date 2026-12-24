import { Badge, Button, Popover, SegmentedTabs } from "../kit";
import { Fragment } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import {
  TAB_COLS,
  defaultCols,
  fmtDateShort,
  fmtDur,
  fmtSpeed,
  fmtTime,
  fmtTok,
  fmtTtft,
  fmtUsd,
  serializeCols,
} from "../format";
import { AgentIcon, UiIcon } from "../icons";
import {
  agentFilter,
  colsOpen,
  compactLayout,
  expandedLogUid,
  flushPendingPayload,
  loading,
  logEndMs,
  logStartMs,
  modelFilter,
  page,
  persistPrefs,
  range,
  runQuery,
  selectedBucketKey,
  sourcesOpen,
  splitModelsBySource,
  subagentFilter,
  tab,
  visibleCols,
} from "../state";
import type { AggregateRow, DashboardPayload, DashboardTab, LogRow } from "../types";

export function DataTableCard({ payload }: { payload: DashboardPayload }) {
  const activeTab = tab.value;
  const isCompact = compactLayout.value;
  const wrapRef = useRef<HTMLDivElement>(null);
  const [hasLeft, setHasLeft] = useState(false);
  const [hasRight, setHasRight] = useState(false);

  const updateFades = () => {
    const el = wrapRef.current;
    if (!el) return;
    const max = el.scrollWidth - el.clientWidth;
    setHasLeft(el.scrollLeft > 2);
    setHasRight(max > 2 && el.scrollLeft < max - 2);
  };

  const aggRows = activeTab === "providers" ? payload.providers : payload.models;
  const totalPages = Math.max(1, Math.ceil(payload.totalRows / payload.pageSize));
  const curPage = page.value;
  const curRange = range.value;
  const curAgent = agentFilter.value;
  const curModel = modelFilter.value;
  const curSub = subagentFilter.value;
  const curBucket = selectedBucketKey.value;
  const logsLen = payload.logs.length;
  const modelsLen = payload.models.length;
  const providersLen = payload.providers.length;

  useEffect(() => {
    const el = wrapRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => updateFades());
    ro.observe(el);
    return () => ro.disconnect();
  }, [activeTab, logsLen > 0, aggRows.length > 0]);

  useEffect(() => {
    updateFades();
  }, [activeTab, curPage, logsLen, modelsLen, providersLen, visibleCols.value]);

  useEffect(() => {
    if (wrapRef.current) wrapRef.current.scrollTop = 0;
  }, [activeTab, curPage, curRange, curAgent, curModel, curSub, curBucket]);

  useEffect(() => {
    if (activeTab !== "logs" || totalPages <= 1) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      if (sourcesOpen.value || colsOpen.value || loading.value) return;
      const target = e.target as HTMLElement | null;
      if (target) {
        const tag = target.tagName;
        if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable) return;
      }
      if (e.key === "ArrowLeft" && page.value > 1) {
        e.preventDefault();
        expandedLogUid.value = null;
        page.value = Math.max(1, page.value - 1);
        void runQuery();
      } else if (e.key === "ArrowRight" && page.value < totalPages) {
        e.preventDefault();
        expandedLogUid.value = null;
        page.value = Math.min(totalPages, page.value + 1);
        void runQuery();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeTab, totalPages]);

  const logsCount = activeTab === "logs" && selectedBucketKey.value ? payload.totalRows : payload.kpi.totalRequests;
  const colDefs = TAB_COLS[activeTab];
  const visSet = visibleCols.value[activeTab];
  const activeCols = colDefs.filter((c) => visSet.has(c.id));

  const toggleCol = (id: string, locked?: boolean) => {
    if (locked) return;
    const cur = visibleCols.value;
    const nextSet = new Set(cur[activeTab]);
    if (nextSet.has(id)) nextSet.delete(id);
    else nextSet.add(id);
    const next = { ...cur, [activeTab]: nextSet };
    visibleCols.value = next;
    persistPrefs({ visibleCols: serializeCols(next) });
  };

  const resetCols = () => {
    const next = { ...visibleCols.value, [activeTab]: defaultCols(activeTab) };
    visibleCols.value = next;
    persistPrefs({ visibleCols: serializeCols(next) });
  };

  const renderLogCell = (r: LogRow, id: string) => {
    const est = r.timingTier !== 1;
    const inTot = r.freshIn + r.cacheHit + r.cacheWrite;
    const hitPct = inTot > 0 ? (r.cacheHit / inTot) * 100 : 0;
    const outTot = r.outVisible + r.outThought;
    switch (id) {
      case "time":
        return <td class="ap-dim">{payload.bucketMode === "daily" ? fmtDateShort(r.tsMs) : fmtTime(r.tsMs)}</td>;
      case "app":
        return (
          <td class="col-icon" title={`${r.agentLabel} · ${r.providerTag}`}>
            <AgentIcon slug={r.agentSlug} size={14} />
          </td>
        );
      case "provider":
        return <td class="ap-dim">{r.providerTag}</td>;
      case "model":
        return (
          <td>
            <span class="orbit-row" style={{ gap: "5px" }}>
              <span class="ap-model-name">{r.canonicalModel}</span>
              {r.isSubagent && (
                <Badge tone="accent" title={r.subagentType ? `Subagent: ${r.subagentType}` : "Subagent"}>
                  {r.subagentType ? `sub:${r.subagentType}` : "sub"}
                </Badge>
              )}
            </span>
          </td>
        );
      case "cost":
        return (
          <td class="num">
            {r.costSource === "unpriced" ? <Badge tone="warn">Unpriced</Badge> : fmtUsd(r.costMicroUsd)}
          </td>
        );
      case "freshIn":
        return <td class="num">{fmtTok(r.freshIn)}</td>;
      case "output":
        return (
          <td class="num" title={`Visible ${fmtTok(r.outVisible)} · Thinking ${fmtTok(r.outThought)}`}>
            {fmtTok(outTot)}
          </td>
        );
      case "thinking":
        return <td class="num ap-dim">{r.outThought > 0 ? fmtTok(r.outThought) : "—"}</td>;
      case "cacheHit":
        return <td class="num ap-dim">{r.cacheHit > 0 ? fmtTok(r.cacheHit) : "—"}</td>;
      case "cacheWrite":
        return <td class="num ap-dim">{r.cacheWrite > 0 ? fmtTok(r.cacheWrite) : "—"}</td>;
      case "hitRate":
        return <td class="num">{`${hitPct.toFixed(1)}%`}</td>;
      case "speed":
        return <td class="num">{fmtSpeed(r.tpsX10, est)}</td>;
      case "ttft":
        return <td class="num ap-dim">{fmtTtft(r.ttftMs, est)}</td>;
      case "totalTime":
        return <td class="num ap-dim">{fmtDur(r.durationMs)}</td>;
      default:
        return <td>—</td>;
    }
  };

  const renderAggCell = (r: AggregateRow, id: string) => {
    const est = r.estimatedSharePct >= 50;
    const costNode =
      r.unpricedCount === r.reqCount && r.costMicroUsd === 0 ? (
        <Badge tone="warn">Unpriced</Badge>
      ) : (
        fmtUsd(r.costMicroUsd)
      );
    switch (id) {
      case "source":
        return (
          <td class="col-icon">
            <span class="orbit-row" style={{ gap: "4px" }}>
              {r.sources.length === 0
                ? "—"
                : r.sources.map((src) => (
                    <span
                      key={src.slug}
                      title={`${src.label}: ${src.reqCount} reqs${src.providerTags.length ? ` (${src.providerTags.join(", ")})` : ""}`}
                      style={{ display: "inline-flex" }}
                    >
                      <AgentIcon slug={src.slug} size={14} />
                    </span>
                  ))}
            </span>
          </td>
        );
      case "app":
        return (
          <td>
            <span class="orbit-row" style={{ gap: "6px" }}>
              {r.sources[0] && <AgentIcon slug={r.sources[0].slug} size={14} />}
              <span>{r.label}</span>
            </span>
          </td>
        );
      case "model":
        return (
          <td>
            <span class="ap-model-name">{r.label}</span>
          </td>
        );
      case "reqs":
        return <td class="num">{r.reqCount.toLocaleString()}</td>;
      case "tokens":
        return <td class="num">{fmtTok(r.tokensProcessed)}</td>;
      case "freshIn":
        return <td class="num">{fmtTok(r.freshIn)}</td>;
      case "output":
        return (
          <td class="num" title={`Visible ${fmtTok(r.outVisible)} · Thinking ${fmtTok(r.outThought)}`}>
            {fmtTok(r.outVisible + r.outThought)}
          </td>
        );
      case "thinking":
        return <td class="num ap-dim">{r.outThought > 0 ? fmtTok(r.outThought) : "—"}</td>;
      case "cacheHit":
        return <td class="num ap-dim">{r.cacheHit > 0 ? fmtTok(r.cacheHit) : "—"}</td>;
      case "cacheWrite":
        return <td class="num ap-dim">{r.cacheWrite > 0 ? fmtTok(r.cacheWrite) : "—"}</td>;
      case "hitRate":
        return <td class="num">{`${r.cacheHitRatePct.toFixed(1)}%`}</td>;
      case "cost":
        return <td class="num">{costNode}</td>;
      case "speed":
        return <td class="num">{fmtSpeed(r.medianTpsX10, est)}</td>;
      case "ttft":
        return <td class="num ap-dim">{fmtTtft(r.medianTtftMs, est)}</td>;
      default:
        return <td>—</td>;
    }
  };

  return (
    <section class={`orbit-card ap-table-card${loading.value ? " ap-is-refetching" : ""}`}>
      <div class="ap-table-head">
        <SegmentedTabs<DashboardTab>
          ariaLabel="Table view"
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
                <>
                  <span title={isCompact ? "Request Logs" : undefined}>
                    {isCompact ? "Logs" : "Request Logs"}
                  </span>
                  <span class="ap-tab-count">{logsCount.toLocaleString()}</span>
                </>
              ),
            },
            {
              value: "providers",
              label: (
                <>
                  Providers<span class="ap-tab-count">{payload.providers.length}</span>
                </>
              ),
            },
            {
              value: "models",
              label: (
                <>
                  Models<span class="ap-tab-count">{payload.models.length}</span>
                </>
              ),
            },
          ]}
        />

        <div class="orbit-row" style={{ gap: "6px" }}>
          {activeTab === "logs" && selectedBucketKey.value && (
            <button
              type="button"
              class="ap-chip-clear"
              title="Clear time bucket filter"
              onClick={() => {
                selectedBucketKey.value = null;
                logStartMs.value = null;
                logEndMs.value = null;
                expandedLogUid.value = null;
                page.value = 1;
                void runQuery();
              }}
            >
              {payload.bucketMode === "hourly"
                ? `${selectedBucketKey.value}:00`
                : selectedBucketKey.value.slice(5)}
              <UiIcon kind="close" size={10} />
            </button>
          )}

          <Popover
            open={colsOpen.value}
            onOpenChange={(v) => {
              colsOpen.value = v;
              if (!v) flushPendingPayload();
            }}
            align="end"
            class="ap-cols-pop"
            trigger={
              <Button
                variant="subtle"
                iconOnly
                size="sm"
                class={colsOpen.value ? "ap-icon-btn--active" : undefined}
                title="Choose visible columns"
                aria-label="Choose visible columns"
                aria-expanded={colsOpen.value}
                onClick={() => {
                  const next = !colsOpen.value;
                  colsOpen.value = next;
                  if (!next) flushPendingPayload();
                }}
              >
                <UiIcon kind="cols" size={13} />
              </Button>
            }
          >
            <div class="ap-cols-head">
              <span class="ap-pop-title">Visible columns</span>
              <Button variant="ghost" size="sm" class="ap-cols-reset" onClick={resetCols}>
                Reset
              </Button>
            </div>
            <div class="ap-pop-stack">
              <div class="ap-pop-card">
                <div class="ap-col-grid">
                  {colDefs.map((c) => {
                    const checked = visSet.has(c.id);
                    return (
                      <button
                        key={c.id}
                        type="button"
                        class={`ap-col-item${checked ? " is-checked" : ""}`}
                        aria-pressed={checked}
                        disabled={c.locked === true}
                        onClick={() => toggleCol(c.id, c.locked)}
                      >
                        <span class="ap-col-check">
                          {checked ? <UiIcon kind="check" size={11} /> : null}
                        </span>
                        <span class="ap-col-label">{c.label}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
              {activeTab === "models" && (
                <div class="ap-pop-card ap-cols-opt-card">
                  <label class="ap-toggle-label">
                    <input
                      type="checkbox"
                      checked={splitModelsBySource.value}
                      onChange={(e) => {
                        const checked = (e.currentTarget as HTMLInputElement).checked;
                        splitModelsBySource.value = checked;
                        void runQuery({ savePrefs: { splitModelsBySource: checked } });
                      }}
                    />
                    <span>Split models by source</span>
                  </label>
                </div>
              )}
            </div>
          </Popover>
        </div>
      </div>

      {activeTab === "logs" ? (
        payload.logs.length === 0 ? (
          <div class="orbit-empty">No requests in this window.</div>
        ) : (
          <div class={`ap-table-shell${hasLeft ? " has-left" : ""}${hasRight ? " has-right" : ""}`}>
            <div ref={wrapRef} class="ap-table-wrap" onScroll={updateFades}>
              <table class="ap-table">
                <thead>
                  <tr>
                    {activeCols.map((c) => {
                      const displayLabel = isCompact && c.shortLabel ? c.shortLabel : c.label;
                      return (
                        <th
                          key={c.id}
                          class={c.num ? "num" : c.id === "app" ? "col-icon" : undefined}
                          title={isCompact && c.shortLabel ? c.label : undefined}
                        >
                          {displayLabel}
                        </th>
                      );
                    })}
                  </tr>
                </thead>
                <tbody>
                  {payload.logs.map((r) => {
                    const est = r.timingTier !== 1;
                    const outTot = r.outVisible + r.outThought;
                    const expanded = expandedLogUid.value === r.eventUid;
                    return (
                      <Fragment key={r.eventUid}>
                        <tr
                          class="data-row"
                          onClick={() => {
                            expandedLogUid.value = expanded ? null : r.eventUid;
                          }}
                        >
                          {activeCols.map((c) => renderLogCell(r, c.id))}
                        </tr>
                        {expanded && (
                          <tr key={`${r.eventUid}:detail`} class="ap-detail-row">
                            <td colSpan={activeCols.length}>
                              <div class="ap-detail-grid ap-detail-anim">
                                <div>
                                  <span class="ap-detail-k">Source:</span>
                                  {r.agentLabel} · {r.providerTag}
                                </div>
                                <div>
                                  <span class="ap-detail-k">Model:</span>
                                  {r.rawModel}
                                  {r.isSubagent
                                    ? ` (subagent${r.subagentType ? `: ${r.subagentType}` : ""})`
                                    : ""}
                                </div>
                                <div>
                                  <span class="ap-detail-k">Fresh / Cache:</span>
                                  {fmtTok(r.freshIn)} / Hit {fmtTok(r.cacheHit)}
                                  {r.cacheWrite > 0 ? ` / Write ${fmtTok(r.cacheWrite)}` : ""}
                                </div>
                                <div>
                                  <span class="ap-detail-k">Output:</span>
                                  {fmtTok(outTot)} (Vis {fmtTok(r.outVisible)} · Think {fmtTok(r.outThought)})
                                </div>
                                <div>
                                  <span class="ap-detail-k">Timing:</span>
                                  TTFT {fmtTtft(r.ttftMs, est)} · Speed {fmtSpeed(r.tpsX10, est)} · Total{" "}
                                  {fmtDur(r.durationMs)} · Tier {r.timingTier}
                                </div>
                                <div>
                                  <span class="ap-detail-k">Cost:</span>
                                  {r.costSource === "unpriced" ? "Unpriced ($0)" : fmtUsd(r.costMicroUsd)} (
                                  {r.costSource})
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
        <div class="orbit-empty">No data in this window.</div>
      ) : (
        <div class={`ap-table-shell${hasLeft ? " has-left" : ""}${hasRight ? " has-right" : ""}`}>
          <div ref={wrapRef} class="ap-table-wrap" onScroll={updateFades}>
            <table class="ap-table">
              <thead>
                <tr>
                  {activeCols.map((c) => {
                    const displayLabel = isCompact && c.shortLabel ? c.shortLabel : c.label;
                    return (
                      <th
                        key={c.id}
                        class={c.num ? "num" : activeTab === "models" && c.id === "source" ? "col-icon" : undefined}
                        title={isCompact && c.shortLabel ? c.label : undefined}
                      >
                        {displayLabel}
                      </th>
                    );
                  })}
                </tr>
              </thead>
              <tbody>
                {aggRows.map((r) => (
                  <tr
                    key={r.key}
                    class="data-row"
                    title="Click to filter Request Logs"
                    onClick={() => {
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
                    }}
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
            Page {page.value} of {totalPages} ({payload.totalRows.toLocaleString()} rows · {payload.pageSize}/page)
          </span>
          <div class="orbit-row" style={{ gap: "6px" }}>
            <Button
              variant="subtle"
              size="sm"
              disabled={page.value <= 1 || loading.value}
              onClick={() => {
                expandedLogUid.value = null;
                page.value = Math.max(1, page.value - 1);
                void runQuery();
              }}
            >
              Prev
            </Button>
            <Button
              variant="subtle"
              size="sm"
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
