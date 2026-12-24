import { Button } from "@agy-orbit/ui";
import { useEffect } from "preact/hooks";
import { drawerAnimateSig, drawerTabSig } from "../state";
import { FilesPanel } from "./FilesPanel";
import { MetricsPanel } from "./MetricsPanel";
import { QueuePanel } from "./QueuePanel";

const TITLES = {
  queue: "Queue, Profiles & Jobs",
  files: "Remote Files",
  metrics: "Metrics & Config",
} as const;

export function SlideDrawer() {
  const tab = drawerTabSig.value;
  const animate = drawerAnimateSig.value;

  useEffect(() => {
    if (!drawerAnimateSig.value) {
      const id = window.requestAnimationFrame(() => {
        drawerAnimateSig.value = true;
      });
      return () => window.cancelAnimationFrame(id);
    }
  }, []);

  if (!tab) return null;

  return (
    <>
      <div
        class={`drawer-backdrop orbit-glass-scrim${animate ? "" : " no-enter"}`}
        onClick={() => (drawerTabSig.value = null)}
      />
      <aside
        class={`slide-drawer orbit-glass-drawer${animate ? "" : " no-enter"}`}
        role="dialog"
        aria-label={TITLES[tab]}
      >
        <div class="drawer-head">
          <span class="drawer-title">{TITLES[tab]}</span>
          <Button variant="ghost" iconOnly size="xs" onClick={() => (drawerTabSig.value = null)} title="Close drawer" aria-label="Close drawer">✕</Button>
        </div>
        <div class="drawer-scroll">
          {tab === "queue" && <QueuePanel />}
          {tab === "files" && <FilesPanel />}
          {tab === "metrics" && <MetricsPanel />}
        </div>
      </aside>
    </>
  );
}
