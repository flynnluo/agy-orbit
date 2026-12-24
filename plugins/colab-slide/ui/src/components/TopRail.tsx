import { Button, SegmentedTabs, type TabOption } from "@agy-orbit/ui";
import { isActiveQueue } from "../format";
import { CheckIcon, Logo, RefreshIcon } from "../icons";
import {
  activeSessionSig,
  confirmStopAllSig,
  drawerTabSig,
  ensureSelectedSessions,
  loadFiles,
  loadOverview,
  overviewSig,
  refreshDoneSig,
  refreshingSig,
  splitEnabledSig,
  stopAllSessions,
  wideLayoutSig,
  type DrawerTab,
} from "../state";

export function TopRail() {
  const ov = overviewSig.value;
  const usage = ov?.usage;
  const sessions = ov?.sessions || [];
  const orphans = ov?.orphans || [];
  const activeQueues = (ov?.queues || []).filter(isActiveQueue).length;
  const wide = wideLayoutSig.value;
  const drawer = drawerTabSig.value;
  const refreshing = refreshingSig.value;
  const refreshDone = refreshDoneSig.value;
  const hasStopTarget = sessions.length > 0 || orphans.length > 0;

  const toggleDrawer = (tab: Exclude<DrawerTab, null>) => {
    drawerTabSig.value = drawer === tab ? null : tab;
    if (drawerTabSig.value === "files" && activeSessionSig.value) {
      void loadFiles();
    }
  };

  const navOptions: Array<TabOption<string>> = [
    {
      value: "queue",
      title: "Queue, Profiles & Jobs",
      label: (
        <>
          Queue{activeQueues > 0 ? <span class="pill-count">{activeQueues}</span> : null}
        </>
      ),
    },
    {
      value: "files",
      title: "Remote Files",
      disabled: !activeSessionSig.value,
      label: "Files",
    },
    {
      value: "metrics",
      title: "CCU Metrics & Config",
      label: "Metrics",
    },
  ];

  return (
    <header class="top-rail orbit-glass-bar">
      <div class="top-brand-area">
        <Logo size={18} />
        <span class="brand-name">Colab Slide</span>
        {usage?.ok ? (
          <span class="ccu-pill" title="CCU balance · burn rate · estimated runway">
            <span class="ccu-bal">{usage.balance?.toFixed(2)}</span>
            <span class="sep">·</span>
            <span class="ccu-rate">{usage.rateHourly?.toFixed(2)}/h</span>
            <span class="sep">·</span>
            <span class="ccu-est">{usage.estimatedHours != null ? `${usage.estimatedHours.toFixed(1)}h` : "∞"}</span>
          </span>
        ) : (
          <span class="ccu-pill muted">CCU —</span>
        )}
      </div>

      <SegmentedTabs
        class="top-nav-area"
        ariaLabel="Workspace drawers"
        options={navOptions}
        value={drawer ?? ""}
        onChange={(tab) => toggleDrawer(tab as Exclude<DrawerTab, null>)}
      />

      <div class="top-util-area">
        {wide && sessions.length >= 2 && (
          <Button
            variant="ghost"
            size="sm"
            active={splitEnabledSig.value}
            onClick={() => {
              splitEnabledSig.value = !splitEnabledSig.value;
              if (splitEnabledSig.value) ensureSelectedSessions();
            }}
            title="Toggle 2-pane split view"
          >
            Split
          </Button>
        )}
        <Button
          variant="ghost"
          iconOnly
          size="sm"
          class={refreshDone ? "orbit-btn-done" : undefined}
          aria-busy={refreshing}
          onClick={() => void loadOverview(true, true)}
          title={refreshDone ? "Refreshed" : "Refresh control plane"}
          aria-label="Refresh control plane"
        >
          {refreshDone ? (
            <CheckIcon size={13} class="orbit-check-pop" />
          ) : (
            <RefreshIcon size={13} class={refreshing ? "orbit-spin-smooth" : undefined} />
          )}
        </Button>
      </div>

      {hasStopTarget && (
        <div class="top-danger-area">
          {confirmStopAllSig.value ? (
            <span class="confirm-inline">
              <Button variant="danger" size="xs" onClick={() => void stopAllSessions()}>
                Confirm Stop
              </Button>
              <Button variant="ghost" size="xs" onClick={() => (confirmStopAllSig.value = false)} aria-label="Cancel stop all">
                ✕
              </Button>
            </span>
          ) : (
            <Button variant="ghost" size="sm" tone="danger" onClick={() => (confirmStopAllSig.value = true)}>
              Stop All
            </Button>
          )}
        </div>
      )}
    </header>
  );
}
