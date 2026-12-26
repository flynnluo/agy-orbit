import { Badge, Button, Popover, SegmentedTabs, pushToast } from "../kit";
import { Fragment } from "preact";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import {
  TAB_COLS,
  defaultColOrder,
  defaultCols,
  fmtDateShort,
  fmtDateTimeFull,
  fmtDur,
  fmtSpeed,
  fmtTime,
  fmtTok,
  fmtTtft,
  fmtUsd,
  fmtUsdDetail,
  formatSourceLabel,
  formatSubagentPill,
  formatTimingTier,
  normalizeColOrder,
  reorderColIds,
  serializeColOrder,
  serializeCols,
  shortSessionId,
  type ColDef,
} from "../format";
import { AgentIcon, UiIcon } from "../icons";
import {
  aggSort,
  agentFilter,
  chartCollapsed,
  colDragging,
  colOrder,
  colsOpen,
  compactLayout,
  expandedLogUid,
  flushPendingPayload,
  loading,
  logEndMs,
  logStartMs,
  logsSort,
  modelFilter,
  page,
  persistPrefs,
  range,
  runQuery,
  selectedBucketKey,
  sessionFilter,
  sourcesOpen,
  splitModelsBySource,
  subagentFilter,
  tab,
  visibleCols,
} from "../state";
import type { AggregateRow, DashboardPayload, DashboardTab, LogRow, SortState } from "../types";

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

