import { Button } from "@agy-orbit/ui";
import { useEffect, useRef, useState } from "preact/hooks";
import { BackIcon, CheckIcon, ChevronIcon, RefreshIcon } from "../icons";
import { formatThinkingLabel, getModelDisplayLabel } from "../render-utils";
import {
  applyModelSelection,
  currentDetail,
  getEffectiveThinking,
  getThinkingLevelsForModel,
  modelPopoverOpen,
  modelsCatalog,
  modelsRefreshDone,
  modelsRefreshing,
  triggerModelsRefresh,
} from "../state";
import type { ModelInfo } from "../types";

const FLYOUT_MIN_RIGHT_ROOM = 136;

export function ModelPopover() {
  const open = modelPopoverOpen.value;
  const active = currentDetail.value;
  const [drillId, setDrillId] = useState<string | null>(null);
  const [hoverModel, setHoverModel] = useState<{ model: ModelInfo; topPx: number } | null>(null);
  const popRef = useRef<HTMLDivElement>(null);
  const closeTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (!open) {
      setDrillId(null);
      setHoverModel(null);
      if (closeTimerRef.current !== null) {
        window.clearTimeout(closeTimerRef.current);
        closeTimerRef.current = null;
      }
    }
  }, [open]);

  if (!open || !active || active.status === "closed") return null;

  const modelList = active.availableModels.length > 0 ? active.availableModels : modelsCatalog.value;
  const drillTarget = drillId ? modelList.find((m) => m.fullId === drillId) : undefined;

  const clearTimer = () => {
    if (closeTimerRef.current !== null) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
  };

  const scheduleHide = () => {
    clearTimer();
    closeTimerRef.current = window.setTimeout(() => {
      closeTimerRef.current = null;
      setHoverModel(null);
    }, 140);
  };

  const canShowFlyout = () => {
    const rect = popRef.current?.getBoundingClientRect();
    if (!rect) return false;
    return window.innerWidth - rect.right - 10 >= FLYOUT_MIN_RIGHT_ROOM;
  };

  const showFlyout = (m: ModelInfo, rowEl: HTMLElement) => {
    if (drillId || !popRef.current) return;
    const isActive = m.fullId === active.model;
    const levels = getThinkingLevelsForModel(m.fullId, modelList, isActive ? active.availableThinkingLevels : undefined);
    if (levels.length <= 1 || !canShowFlyout()) {
      setHoverModel(null);
      return;
    }
    clearTimer();
    const popRect = popRef.current.getBoundingClientRect();
    const rowRect = rowEl.getBoundingClientRect();
    const estH = levels.length * 28 + 30;
    const topPx = Math.max(8 - popRect.top, Math.min(rowRect.top - popRect.top - 4, window.innerHeight - popRect.top - estH - 8));
    setHoverModel({ model: m, topPx: Math.round(topPx) });
  };

  if (drillTarget) {
    const isActive = drillTarget.fullId === active.model;
    const levels = getThinkingLevelsForModel(
      drillTarget.fullId,
      modelList,
      isActive ? active.availableThinkingLevels : undefined,
    );
    const activeThink = isActive ? getEffectiveThinking(active.thinkingLevel, levels) : "";
    return (
      <div
        ref={popRef}
        class="orbit-glass-popover ps-model-pop"
        role="dialog"
        aria-label="Select thinking level"
        onClick={(e) => e.stopPropagation()}
      >
        <div class="ps-model-pop-head">
          <button
            type="button"
            class="ps-link-btn"
            style={{ display: "inline-flex", alignItems: "center", gap: "4px", color: "var(--orbit-fg-soft)" }}
            onClick={() => setDrillId(null)}
          >
            <BackIcon size={12} />
            <span>{getModelDisplayLabel(drillTarget)}</span>
          </button>
        </div>
        <div class="ps-model-pop-list">
          {levels.map((lvl) => (
            <button
              key={lvl}
              type="button"
              class={`ps-model-opt${isActive && activeThink === lvl ? " is-active" : ""}`}
              onClick={() => void applyModelSelection(drillTarget.fullId, lvl)}
            >
              <span>{formatThinkingLabel(lvl)}</span>
              {isActive && activeThink === lvl && <CheckIcon size={12} />}
            </button>
          ))}
        </div>
      </div>
    );
  }

  return (
    <div
      ref={popRef}
      class="orbit-glass-popover ps-model-pop"
      role="dialog"
      aria-label="Select model and thinking level"
      onClick={(e) => e.stopPropagation()}
      onMouseEnter={clearTimer}
      onMouseLeave={scheduleHide}
    >
      <div class="ps-model-pop-head">
        <span>Model</span>
        <Button
          variant="ghost"
          iconOnly
          size="xs"
          class={modelsRefreshDone.value ? "orbit-btn-done" : undefined}
          aria-busy={modelsRefreshing.value}
          title={modelsRefreshDone.value ? "Models refreshed" : "Refresh models"}
          aria-label="Refresh models"
          onClick={() => void triggerModelsRefresh()}
        >
          {modelsRefreshDone.value ? (
            <CheckIcon size={12} class="orbit-check-pop" />
          ) : (
            <RefreshIcon size={12} class={modelsRefreshing.value ? "orbit-spin-smooth" : undefined} />
          )}
        </Button>
      </div>

      {modelList.length === 0 ? (
        <div class="ps-drawer-empty">No models available</div>
      ) : (
        <div class="ps-model-pop-list" onScroll={() => setHoverModel(null)}>
          {modelList.map((m) => {
            const isActive = m.fullId === active.model;
            const levels = getThinkingLevelsForModel(
              m.fullId,
              modelList,
              isActive ? active.availableThinkingLevels : undefined,
            );
            const hasSub = levels.length > 1;
            const activeThink = isActive ? getEffectiveThinking(active.thinkingLevel, levels) : "";
            const isHovered = hoverModel?.model.fullId === m.fullId;
            return (
              <button
                key={m.fullId}
                type="button"
                class={`ps-model-opt${isActive ? " is-active" : ""}${isHovered ? " is-hovered" : ""}`}
                onMouseEnter={(e) => {
                  if (hasSub) showFlyout(m, e.currentTarget as HTMLElement);
                  else scheduleHide();
                }}
                onClick={(e) => {
                  if (!hasSub) void applyModelSelection(m.fullId, levels[0]);
                  else if (canShowFlyout()) showFlyout(m, e.currentTarget as HTMLElement);
                  else setDrillId(m.fullId);
                }}
              >
                <span style={{ display: "inline-flex", alignItems: "baseline", gap: "5px", minWidth: 0 }}>
                  <span class="ps-model-opt-name">{getModelDisplayLabel(m)}</span>
                  {isActive && activeThink && (
                    <span style={{ fontSize: "var(--orbit-fs-xs)", color: "var(--orbit-fg-3)", fontWeight: 400 }}>
                      {formatThinkingLabel(activeThink)}
                    </span>
                  )}
                </span>
                <span style={{ display: "inline-flex", alignItems: "center", gap: "4px", color: "var(--orbit-fg-3)" }}>
                  {isActive && <CheckIcon size={12} />}
                  {hasSub && <ChevronIcon size={11} />}
                </span>
              </button>
            );
          })}
        </div>
      )}

      {hoverModel && (
        <div
          class="orbit-glass-popover ps-flyout"
          style={{ top: `${hoverModel.topPx}px` }}
          onMouseEnter={clearTimer}
          onMouseLeave={scheduleHide}
        >
          <div class="ps-flyout-head">Thinking effort</div>
          {getThinkingLevelsForModel(
            hoverModel.model.fullId,
            modelList,
            hoverModel.model.fullId === active.model ? active.availableThinkingLevels : undefined,
          ).map((lvl) => {
            const isAct = hoverModel.model.fullId === active.model && active.thinkingLevel === lvl;
            return (
              <button
                key={lvl}
                type="button"
                class={`ps-model-opt${isAct ? " is-active" : ""}`}
                onClick={() => void applyModelSelection(hoverModel.model.fullId, lvl)}
              >
                <span>{formatThinkingLabel(lvl)}</span>
                {isAct && <CheckIcon size={12} />}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
