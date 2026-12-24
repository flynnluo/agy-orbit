import {
  Button,
  Skeleton,
  ToastStack,
  bootOrbitApp,
  connectHostTheming,
  createInitialResultGate,
  revealOrbitBoot,
} from "@agy-orbit/ui";
import { effect, signal } from "@preact/signals";
import { render } from "preact";
import { useEffect } from "preact/hooks";
import { ComposerDock } from "./components/ComposerDock";
import { DialogsArea } from "./components/DialogsArea";
import { InspectBar } from "./components/InspectBar";
import { NewSessionPanel } from "./components/NewSessionPanel";
import { SessionsDrawer } from "./components/SessionsDrawer";
import { SessionTabs } from "./components/SessionTabs";
import { SliceTopBar } from "./components/SliceTopBar";
import { Timeline } from "./components/Timeline";
import { CloseIcon } from "./icons";
import {
  activeSessions,
  alertBanner,
  applyInitialPayload,
  bridge,
  clearPendingDelete,
  closeAllPopovers,
  currentDetail,
  currentSessionKey,
  dismissBanners,
  hostReady,
  modelPopoverOpen,
  notifyBanner,
  openInspectPanel,
  openOverlay,
  pendingDeleteFilePath,
  refreshLists,
  resumeHistoricalSession,
  selectActiveSession,
  startPollLoop,
  triggerManualRefresh,
  usagePopoverOpen,
  viewingHistorical,
} from "./state";

const dataReady = signal(false);
const showSkeleton = signal(false);
const initialResultGate = createInitialResultGate(120);
let initialPayloadApplied = false;
let initialSelectPromise: Promise<void> | null = null;

function PiSliceApp() {
  useEffect(() => {
    const onClick = () => {
      modelPopoverOpen.value = false;
      usagePopoverOpen.value = false;
      if (openInspectPanel.value) openInspectPanel.value = null;
      if (openOverlay.value) {
        clearPendingDelete();
        openOverlay.value = null;
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "r") {
        e.preventDefault();
        void triggerManualRefresh();
        return;
      }
      if (e.key !== "Escape") return;
      if (modelPopoverOpen.value) {
        modelPopoverOpen.value = false;
        return;
      }
      if (usagePopoverOpen.value) {
        usagePopoverOpen.value = false;
        return;
      }
      if (pendingDeleteFilePath.value) {
        clearPendingDelete();
        return;
      }
      if (openInspectPanel.value) {
        openInspectPanel.value = null;
        return;
      }
      if (openOverlay.value) {
        closeAllPopovers();
      }
    };
    document.addEventListener("click", onClick);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("click", onClick);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, []);

  if (!hostReady.value || (!dataReady.value && !showSkeleton.value)) {
    return <div class="ps-shell orbit-ambient" />;
  }

  if (!dataReady.value && showSkeleton.value) {
    return (
      <div class="ps-shell orbit-ambient">
        <SliceTopBar />
        <div style={{ padding: "16px", display: "flex", flexDirection: "column", gap: "10px" }}>
          <Skeleton width="42%" height="14px" />
          <Skeleton width="100%" height="64px" />
          <Skeleton width="76%" height="14px" />
        </div>
        <ToastStack />
      </div>
    );
  }

  const detail = currentDetail.value;
  const hist = !detail ? viewingHistorical.value : null;
  const alert = alertBanner.value;
  const notify = notifyBanner.value;
  const statusEntries = detail ? Object.entries(detail.statuses || {}) : [];
  const widgetsAbove = detail ? (detail.widgets || []).filter((w) => w.placement !== "belowEditor") : [];
  const widgetsBelow = detail ? (detail.widgets || []).filter((w) => w.placement === "belowEditor") : [];

  return (
    <div class="ps-shell orbit-ambient">
      <SliceTopBar />
      <SessionTabs />
      <InspectBar />
      <SessionsDrawer />
      <NewSessionPanel />

      {hist && (
        <div class="ps-banner">
          <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
            Read-only history: {hist.title}
          </span>
          <Button variant="primary" size="sm" onClick={() => void resumeHistoricalSession()}>
            Resume
          </Button>
        </div>
      )}

      {alert && (
        <div class={`ps-banner ${alert.tone === "error" ? "is-err" : "is-warn"}`}>
          <button
            type="button"
            class="ps-banner-btn"
            onClick={() => {
              const sk = alert.sessionKey;
              dismissBanners();
              void selectActiveSession(sk);
            }}
          >
            {alert.message} — switch
          </button>
          <Button variant="ghost" iconOnly size="xs" aria-label="Dismiss banner" onClick={dismissBanners}>
            <CloseIcon size={11} />
          </Button>
        </div>
      )}

      {!alert && notify && (
        <div class={`ps-banner ${notify.notifyType === "error" ? "is-err" : notify.notifyType === "warning" ? "is-warn" : ""}`}>
          <span style={{ flex: "1 1 auto", minWidth: 0, wordBreak: "break-word" }}>{notify.message}</span>
          <Button variant="ghost" iconOnly size="xs" aria-label="Dismiss notification" onClick={dismissBanners}>
            <CloseIcon size={11} />
          </Button>
        </div>
      )}

      {statusEntries.length > 0 && (
        <div class="ps-ext-status">{statusEntries.map(([k, v]) => `${k}: ${v}`).join("  |  ")}</div>
      )}

      {widgetsAbove.length > 0 && (
        <div class="ps-widgets">{widgetsAbove.map((w) => w.lines.join("\n")).join("\n---\n")}</div>
      )}

      <Timeline />
      <DialogsArea />

      {widgetsBelow.length > 0 && (
        <div class="ps-widgets">{widgetsBelow.map((w) => w.lines.join("\n")).join("\n---\n")}</div>
      )}

      <ComposerDock />
      <ToastStack />
    </div>
  );
}

const skeletonTimer = window.setTimeout(() => {
  if (!dataReady.value) showSkeleton.value = true;
}, 1800);

effect(() => {
  if (dataReady.value) window.clearTimeout(skeletonTimer);
  if (hostReady.value && (dataReady.value || showSkeleton.value)) {
    revealOrbitBoot();
  }
});

bridge.ontoolresult = (result) => {
  if (result?.structuredContent && typeof result.structuredContent === "object") {
    initialPayloadApplied = true;
    initialSelectPromise = applyInitialPayload(result.structuredContent as Record<string, unknown>);
    initialResultGate.notify();
  }
};

connectHostTheming(bridge);

const root = document.getElementById("root");
if (root) render(<PiSliceApp />, root);

void (async () => {
  const ok = await bootOrbitApp(bridge, {
    fallbackDelayMs: 2_500,
    onFallback: () => {
      hostReady.value = true;
    },
    onConnected: () => {
      hostReady.value = true;
    },
    onError: () => {
      dataReady.value = true;
      hostReady.value = true;
    },
  });
  if (!ok) return;
  if (!initialPayloadApplied) {
    await initialResultGate.wait();
  }
  if (initialSelectPromise) {
    await initialSelectPromise;
  } else if (!initialPayloadApplied) {
    await refreshLists();
  }
  if (!currentSessionKey.value && !viewingHistorical.value && activeSessions.value.length > 0) {
    await selectActiveSession(activeSessions.value[0].sessionKey);
  }
  dataReady.value = true;
  void startPollLoop();
})();
