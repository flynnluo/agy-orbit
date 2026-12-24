import {
  Skeleton,
  ToastStack,
  applyDocumentTheme,
  applyHostContext,
  connectHostTheming,
} from "@agy-orbit/ui";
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
  data,
  errorMsg,
  hostReady,
  hydrateFromPayload,
  liveSync,
  loading,
  resetLiveDelay,
  runLivePoll,
  scheduleLivePoll,
  showSkeleton,
  stopLivePoll,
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
      if (e.key === "Escape") closeAllPopovers(true);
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
    <div class="ap-shell orbit-ambient">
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

// Delay skeleton 500ms so fast cached loads transition straight into the full dashboard.
const skeletonTimer = window.setTimeout(() => {
  if (data.value === null && loading.value) {
    showSkeleton.value = true;
  }
}, 500);

// Safety fallback in case host context never resolves in standalone preview.
const hostFallbackTimer = window.setTimeout(() => {
  if (!hostReady.value) {
    const prefersDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
    applyDocumentTheme(prefersDark ? "dark" : "light");
    hostReady.value = true;
  }
}, 450);

effect(() => {
  const ready = hostReady.value && (data.value !== null || showSkeleton.value || errorMsg.value !== null);
  if (ready) {
    document.documentElement.setAttribute("data-boot", "ready");
    if (data.value !== null) window.clearTimeout(skeletonTimer);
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
      scheduleLivePoll(60);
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

void (async () => {
  try {
    await bridge.connect();
    window.clearTimeout(hostFallbackTimer);
    applyHostContext(bridge.getHostContext());
    hostReady.value = true;
  } catch (err) {
    window.clearTimeout(hostFallbackTimer);
    const prefersDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
    applyDocumentTheme(prefersDark ? "dark" : "light");
    errorMsg.value = err instanceof Error ? err.message : String(err);
    loading.value = false;
    hostReady.value = true;
  }
})();
