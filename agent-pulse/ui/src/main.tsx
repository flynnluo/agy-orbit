import {
  Skeleton,
  ToastStack,
  bootOrbitApp,
  connectHostTheming,
  revealOrbitBoot,
} from "./kit";
import { effect } from "@preact/signals";
import { render } from "preact";
import { useEffect } from "preact/hooks";
import { DataTableCard } from "./components/DataTableCard";
import { FilterBar } from "./components/FilterBar";
import { OverviewCard } from "./components/OverviewCard";
import { PulseTopBar } from "./components/PulseTopBar";
import { SharedSvgDefs } from "./icons";
import {
  bridge,
  closeAllPopovers,
  colsOpen,
  data,
  errorMsg,
  expandedLogUid,
  hostReady,
  hydrateFromPayload,
  liveSync,
  loading,
  resetLiveDelay,
  runLivePoll,
  scheduleLivePoll,
  showSkeleton,
  sourcesOpen,
  stopLivePoll,
  triggerManualSync,
} from "./state";
import type { DashboardPayload } from "./types";

function AgentPulseApp() {
  useEffect(() => {
    const onVisibility = () => {
      if (document.hidden) stopLivePoll();
      else {
        resetLiveDelay();
        if (liveSync.value) void runLivePoll();
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "r") {
        e.preventDefault();
        void triggerManualSync();
        return;
      }
      if (e.key === "Escape") {
        if (sourcesOpen.value || colsOpen.value) closeAllPopovers(true);
        else if (expandedLogUid.value !== null) expandedLogUid.value = null;
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("visibilitychange", onVisibility);
      document.removeEventListener("keydown", onKeyDown);
      stopLivePoll();
    };
  }, []);

  const payload = data.value;
  const shouldShowShell = hostReady.value && (payload !== null || showSkeleton.value || errorMsg.value !== null);

  return (
    <div class="ap-shell">
      <SharedSvgDefs />
      {shouldShowShell && (
        <>
          <PulseTopBar />
          <main class="ap-body">
            {errorMsg.value && <div class="ap-banner-err">Error: {errorMsg.value}</div>}
            {!payload ? (
              showSkeleton.value ? (
                <section
                  class="orbit-card"
                  style={{ padding: "16px", display: "flex", flexDirection: "column", gap: "10px" }}
                >
                  <Skeleton width="38%" height="14px" />
                  <Skeleton width="100%" height="58px" />
                  <Skeleton width="82%" height="12px" />
                </section>
              ) : null
            ) : (
              <>
                <FilterBar payload={payload} />
                <OverviewCard payload={payload} />
                <DataTableCard payload={payload} />
              </>
            )}
          </main>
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
  const ready = hostReady.value && (data.value !== null || showSkeleton.value || errorMsg.value !== null);
  if (ready) {
    revealOrbitBoot();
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

void bootOrbitApp(bridge, {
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
