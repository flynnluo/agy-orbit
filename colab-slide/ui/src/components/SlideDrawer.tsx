import { Button } from "../kit";
import { CloseIcon } from "../icons";
import { drawerTabSig } from "../state";
import { LaunchPanel } from "./LaunchPanel";
import { SettingsPanel } from "./SettingsPanel";
import { UsagePanel } from "./UsagePanel";

const TITLES = {
  launch: "Launch, Profiles & Jobs",
  usage: "CCU Usage & Trend",
  settings: "Settings & Diagnostics",
} as const;

export function SlideDrawer() {
  const tab = drawerTabSig.value;
  if (!tab) return null;

  return (
    <>
      <div
        class="drawer-backdrop orbit-flat-scrim"
        onClick={() => (drawerTabSig.value = null)}
      />
      <aside
        class="slide-drawer orbit-flat-drawer"
        role="dialog"
        aria-label={TITLES[tab]}
      >
        <div class="drawer-head">
          <span class="drawer-title">{TITLES[tab]}</span>
          <Button
            variant="ghost"
            iconOnly
            size="xs"
            class="cell-icon-btn"
            onClick={() => (drawerTabSig.value = null)}
            title="Close drawer"
            aria-label="Close drawer"
          >
            <CloseIcon size={13} />
          </Button>
        </div>
        <div class="drawer-scroll">
          {tab === "launch" && <LaunchPanel />}
          {tab === "usage" && <UsagePanel />}
          {tab === "settings" && <SettingsPanel />}
        </div>
      </aside>
    </>
  );
}
