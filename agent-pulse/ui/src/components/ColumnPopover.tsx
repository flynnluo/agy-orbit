import { Button, Popover } from "../kit";
import { useEffect, useRef, useState } from "preact/hooks";
import {
  defaultColOrder,
  defaultCols,
  normalizeColOrder,
  reorderColIds,
  serializeColOrder,
  serializeCols,
  type ColDef,
} from "../format";
import { UiIcon } from "../icons";
import {
  colDragging,
  colOrder,
  colsOpen,
  flushPendingPayload,
  persistPrefs,
  runQuery,
  splitModelsBySource,
  visibleCols,
} from "../state";
import type { DashboardTab } from "../types";

function ordersEqual(a: string[], b: string[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

export function ColumnPopover({
  activeTab,
  orderedColDefs,
  visSet,
}: {
  activeTab: DashboardTab;
  orderedColDefs: ReadonlyArray<ColDef>;
  visSet: Set<string>;
}) {
  const popListRef = useRef<HTMLDivElement>(null);
  const suppressPopClickRef = useRef(false);
  const cleanupDragRef = useRef<(() => void) | null>(null);
  const [draggingColId, setDraggingColId] = useState<string | null>(null);

  useEffect(() => {
    return () => {
      cleanupDragRef.current?.();
      colDragging.value = false;
    };
  }, []);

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

  const moveColByKey = (colId: string, dir: -1 | 1) => {
    const curOrder = normalizeColOrder(activeTab, colOrder.value[activeTab]);
    const idx = curOrder.indexOf(colId);
    const targetIdx = idx + dir;
    if (idx < 0 || targetIdx < 0 || targetIdx >= curOrder.length) return;
    const targetId = curOrder[targetIdx];
    const nextOrder = reorderColIds(activeTab, curOrder, colId, targetId, dir === 1);
    if (!ordersEqual(nextOrder, curOrder)) {
      const updated = { ...colOrder.value, [activeTab]: nextOrder };
      colOrder.value = updated;
      persistPrefs({ colOrder: serializeColOrder(updated) });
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
        if (ev.clientY <= rect.top + rect.height / 2) {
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

  return (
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
          variant="ghost"
          iconOnly
          size="sm"
          class={colsOpen.value ? "ap-icon-btn--active" : undefined}
          title="Columns"
          aria-label="Columns"
          aria-expanded={colsOpen.value}
          onClick={() => {
            const next = !colsOpen.value;
            colsOpen.value = next;
            if (!next) flushPendingPayload();
          }}
        >
          <UiIcon kind="cols" size={14} />
        </Button>
      }
    >
      <div class="ap-cols-head">
        <span class="ap-pop-title">Columns</span>
        <Button variant="ghost" size="sm" class="ap-cols-reset" onClick={resetCols}>
          Reset
        </Button>
      </div>
      <div class="ap-pop-sec ap-cols-list-sec">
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
                  <span class="ap-col-grip is-locked" aria-hidden="true" title="Pinned">
                    <UiIcon kind="lock" size={11} />
                  </span>
                ) : (
                  <button
                    type="button"
                    class="ap-col-grip"
                    aria-label={`Reorder ${c.label}`}
                    title="Drag or use Up/Down arrows"
                    onPointerDown={(e) =>
                      startPopoverRowPointer(e as unknown as PointerEvent, c.id, false, true)
                    }
                    onKeyDown={(e) => {
                      if (e.key === "ArrowUp") {
                        e.preventDefault();
                        moveColByKey(c.id, -1);
                      } else if (e.key === "ArrowDown") {
                        e.preventDefault();
                        moveColByKey(c.id, 1);
                      }
                    }}
                  >
                    <UiIcon kind="grip" size={12} />
                  </button>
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
        <div class="ap-pop-sec ap-cols-opt-sec">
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
            <span>Split by source</span>
          </label>
        </div>
      )}
    </Popover>
  );
}
