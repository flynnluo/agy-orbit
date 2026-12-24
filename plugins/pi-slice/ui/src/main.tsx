import {
  Button,
  ToastStack,
  applyDocumentTheme,
  applyHostContext,
  connectHostTheming,
} from "@agy-orbit/ui";
import { effect } from "@preact/signals";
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
  usagePopoverOpen,
  viewingHistorical,
} from "./state";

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

  if (!hostReady.value) return <div class="ps-shell orbit-ambient" />;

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

const hostFallbackTimer = window.setTimeout(() => {
  if (!hostReady.value) {
    const prefersDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
    applyDocumentTheme(prefersDark ? "dark" : "light");
    hostReady.value = true;
  }
}, 450);

effect(() => {
  if (hostReady.value) {
    document.documentElement.setAttribute("data-boot", "ready");
  }
});

bridge.ontoolresult = (result) => {
  if (result?.structuredContent && typeof result.structuredContent === "object") {
    applyInitialPayload(result.structuredContent as Record<string, unknown>);
  }
};

connectHostTheming(bridge);

const root = document.getElementById("root");
if (root) render(<PiSliceApp />, root);

void (async () => {
  try {
    await bridge.connect();
    window.clearTimeout(hostFallbackTimer);
    applyHostContext(bridge.getHostContext());
    hostReady.value = true;
  } catch {
    window.clearTimeout(hostFallbackTimer);
    const prefersDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
    applyDocumentTheme(prefersDark ? "dark" : "light");
    hostReady.value = true;
  }
  await refreshLists();
  if (!currentSessionKey.value && !viewingHistorical.value && activeSessions.value.length > 0) {
    await selectActiveSession(activeSessions.value[0].sessionKey);
  }
  void startPollLoop();
})();
