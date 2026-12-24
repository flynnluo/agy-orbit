import { Button } from "../kit";
import { balanceLevel, isActiveQueue, runwayLevel, type Tone } from "../format";
import { CheckIcon, GearIcon, Logo, RefreshIcon } from "../icons";
import {
  drawerTabSig,
  loadOverview,
  overviewSig,
  refreshDoneSig,
  refreshingSig,
  type DrawerTab,
} from "../state";

export function TopRail() {
  const ov = overviewSig.value;
  const usage = ov?.usage;
  const settings = ov?.settings;
  const activeQueues = (ov?.queues || []).filter(isActiveQueue).length;
  const activeJobs = (ov?.jobs || []).filter((j) => !["completed", "failed", "cancelled"].includes(j.status)).length;
  const launchCount = activeQueues + activeJobs;
  const drawer = drawerTabSig.value;
  const refreshing = refreshingSig.value;
  const refreshDone = refreshDoneSig.value;

  const bal = usage?.ok && typeof usage.balance === "number" ? usage.balance : null;
  const rate = usage?.ok && typeof usage.rateHourly === "number" ? usage.rateHourly : 0;
  const balLvl = settings ? balanceLevel(bal, settings) : { tone: "muted" as Tone, tag: "N/A" };
  const runLvl = runwayLevel(usage?.estimatedHours, Boolean(usage?.ok));

  const toggleDrawer = (tab: Exclude<DrawerTab, null>) => {
    drawerTabSig.value = drawer === tab ? null : tab;
  };

  return (
    <header class="top-header orbit-flat-bar">
      <div class="top-brand-area">
        <Logo size={18} />
        <span class="brand-name">Colab Slide</span>
      </div>

      <div class="top-header-right">
        <button
          type="button"
          class={`ccu-pill ${drawer === "usage" ? "active" : ""}`}
          aria-pressed={drawer === "usage"}
          onClick={() => toggleDrawer("usage")}
          title={`CCU balance (${balLvl.tag}) · burn rate · runway (${runLvl.tag})`}
        >
          {usage?.ok ? (
            <>
              <span class={`ccu-bal tone-${balLvl.tone}`}>{usage.balance?.toFixed(2)}</span>
              <span class="sep">·</span>
              <span class={`ccu-rate ${rate > 0 ? "is-active" : ""}`}>{rate.toFixed(2)}/h</span>
              <span class="sep ccu-est">·</span>
              <span class={`ccu-est tone-${runLvl.tone}`}>
                {usage.estimatedHours != null ? `${usage.estimatedHours.toFixed(1)}h` : "∞"}
              </span>
            </>
          ) : (
            <span>CCU —</span>
          )}
        </button>

        <Button
          variant="subtle"
          size="sm"
          active={drawer === "launch"}
          class="top-launch-btn"
          aria-pressed={drawer === "launch"}
          onClick={() => toggleDrawer("launch")}
          title="Launch on Web, adopt orphan, jobs, profiles & CLI queue"
        >
          <span>Launch</span>
          {launchCount > 0 ? <span class="pill-count">{launchCount}</span> : null}
        </Button>

        <Button
          variant="subtle"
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

        <Button
          variant="subtle"
          iconOnly
          size="sm"
          active={drawer === "settings"}
          aria-pressed={drawer === "settings"}
          onClick={() => toggleDrawer("settings")}
          title="Settings & Diagnostics"
          aria-label="Settings & Diagnostics"
        >
          <GearIcon size={14} />
        </Button>
      </div>
    </header>
  );
}
