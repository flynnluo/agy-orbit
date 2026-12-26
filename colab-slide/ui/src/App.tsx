import { Button, Skeleton, ToastStack } from "./kit";
import type { Signal } from "@preact/signals";
import { useEffect } from "preact/hooks";
import { SessionStrip } from "./components/SessionStrip";
import { SlideDrawer } from "./components/SlideDrawer";
import { SplitWorkspace } from "./components/SplitWorkspace";
import { TopRail } from "./components/TopRail";
import {
  activeSessionSig,
  bootErrorSig,
  drawerTabSig,
  hostReadySig,
  lightboxSrcSig,
  loadOverview,
  notebooksSig,
  overviewSig,
  saveNotebook,
} from "./state";

export function App({ showSkeletonSig }: { showSkeletonSig: Signal<boolean> }) {
  const lightbox = lightboxSrcSig.value;
  const bootErr = bootErrorSig.value;
  const ov = overviewSig.value;
  const showSkel = showSkeletonSig.value;

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "r") {
        e.preventDefault();
        void loadOverview(true, true);
        return;
      }
      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "s") {
        const s = activeSessionSig.value;
        if (s && notebooksSig.value[s]) {
          e.preventDefault();
          void saveNotebook(s);
        }
        return;
      }
      if (e.key !== "Escape") return;
      if (lightboxSrcSig.value) {
        lightboxSrcSig.value = null;
      } else if (drawerTabSig.value) {
        drawerTabSig.value = null;
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  if (!hostReadySig.value || (!ov && !bootErr && !showSkel)) {
    return <div class="shell" />;
  }

  return (
    <div class="shell">
      <TopRail />
      <SessionStrip />
      <div class="stage">
        {bootErr && !ov ? (
          <div class="workspace-empty">
            <div class="empty-hero">
              <h2>Failed to connect to Colab Slide worker</h2>
              <p class="muted">{bootErr}</p>
              <Button variant="primary" size="sm" onClick={() => void loadOverview(true, true)}>Retry</Button>
            </div>
          </div>
        ) : !ov ? (
          <div class="workspace-empty">
            <div class="empty-hero" style={{ width: "min(440px, 100%)", alignItems: "stretch" }}>
              <Skeleton width="42%" height="14px" />
              <Skeleton width="100%" height="64px" />
              <Skeleton width="76%" height="12px" />
            </div>
          </div>
        ) : (
          <SplitWorkspace />
        )}
        <SlideDrawer />
      </div>

      <ToastStack />

      {lightbox && (
        <div class="lightbox orbit-flat-scrim" onClick={() => (lightboxSrcSig.value = null)}>
          <img src={lightbox} alt="Zoomed plot" />
        </div>
      )}
    </div>
  );
}
