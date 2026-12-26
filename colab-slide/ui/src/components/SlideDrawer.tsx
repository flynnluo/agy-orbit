import { Button } from "../kit";
import { useEffect, useState } from "preact/hooks";
import { CloseIcon } from "../icons";
import { drawerTabSig, type DrawerTab } from "../state";
import { LaunchPanel } from "./LaunchPanel";
import { SettingsPanel } from "./SettingsPanel";
import { UsagePanel } from "./UsagePanel";

const TITLES = {
  launch: "Launch, Profiles & Jobs",
  usage: "CCU Usage & Trend",
  settings: "Settings & Diagnostics",
} as const;

const DRAWER_EXIT_MS = 130;

export function SlideDrawer() {
  const tab = drawerTabSig.value;
  const [renderedTab, setRenderedTab] = useState<DrawerTab>(tab);
  const [closing, setClosing] = useState(false);

  useEffect(() => {
    if (tab) {
      setRenderedTab(tab);
      setClosing(false);
      return;
    }
    if (!renderedTab) return;
    setClosing(true);
    const t = window.setTimeout(() => {
      setRenderedTab(null);
      setClosing(false);
    }, DRAWER_EXIT_MS);
    return () => window.clearTimeout(t);
  }, [tab, renderedTab]);

  if (!renderedTab) return null;

  return (
    <>
      <div
        class={`drawer-backdrop orbit-flat-scrim${closing ? " drawer-backdrop--closing" : ""}`}
        onClick={() => (drawerTabSig.value = null)}
      />
      <aside
        class={`slide-drawer orbit-flat-drawer${closing ? " slide-drawer--closing" : ""}`}
        role="dialog"
        aria-label={TITLES[renderedTab]}
      >
        <div class="drawer-head">
          <span class="drawer-title">{TITLES[renderedTab]}</span>
          <Button
            variant="ghost"
            iconOnly
            size="xs"
            class="cell-icon-btn"
            onClick={() => (drawerTabSig.value = null)}
            title="Close drawer"
            aria-label="Close drawer"
          >
            <CloseIcon size={14} />
          </Button>
        </div>
        <div class="drawer-scroll">
          {renderedTab === "launch" && <LaunchPanel />}
          {renderedTab === "usage" && <UsagePanel />}
          {renderedTab === "settings" && <SettingsPanel />}
        </div>
      </aside>
    </>
  );
}
