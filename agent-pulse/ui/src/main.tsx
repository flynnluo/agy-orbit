import {
  Skeleton,
  ToastStack,
  bootMcpApp,
  connectHostTheming,
  revealAppBoot,
} from "./kit";
import { effect } from "@preact/signals";
import { render } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { DataTableCard } from "./components/DataTableCard";
import { FilterBar } from "./components/FilterBar";
import { OverviewCard } from "./components/OverviewCard";
import { PulseTopBar } from "./components/PulseTopBar";
import { SharedSvgDefs, UiIcon } from "./icons";
import {
  bridge,
  chartCollapsed,
  clearBucketSelection,
  colsOpen,
  data,
  errorMsg,
  expandedLogUid,
  hostReady,
  hydrateFromPayload,
  liveSync,
  loading,
  page,
  persistPrefs,
  resetLiveDelay,
  runLivePoll,
  runQuery,
  scheduleLivePoll,
  selectedBucketKey,
  showSkeleton,
  sourcesOpen,
  stepPeriod,
  stopLivePoll,
  tab,
  triggerManualSync,
  wideSplit,
} from "./state";
import type { DashboardPayload } from "./types";

function AgentPulseApp() {
  const scrollRef = useRef<HTMLDivElement>(null);
  const hideRailTimerRef = useRef<number | null>(null);
  const [rail, setRail] = useState<{ topPct: number; heightPct: number; visible: boolean }>({
    topPct: 0,
    heightPct: 0,
    visible: false,
  });
  const [showTopBtn, setShowTopBtn] = useState(false);

  const onScrollRail = () => {
    const el = scrollRef.current;
    if (!el) return;
    const { scrollTop, scrollHeight, clientHeight } = el;
    setShowTopBtn(scrollTop > 320);
    if (scrollHeight <= clientHeight + 2) {
      setRail((prev) => (prev.visible ? { ...prev, visible: false } : prev));
      return;
    }
    const heightPct = Math.max(8, (clientHeight / scrollHeight) * 100);
    const maxScroll = Math.max(1, scrollHeight - clientHeight);
    const topPct = (scrollTop / maxScroll) * (100 - heightPct);
    setRail({ topPct, heightPct, visible: true });
    if (hideRailTimerRef.current !== null) window.clearTimeout(hideRailTimerRef.current);
    hideRailTimerRef.current = window.setTimeout(() => {
      setRail((prev) => ({ ...prev, visible: false }));
      hideRailTimerRef.current = null;
    }, 720);
  };

  useEffect(() => {
    const onVisibility = () => {
      if (document.hidden) stopLivePoll();
      else {
        resetLiveDelay();
        if (liveSync.value) void runLivePoll();
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inEditable =
        target !== null &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable);

      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "r") {
        e.preventDefault();
        void triggerManualSync();
        return;
      }
      if (e.key === "Escape") {
        if (sourcesOpen.value || colsOpen.value) return;
        if (expandedLogUid.value !== null) {
          expandedLogUid.value = null;
        } else if (selectedBucketKey.value !== null) {
          clearBucketSelection();
          page.value = 1;
          void runQuery();
        }
        return;
      }

      if (inEditable || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
      if (sourcesOpen.value || colsOpen.value) return;

      const k = e.key.toLowerCase();
      if (e.key === "[") {
        e.preventDefault();
        stepPeriod(-1);
      } else if (e.key === "]") {
        e.preventDefault();
        stepPeriod(1);
      } else if (k === "r") {
        e.preventDefault();
        void triggerManualSync();
      } else if (k === "c") {
        e.preventDefault();
        const next = !chartCollapsed.value;
        chartCollapsed.value = next;
        persistPrefs({ chartCollapsed: next });
      } else if (k === "1" || k === "2" || k === "3") {
        const nextTab = k === "1" ? "logs" : k === "2" ? "providers" : "models";
        if (tab.value !== nextTab) {
          e.preventDefault();
          tab.value = nextTab;
          if (nextTab === "logs") page.value = 1;
          expandedLogUid.value = null;
          void runQuery();
        }
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      document.removeEventListener("keydown", onKeyDown);
      stopLivePoll();
      if (hideRailTimerRef.current !== null) window.clearTimeout(hideRailTimerRef.current);
    };
  }, []);

  const payload = data.value;
  const isWide = wideSplit.value;
  const shouldShowShell =
    hostReady.value && (payload !== null || showSkeleton.value || errorMsg.value !== null);

  return (
    <div class="ap-shell">
      <SharedSvgDefs />
      {shouldShowShell && (
        <>
          <PulseTopBar />
          <div class="ap-scroll-shell">
            <div ref={scrollRef} class="ap-scroll-root" onScroll={onScrollRail}>
              <main class="ap-canvas">
                {errorMsg.value && <div class="ap-banner-err">{errorMsg.value}</div>}
                {!payload ? (
                  showSkeleton.value ? (
                    <section class="ap-card ap-skeleton-pane">
                      <Skeleton width="28%" height="26px" />
                      <Skeleton width="100%" height="128px" />
                      <Skeleton width="84%" height="14px" />
                    </section>
                  ) : null
                ) : (
                  <>
                    {!isWide && <FilterBar payload={payload} />}
                    <OverviewCard payload={payload} />
                    <DataTableCard payload={payload} />
                  </>
                )}
              </main>
            </div>
            <div
              class={`ap-scroll-rail${rail.visible ? " is-visible" : ""}`}
              aria-hidden="true"
            >
              <span
                class="ap-scroll-rail-thumb"
                style={{ top: `${rail.topPct}%`, height: `${rail.heightPct}%` }}
              />
            </div>
            <button
              type="button"
              class={`ap-top-btn${showTopBtn ? " is-visible" : ""}`}
              title="Back to top"
              aria-label="Back to top"
              tabIndex={showTopBtn ? 0 : -1}
              onClick={() => {
                const el = scrollRef.current;
                if (!el) return;
                const reduce =
                  typeof window.matchMedia === "function" &&
                  window.matchMedia("(prefers-reduced-motion: reduce)").matches;
                el.scrollTo({ top: 0, behavior: reduce ? "auto" : "smooth" });
              }}
            >
              <UiIcon kind="sortAsc" size={14} />
            </button>
          </div>
        </>
      )}
      <ToastStack />
    </div>
  );
}

// Delay skeleton 1800ms so normal cold starts transition straight into the full dashboard.
const skeletonTimer = window.setTimeout(() => {
  if (data.value === null && loading.value) {
    showSkeleton.value = true;
  }
}, 1800);

effect(() => {
  if (data.value !== null) window.clearTimeout(skeletonTimer);
  const ready =
    hostReady.value && (data.value !== null || showSkeleton.value || errorMsg.value !== null);
  if (ready) {
    revealAppBoot();
  }
});

bridge.ontoolinput = () => {
  loading.value = true;
};

let didInitialSync = false;

bridge.ontoolresult = (result) => {
  const sc = result.structuredContent as unknown as DashboardPayload | undefined;
  if (sc && sc.kpi) {
    window.clearTimeout(skeletonTimer);
    hydrateFromPayload(sc);
    if (!didInitialSync) {
      didInitialSync = true;
      scheduleLivePoll(600);
      return;
    }
  } else {
    loading.value = false;
  }
  scheduleLivePoll();
};

connectHostTheming(bridge);

const root = document.getElementById("root");
if (root) render(<AgentPulseApp />, root);

void bootMcpApp(bridge, {
  fallbackDelayMs: 2_500,
  onFallback: () => {
    hostReady.value = true;
  },
  onConnected: () => {
    hostReady.value = true;
  },
  onError: (err) => {
    errorMsg.value = err instanceof Error ? err.message : String(err);
    loading.value = false;
    hostReady.value = true;
  },
});