function ordersEqual(a: string[], b: string[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

function copyText(text: string): void {
  const fallback = () => {
    try {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.setAttribute("readonly", "");
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      const ok = document.execCommand("copy");
      ta.remove();
      if (ok) pushToast("Copied session ID", "ok", 1600);
      else pushToast("Failed to copy session ID", "err", 2200);
    } catch {
      pushToast("Failed to copy session ID", "err", 2200);
    }
  };
  if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
    navigator.clipboard.writeText(text).then(
      () => pushToast("Copied session ID", "ok", 1600),
      () => fallback(),
    );
  } else {
    fallback();
  }
}

export function DataTableCard({ payload }: { payload: DashboardPayload }) {
  const activeTab = tab.value;
  const isCompact = compactLayout.value;
  const wrapRef = useRef<HTMLDivElement>(null);
  const popListRef = useRef<HTMLDivElement>(null);
  const thumbYRef = useRef<HTMLDivElement>(null);
  const thumbXRef = useRef<HTMLDivElement>(null);
  const [hasLeft, setHasLeft] = useState(false);
  const [hasRight, setHasRight] = useState(false);
  const [draggingColId, setDraggingColId] = useState<string | null>(null);

  const suppressPopClickRef = useRef(false);
  const cleanupDragRef = useRef<(() => void) | null>(null);
  const lastScrollRef = useRef({ left: 0, top: 0 });
  const scrollTimersRef = useRef<{ x: number | null; y: number | null }>({ x: null, y: null });
  const chartExtraRef = useRef(0);

  const syncChartSnap = () => {
    const el = wrapRef.current;
    const body = el?.closest<HTMLElement>(".ap-body");
    if (!body) return;
    if (!el || chartCollapsed.value) {
      if (chartExtraRef.current !== 0) {
        chartExtraRef.current = 0;
        body.style.setProperty("--ap-chart-extra", "0px");
      }
      return;
    }
    if (el.scrollHeight <= el.clientHeight + 2) return;
    const thead = el.querySelector<HTMLElement>("thead");
    const firstRow = el.querySelector<HTMLElement>("tbody tr.data-row");
    if (!thead || !firstRow) return;
    const headH = thead.offsetHeight;
    const rowH = firstRow.offsetHeight;
    if (rowH < 20) return;
    const naturalH = el.clientHeight + chartExtraRef.current;
    const avail = naturalH - headH;
    if (avail < rowH) {
      if (chartExtraRef.current !== 0) {
        chartExtraRef.current = 0;
        body.style.setProperty("--ap-chart-extra", "0px");
      }
      return;
    }
    const nextExtra = (avail + 1) % rowH;
    if (nextExtra !== chartExtraRef.current) {
      chartExtraRef.current = nextExtra;
      body.style.setProperty("--ap-chart-extra", `${nextExtra}px`);
    }
  };

  const updateFades = () => {
    const el = wrapRef.current;
    if (!el) return;
    el.style.setProperty("--ap-viewport-w", `${el.clientWidth}px`);
    const max = el.scrollWidth - el.clientWidth;
    setHasLeft(el.scrollLeft > 2);
    setHasRight(max > 2 && el.scrollLeft < max - 2);
  };

  const onTableScroll = () => {
    updateFades();
    const el = wrapRef.current;
    if (!el) return;
    const dx = Math.abs(el.scrollLeft - lastScrollRef.current.left);
    const dy = Math.abs(el.scrollTop - lastScrollRef.current.top);
    lastScrollRef.current = { left: el.scrollLeft, top: el.scrollTop };
    const pad = 4;
    if (dx > 0.5 && el.scrollWidth > el.clientWidth + 2) {
      const thumbX = thumbXRef.current;
      if (thumbX) {
        const trackW = Math.max(0, el.clientWidth - pad * 2);
        const thumbW = Math.max(28, Math.min(trackW, Math.round((el.clientWidth / el.scrollWidth) * trackW)));
        const maxX = el.scrollWidth - el.clientWidth;
        const offsetX = pad + Math.round((el.scrollLeft / maxX) * Math.max(0, trackW - thumbW));
        thumbX.style.width = `${thumbW}px`;
        thumbX.style.transform = `translateX(${offsetX}px)`;
        thumbX.classList.add("is-visible");
        if (scrollTimersRef.current.x !== null) window.clearTimeout(scrollTimersRef.current.x);
        scrollTimersRef.current.x = window.setTimeout(() => {
          thumbX.classList.remove("is-visible");
          scrollTimersRef.current.x = null;
        }, 700);
      }
    }
    if (dy > 0.5 && el.scrollHeight > el.clientHeight + 2) {
      const thumbY = thumbYRef.current;
      if (thumbY) {
        const trackH = Math.max(0, el.clientHeight - pad * 2);
        const thumbH = Math.max(24, Math.min(trackH, Math.round((el.clientHeight / el.scrollHeight) * trackH)));
        const maxY = el.scrollHeight - el.clientHeight;
        const offsetY = pad + Math.round((el.scrollTop / maxY) * Math.max(0, trackH - thumbH));
        thumbY.style.height = `${thumbH}px`;
        thumbY.style.transform = `translateY(${offsetY}px)`;
        thumbY.classList.add("is-visible");
        if (scrollTimersRef.current.y !== null) window.clearTimeout(scrollTimersRef.current.y);
        scrollTimersRef.current.y = window.setTimeout(() => {
          thumbY.classList.remove("is-visible");
          scrollTimersRef.current.y = null;
        }, 700);
      }
    }
  };

  useEffect(() => {
    return () => {
      cleanupDragRef.current?.();
      colDragging.value = false;
      if (scrollTimersRef.current.x !== null) window.clearTimeout(scrollTimersRef.current.x);
      if (scrollTimersRef.current.y !== null) window.clearTimeout(scrollTimersRef.current.y);
    };
  }, []);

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

  const totalPages = Math.max(1, Math.ceil(payload.totalRows / payload.pageSize));
  const curPage = page.value;
  const curRange = range.value;
  const curAgent = agentFilter.value;
  const curModel = modelFilter.value;
  const curSub = subagentFilter.value;
  const curSession = sessionFilter.value;
  const curBucket = selectedBucketKey.value;
  const logsLen = payload.logs.length;
  const modelsLen = payload.models.length;
  const providersLen = payload.providers.length;

  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    updateFades();
    syncChartSnap();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => {
      updateFades();
      syncChartSnap();
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [activeTab, logsLen > 0, aggRows.length > 0]);

  useEffect(() => {
    updateFades();
    syncChartSnap();
  }, [activeTab, curPage, logsLen, modelsLen, providersLen, visibleCols.value, colOrder.value, chartCollapsed.value]);

  useEffect(() => {
    const el = wrapRef.current;
    if (el) {
      el.scrollTop = 0;
      lastScrollRef.current = { left: el.scrollLeft, top: 0 };
    }
    thumbXRef.current?.classList.remove("is-visible");
    thumbYRef.current?.classList.remove("is-visible");
  }, [activeTab, curPage, curRange, curAgent, curModel, curSub, curSession, curBucket]);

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
      if (e.key === "ArrowLeft" && totalPages > 1 && page.value > 1) {
        e.preventDefault();
        expandedLogUid.value = null;
        page.value = Math.max(1, page.value - 1);
        void runQuery();
      } else if (e.key === "ArrowRight" && totalPages > 1 && page.value < totalPages) {
        e.preventDefault();
        expandedLogUid.value = null;
        page.value = Math.min(totalPages, page.value + 1);
        void runQuery();
      } else if ((e.key === "ArrowUp" || e.key === "ArrowDown") && expandedLogUid.value !== null && payload.logs.length > 0) {
        const idx = payload.logs.findIndex((r) => r.eventUid === expandedLogUid.value);
        if (idx === -1) return;
        const nextIdx = e.key === "ArrowUp" ? idx - 1 : idx + 1;
        if (nextIdx >= 0 && nextIdx < payload.logs.length) {
          e.preventDefault();
          const nextUid = payload.logs[nextIdx].eventUid;
          expandedLogUid.value = nextUid;
          window.requestAnimationFrame(() => {
            const row = wrapRef.current?.querySelector(`tr[data-uid="${CSS.escape(nextUid)}"]`);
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

  const logsCount = activeTab === "logs" && selectedBucketKey.value ? payload.totalRows : payload.kpi.totalRequests;
  const defMap = useMemo(() => {
    const map = new Map<string, ColDef>();
    for (const c of TAB_COLS[activeTab]) map.set(c.id, c);
    return map;
  }, [activeTab]);

  const orderedIds = normalizeColOrder(activeTab, colOrder.value[activeTab]);
  const orderedColDefs = orderedIds.map((id) => defMap.get(id)).filter((c): c is ColDef => Boolean(c));
  const visSet = visibleCols.value[activeTab];
  const activeCols = orderedColDefs.filter((c) => visSet.has(c.id));

  const toggleCol = (id: string, locked?: boolean) => {
    if (suppressPopClickRef.current) {
      suppressPopClickRef.current = false;
      return;
    }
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
    const nextVis = { ...visibleCols.value, [activeTab]: defaultCols(activeTab) };
    const nextOrd = { ...colOrder.value, [activeTab]: defaultColOrder(activeTab) };
    visibleCols.value = nextVis;
    colOrder.value = nextOrd;
    persistPrefs({
      visibleCols: serializeCols(nextVis),
      colOrder: serializeColOrder(nextOrd),
    });
  };

  const handleSortClick = (colId: string) => {
    if (activeTab === "logs") {
      const cur = logsSort.value;
      let next: SortState;
      if (colId === "time") {
        next = cur.by === "time" && cur.dir === "asc" ? { by: null, dir: "desc" } : { by: "time", dir: "asc" };
      } else if (cur.by !== colId) {
        next = { by: colId, dir: "desc" };
      } else if (cur.dir === "desc") {
        next = { by: colId, dir: "asc" };
      } else {
        next = { by: null, dir: "desc" };
      }
      logsSort.value = next;
      expandedLogUid.value = null;
      page.value = 1;
      void runQuery();
    } else {
      const cur = aggSort.value[activeTab];
      let next: SortState;
      if (colId === "cost") {
        next = cur.by === "cost" && cur.dir === "asc" ? { by: null, dir: "desc" } : { by: "cost", dir: "asc" };
      } else if (cur.by !== colId) {
        next = { by: colId, dir: "desc" };
      } else if (cur.dir === "desc") {
        next = { by: colId, dir: "asc" };
      } else {
        next = { by: null, dir: "desc" };
      }
      aggSort.value = { ...aggSort.value, [activeTab]: next };
    }
  };

  const startPopoverRowPointer = (
    e: PointerEvent,
    colId: string,
    pinned: boolean,
    immediate: boolean,
  ) => {
    if (e.button !== 0 || pinned) return;
    if (immediate) {
      e.preventDefault();
      e.stopPropagation();
    }
    cleanupDragRef.current?.();

    const listEl = popListRef.current;
    if (!listEl) return;

    const pointerId = e.pointerId;
    const startY = e.clientY;
    const initialOrder = normalizeColOrder(activeTab, colOrder.value[activeTab]);
    let liveOrder = [...initialOrder];
    let dragging = immediate;

    if (dragging) {
      colDragging.value = true;
      setDraggingColId(colId);
    }

    const onMove = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return;
      if (!dragging) {
        if (Math.abs(ev.clientY - startY) < 4) return;
        dragging = true;
        colDragging.value = true;
        setDraggingColId(colId);
      }
      const rows = Array.from(listEl.querySelectorAll<HTMLElement>("[data-col-id]"));
      if (rows.length === 0) return;
      let hit: { id: string; after: boolean } | null = null;
      for (const row of rows) {
        const rect = row.getBoundingClientRect();
        const mid = rect.top + rect.height / 2;
        if (ev.clientY <= mid) {
          hit = { id: row.dataset.colId || "", after: false };
          break;
        }
      }
      if (!hit) {
        const last = rows[rows.length - 1];
        hit = { id: last.dataset.colId || "", after: true };
      }
      if (hit.id && hit.id !== colId) {
        const nextOrder = reorderColIds(activeTab, liveOrder, colId, hit.id, hit.after);
        if (!ordersEqual(nextOrder, liveOrder)) {
          liveOrder = nextOrder;
          colOrder.value = { ...colOrder.value, [activeTab]: nextOrder };
        }
      }
    };

    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      cleanupDragRef.current = null;
    };

    const onUp = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return;
      cleanup();
      if (dragging) {
        suppressPopClickRef.current = true;
        window.setTimeout(() => {
          suppressPopClickRef.current = false;
        }, 0);
        setDraggingColId(null);
        colDragging.value = false;
        if (!ordersEqual(liveOrder, initialOrder)) {
          persistPrefs({ colOrder: serializeColOrder(colOrder.value) });
        }
        flushPendingPayload();
      }
    };

    const onCancel = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return;
      cleanup();
      if (dragging) {
        colOrder.value = { ...colOrder.value, [activeTab]: initialOrder };
        setDraggingColId(null);
        colDragging.value = false;
        flushPendingPayload();
      }
    };

    cleanupDragRef.current = cleanup;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
  };

  const renderTh = (c: ColDef) => {
    const displayLabel = isCompact && c.shortLabel ? c.shortLabel : c.label;
    const isIconCol =
      (activeTab === "logs" && c.id === "app") ||
      (activeTab === "models" && c.id === "source");
    const isSorted = currentSort.by === c.id;
    const classes = [
      "ap-th",
      c.num ? "num" : isIconCol ? "col-icon" : "",
      isSorted ? "is-sorted" : "",
    ]
      .filter(Boolean)
      .join(" ");

    return (
      <th
        key={c.id}
        class={classes}
        title={isCompact && c.shortLabel ? `${c.label} · Click to sort` : "Click to sort"}
        aria-sort={isSorted ? (currentSort.dir === "asc" ? "ascending" : "descending") : "none"}
        onClick={() => handleSortClick(c.id)}
      >
        <span class={`ap-th-inner${c.num ? " is-num" : isIconCol ? " is-center" : ""}`}>
          <span>{displayLabel}</span>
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
        return <td class="ap-dim">{payload.bucketMode === "daily" ? fmtDateShort(r.tsMs) : fmtTime(r.tsMs)}</td>;
      case "app":
        return (
          <td class="col-icon" title={formatSourceLabel(r.agentLabel, r.providerTag)}>
            <AgentIcon slug={r.agentSlug} size={14} />
          </td>
        );
      case "provider":
        return <td class="ap-dim">{r.providerTag}</td>;
      case "model":
        return (
          <td>
            <span class="ap-model-cell">
              <span class="ap-model-name">{r.canonicalModel}</span>
              {r.isSubagent && (
                <sup class="ap-sub-sup" title={formatSubagentPill(r.subagentType)}>
                  sub
                </sup>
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

  const renderDetailCard = (r: LogRow) => {
    const est = r.timingTier !== 1;
    const inTot = r.freshIn + r.cacheHit + r.cacheWrite;
    const hitPct = inTot > 0 ? (r.cacheHit / inTot) * 100 : 0;
    const outTot = r.outVisible + r.outThought;
    const thinkPct = outTot > 0 ? Math.round((r.outThought / outTot) * 100) : 0;
    const streamMs =
      r.durationMs !== null && r.ttftMs !== null && r.durationMs >= r.ttftMs
        ? r.durationMs - r.ttftMs
        : null;
    const tpsGated = r.tpsX10 === null && streamMs !== null;
    const totTok = inTot + outTot;
    const perMillionMicro =
      r.costSource !== "unpriced" && totTok > 0
        ? Math.round((r.costMicroUsd * 1_000_000) / totTok)
        : null;
    const tierInfo = formatTimingTier(r.timingTier);
    const isSessionActive = Boolean(r.sessionId) && sessionFilter.value === r.sessionId;
    const isModelActive = modelFilter.value === r.canonicalModel;
    const showRawModel = Boolean(r.rawModel) && r.rawModel !== r.canonicalModel;

    return (
      <div class="ap-detail-viewport">
        <div class="ap-detail-card ap-detail-anim">
          <div class="ap-detail-strip">
            <div class="ap-detail-pills">
              {r.isSubagent ? (
                <Badge tone="accent">{formatSubagentPill(r.subagentType)}</Badge>
              ) : (
                <Badge tone="neutral">Main</Badge>
              )}
              <Badge tone="neutral" class="ap-detail-src-badge">
                <AgentIcon slug={r.agentSlug} size={11} />
                <span>{formatSourceLabel(r.agentLabel, r.providerTag)}</span>
              </Badge>
              <Badge tone="neutral" title={tierInfo.title}>
                {tierInfo.label}
              </Badge>
              {r.costSource === "unpriced" ? (
                <Badge tone="warn" title="Model not found in pricing catalog">
                  Unpriced
                </Badge>
              ) : r.costSource === "explicit" ? (
                <Badge tone="neutral" title="Explicit cost logged by source">
                  Logged
                </Badge>
              ) : (
                <Badge tone="neutral" title="Estimated via cc-switch pricing catalog">
                  Catalog
                </Badge>
              )}
            </div>
          </div>

          <div class="ap-detail-metrics">
            <div class="ap-metric-cell">
              <div class="ap-metric-head">
                <span class="ap-metric-k">Input</span>
                <span class="ap-metric-meta ap-num">{inTot > 0 ? `${hitPct.toFixed(1)}% hit` : "—"}</span>
              </div>
              <div class="ap-metric-val ap-num" title={`${inTot.toLocaleString()} input tokens`}>
                {fmtTok(inTot)}
              </div>
              <div
                class="ap-metric-sub ap-num"
                title={`Fresh ${r.freshIn.toLocaleString()} · Hit ${r.cacheHit.toLocaleString()}${r.cacheWrite > 0 ? ` · Write ${r.cacheWrite.toLocaleString()}` : ""}`}
              >
                Fresh {fmtTok(r.freshIn)} · Hit {fmtTok(r.cacheHit)}
                {r.cacheWrite > 0 ? ` · Wr ${fmtTok(r.cacheWrite)}` : ""}
              </div>
            </div>

            <div class="ap-metric-cell">
              <div class="ap-metric-head">
                <span class="ap-metric-k">Output</span>
                <span class="ap-metric-meta ap-num">
                  {r.outThought > 0 && outTot > 0 ? `${thinkPct}% think` : "—"}
                </span>
              </div>
              <div class="ap-metric-val ap-num" title={`${outTot.toLocaleString()} output tokens`}>
                {fmtTok(outTot)}
              </div>
              <div
                class="ap-metric-sub ap-num"
                title={`Visible ${r.outVisible.toLocaleString()} · Thinking ${r.outThought.toLocaleString()}`}
              >
                Vis {fmtTok(r.outVisible)} · Think {fmtTok(r.outThought)}
              </div>
            </div>

            <div class="ap-metric-cell">
              <div class="ap-metric-head">
                <span class="ap-metric-k">Timing</span>
                <span
                  class="ap-metric-meta ap-num"
                  title={tpsGated ? "Short buffered stream — TPS gated for accuracy" : undefined}
                >
                  {fmtSpeed(r.tpsX10, est)}
                </span>
              </div>
              <div class="ap-metric-val ap-num">{fmtDur(r.durationMs)}</div>
              <div class="ap-metric-sub ap-num">
                TTFT {fmtTtft(r.ttftMs, est)}
                {streamMs !== null ? ` · Stream ${fmtDur(streamMs)}` : ""}
              </div>
            </div>

            <div class="ap-metric-cell">
              <div class="ap-metric-head">
                <span class="ap-metric-k">Cost</span>
                <span class="ap-metric-meta ap-num">
                  {perMillionMicro !== null ? `${fmtUsdDetail(perMillionMicro)}/1M` : "—"}
                </span>
              </div>
              <div class="ap-metric-val ap-num">
                {r.costSource === "unpriced" ? "Unpriced" : fmtUsdDetail(r.costMicroUsd)}
              </div>
              <div class="ap-metric-sub ap-num">
                {r.costSource === "unpriced"
                  ? "Not in pricing catalog"
                  : `Total ${fmtTok(totTok)} tok`}
              </div>
            </div>
          </div>

          <div class="ap-detail-foot">
            <div class="ap-detail-foot-meta">
              <span class="ap-detail-ts ap-num">{fmtDateTimeFull(r.tsMs)}</span>
              {showRawModel && (
                <span class="ap-detail-raw" title={r.rawModel}>
                  {r.rawModel}
                </span>
              )}
            </div>
            <div class="ap-detail-actions">
              {r.sessionId && (
                <span class={`ap-split-btn${isSessionActive ? " is-active" : ""}`}>
                  <button
                    type="button"
                    class="ap-split-main"
                    title={
                      isSessionActive
                        ? `Clear filter for session ${r.sessionId}`
                        : `Filter dashboard to session ${r.sessionId}`
                    }
                    onClick={(e) => {
                      e.stopPropagation();
                      sessionFilter.value = isSessionActive ? "" : r.sessionId;
                      expandedLogUid.value = null;
                      page.value = 1;
                      void runQuery();
                    }}
                  >
                    Session {shortSessionId(r.sessionId)}
                  </button>
                  <button
                    type="button"
                    class="ap-split-icon"
                    title="Copy full Session ID"
                    aria-label="Copy full Session ID"
                    onClick={(e) => {
                      e.stopPropagation();
                      copyText(r.sessionId);
                    }}
                  >
                    <UiIcon kind="copy" size={11} />
                  </button>
                </span>
              )}
              <button
                type="button"
                class={`ap-detail-btn${isModelActive ? " is-active" : ""}`}
                title={
                  isModelActive
                    ? `Clear filter for ${r.canonicalModel}`
                    : `Filter logs to ${r.canonicalModel}`
                }
                onClick={(e) => {
                  e.stopPropagation();
                  modelFilter.value = isModelActive ? "" : r.canonicalModel;
                  expandedLogUid.value = null;
                  page.value = 1;
                  void runQuery();
                }}
              >
                <UiIcon kind="filter" size={10} />
                <span>Model</span>
              </button>
            </div>
          </div>
        </div>
      </div>
    );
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
    <section
      class={`orbit-card ap-table-card${loading.value ? " ap-is-refetching" : ""}${colDragging.value ? " ap-is-col-dragging" : ""}`}
    >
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
              <span>
                {payload.bucketMode === "hourly"
                  ? `${selectedBucketKey.value}:00`
                  : selectedBucketKey.value.slice(5)}{" "}
                · {payload.totalRows.toLocaleString()}r
              </span>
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
                title="Customize columns & order"
                aria-label="Customize columns & order"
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
              <span class="ap-pop-title">Columns &amp; order</span>
              <Button variant="ghost" size="sm" class="ap-cols-reset" onClick={resetCols}>
                Reset
              </Button>
            </div>
            <div class="ap-pop-stack">
              <div class="ap-pop-card ap-cols-list-card">
                <div ref={popListRef} class={`ap-col-list${draggingColId ? " is-reordering" : ""}`}>
                  {orderedColDefs.map((c) => {
                    const checked = visSet.has(c.id);
                    const isDragSrc = draggingColId === c.id;
                    const rowCls = [
                      "ap-col-row",
                      checked ? "is-checked" : "",
                      c.pinnedFirst ? "is-pinned" : "",
                      isDragSrc ? "is-dragging" : "",
                    ]
                      .filter(Boolean)
                      .join(" ");

                    return (
                      <div
                        key={c.id}
                        data-col-id={c.id}
                        class={rowCls}
                        onPointerDown={(e) =>
                          startPopoverRowPointer(
                            e as unknown as PointerEvent,
                            c.id,
                            Boolean(c.pinnedFirst),
                            false,
                          )
                        }
                      >
                        {c.pinnedFirst ? (
                          <span class="ap-col-grip is-locked" aria-hidden="true" title="Pinned first">
                            <UiIcon kind="lock" size={11} />
                          </span>
                        ) : (
                          <span
                            class="ap-col-grip"
                            role="button"
                            tabIndex={-1}
                            aria-label={`Drag to reorder ${c.label}`}
                            onPointerDown={(e) =>
                              startPopoverRowPointer(e as unknown as PointerEvent, c.id, false, true)
                            }
                          >
                            <UiIcon kind="grip" size={12} />
                          </span>
                        )}
                        <button
                          type="button"
                          class="ap-col-toggle"
                          aria-pressed={checked}
                          disabled={c.locked === true}
                          onClick={() => toggleCol(c.id, c.locked)}
                        >
                          <span class="ap-col-check">
                            {checked ? <UiIcon kind="check" size={11} /> : null}
                          </span>
                          <span class="ap-col-label">{c.label}</span>
                          {c.pinnedFirst ? (
                            <span class="ap-col-pinned-tag">Pinned</span>
                          ) : c.locked ? (
                            <UiIcon kind="lock" size={10} class="ap-col-lock-hint" />
                          ) : null}
                        </button>
                      </div>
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
            <div ref={wrapRef} class="ap-table-wrap" onScroll={onTableScroll}>
              <table class="ap-table">
                <thead>
                  <tr>{activeCols.map((c) => renderTh(c))}</tr>
                </thead>
                <tbody>
                  {payload.logs.map((r) => {
                    const expanded = expandedLogUid.value === r.eventUid;
                    return (
                      <Fragment key={r.eventUid}>
                        <tr
                          data-uid={r.eventUid}
                          class={`data-row${expanded ? " is-expanded" : ""}`}
                          onClick={() => {
                            expandedLogUid.value = expanded ? null : r.eventUid;
                          }}
                        >
                          {activeCols.map((c) => renderLogCell(r, c.id))}
                        </tr>
                        {expanded && (
                          <tr key={`${r.eventUid}:detail`} class="ap-detail-row">
                            <td colSpan={activeCols.length}>{renderDetailCard(r)}</td>
                          </tr>
                        )}
                      </Fragment>
                    );
                  })}
                </tbody>
              </table>
            </div>
            <div ref={thumbYRef} class="ap-scroll-thumb ap-scroll-thumb--y" aria-hidden="true" />
            <div ref={thumbXRef} class="ap-scroll-thumb ap-scroll-thumb--x" aria-hidden="true" />
          </div>
        )
      ) : aggRows.length === 0 ? (
        <div class="orbit-empty">No data in this window.</div>
      ) : (
        <div class={`ap-table-shell${hasLeft ? " has-left" : ""}${hasRight ? " has-right" : ""}`}>
          <div ref={wrapRef} class="ap-table-wrap" onScroll={onTableScroll}>
            <table class="ap-table">
              <thead>
                <tr>{activeCols.map((c) => renderTh(c))}</tr>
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
          <div ref={thumbYRef} class="ap-scroll-thumb ap-scroll-thumb--y" aria-hidden="true" />
          <div ref={thumbXRef} class="ap-scroll-thumb ap-scroll-thumb--x" aria-hidden="true" />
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
