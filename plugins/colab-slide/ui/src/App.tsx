import { Button, ToastStack } from "@agy-orbit/ui";
import { useEffect } from "preact/hooks";
import { SessionStrip } from "./components/SessionStrip";
import { SlideDrawer } from "./components/SlideDrawer";
import { SplitWorkspace } from "./components/SplitWorkspace";
import { TopRail } from "./components/TopRail";
import { bootErrorSig, drawerTabSig, hostReadySig, lightboxSrcSig, loadOverview, overviewSig } from "./state";

export function App() {
  const lightbox = lightboxSrcSig.value;
  const bootErr = bootErrorSig.value;
  const ov = overviewSig.value;

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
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

  if (!hostReadySig.value) return <div class="shell orbit-ambient" />;

  return (
    <div class="shell orbit-ambient">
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
        ) : (
          <SplitWorkspace />
        )}
        <SlideDrawer />
      </div>

      <ToastStack />

      {lightbox && (
        <div class="lightbox orbit-glass-scrim" onClick={() => (lightboxSrcSig.value = null)}>
          <img src={lightbox} alt="Zoomed plot" />
        </div>
      )}
    </div>
  );
}
