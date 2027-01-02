import { Button, StatusLed } from "../kit";
import { balanceLevel, isActiveQueue, runwayLevel, type Tone } from "../format";
import { CheckIcon, KeyboardIcon, RefreshIcon, SlidersIcon } from "../icons";
import {
  drawerTabSig,
  loadOverview,
  overviewSig,
  refreshDoneSig,
  refreshingSig,
  showShortcutsSig,
  type DrawerTab,
} from "../state";
import { WatchCountdown } from "./WatchCountdown";

export function TopRail() {
  const ov = overviewSig.value;
  const usage = ov?.usage;
  const settings = ov?.settings;
  const activeQueues = (ov?.queues || []).filter(isActiveQueue).length;
  const activeJobs = (ov?.jobs || []).filter((j) => !["completed", "failed", "cancelled"].includes(j.status)).length;
  const isWatching = Boolean(ov?.webWatch?.active);
  const launchCount = activeQueues + activeJobs;
  const drawer = drawerTabSig.value;
  const refreshing = refreshingSig.value;
  const refreshDone = refreshDoneSig.value;

  const bal = usage?.ok && typeof usage.balance === "number" ? usage.balance : null;
  const rate = usage?.ok && typeof usage.rateHourly === "number" ? usage.rateHourly : 0;
  const balLvl = settings ? balanceLevel(bal, settings) : { tone: "muted" as Tone, tag: "N/A" };
  const runLvl = runwayLevel(usage?.estimatedHours, Boolean(usage?.ok));
  const usageErr = usage && !usage.ok ? (usage.error || "Usage unavailable") : null;
  const diag = ov?.diagnostics;
  const diagErr = diag && (!diag.ok || diag.auth?.ok === false)
    ? (diag.auth?.error || diag.error || "Diagnostics issue detected")
    : null;
  const watchExpiresAt = isWatching ? ov?.webWatch?.expiresAt : undefined;

  const toggleDrawer = (tab: Exclude<DrawerTab, null>) => {
    drawerTabSig.value = drawer === tab ? null : tab;
  };

  return (
    <header class="top-header cs-flat-bar">
      <button
        type="button"
        class={`ccu-pill ${drawer === "usage" ? "active" : ""} ${usageErr ? "is-err" : ""}`}
        aria-pressed={drawer === "usage"}
        onClick={() => toggleDrawer("usage")}
        title={
          usageErr
            ? `CCU error: ${usageErr}`
            : `CCU balance (${balLvl.tag}) · burn rate · runway (${runLvl.tag})`
        }
      >
        {usage?.ok ? (
          <>
            <span class={`ccu-pill-dot tone-${balLvl.tone}`} aria-hidden="true" />
            <span class={`ccu-bal tone-${balLvl.tone}`}>{usage.balance?.toFixed(2)}</span>
            <span class="sep">·</span>
            <span class={`ccu-rate ${rate > 0 ? "is-active" : ""}`}>{rate.toFixed(2)}/h</span>
            <span class="sep ccu-est">·</span>
            <span class={`ccu-est tone-${runLvl.tone}`}>
              {usage.estimatedHours != null ? `${usage.estimatedHours.toFixed(1)}h` : "∞"}
            </span>
          </>
        ) : usageErr ? (
          <>
            <StatusLed tone="error" size="sm" />
            <span class="ccu-bal tone-err">CCU err</span>
          </>
        ) : (
          <span>CCU —</span>
        )}
      </button>

      <div class="top-header-right">
        <Button
          variant="subtle"
          size="sm"
          active={drawer === "launch"}
          class={`top-launch-btn${isWatching ? " is-watching" : ""}`}
          aria-pressed={drawer === "launch"}
          onClick={() => toggleDrawer("launch")}
          title="Launch on Web, adopt orphan, jobs, profiles & CLI queue (⌘⇧L)"
        >
          {isWatching ? (
            <StatusLed tone="streaming" size="sm" />
          ) : launchCount > 0 ? (
            <StatusLed tone="tooling" size="sm" />
          ) : null}
          <span>
            {isWatching ? (
              <>
                Watching
                {watchExpiresAt ? <WatchCountdown expiresAt={watchExpiresAt} /> : null}
              </>
            ) : (
              "Launch"
            )}
          </span>
          {launchCount > 0 ? <span class="pill-count">{launchCount}</span> : null}
        </Button>

        <Button
          variant="subtle"
          iconOnly
          size="sm"
          class={refreshDone ? "cs-btn-done" : undefined}
          aria-busy={refreshing}
          onClick={() => void loadOverview(true, true)}
          title={refreshDone ? "Refreshed" : "Refresh control plane"}
          aria-label="Refresh control plane"
        >
          {refreshDone ? (
            <CheckIcon size={15} class="cs-check-pop" />
          ) : (
            <RefreshIcon size={15} class={refreshing ? "cs-spin-smooth" : undefined} />
          )}
        </Button>

        <Button
          variant="subtle"
          iconOnly
          size="sm"
          active={showShortcutsSig.value}
          aria-pressed={showShortcutsSig.value}
          onClick={() => (showShortcutsSig.value = !showShortcutsSig.value)}
          title="Keyboard shortcuts (?)"
          aria-label="Keyboard shortcuts"
        >
          <KeyboardIcon size={14} />
        </Button>

        <Button
          variant="subtle"
          iconOnly
          size="sm"
          class={`top-settings-btn${diagErr ? " has-err" : ""}`}
          active={drawer === "settings"}
          aria-pressed={drawer === "settings"}
          onClick={() => toggleDrawer("settings")}
          title={diagErr ? `Settings & Diagnostics (⌘,) — ${diagErr}` : "Settings & Diagnostics (⌘,)"}
          aria-label="Settings & Diagnostics"
        >
          <SlidersIcon size={15} />
        </Button>
      </div>
    </header>
  );
}
