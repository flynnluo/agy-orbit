import { Badge, Button, LivePulse, Popover, TopBar } from "../kit";
import { useEffect, useState } from "preact/hooks";
import { fmtAgo } from "../format";
import { BrandPulseIcon, UiIcon } from "../icons";
import {
  data,
  helpOpen,
  lastSyncMs,
  liveSync,
  persistPrefs,
  pricingDone,
  pricingRefreshing,
  resetLiveDelay,
  runLivePoll,
  scheduleLivePoll,
  sourcesOpen,
  syncDone,
  syncRefreshing,
  triggerManualSync,
  triggerPricingUpdate,
} from "../state";

export function PulseTopBar() {
  const [, setTick] = useState(0);
  useEffect(() => {
    let id: number | null = null;
    const stop = () => {
      if (id !== null) {
        window.clearInterval(id);
        id = null;
      }
    };
    const start = () => {
      if (id === null && !document.hidden) {
        id = window.setInterval(() => setTick((t) => t + 1), 15_000);
      }
    };
    const onVisibility = () => {
      if (document.hidden) stop();
      else {
        setTick((t) => t + 1);
        start();
      }
    };
    start();
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      stop();
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);

  const d = data.value;
  const isLive = liveSync.value;
  const isSyncing = syncRefreshing.value;
  const isSyncDone = syncDone.value;
  const isUpdatingPrice = pricingRefreshing.value;
  const isPriceDone = pricingDone.value;
  const syncAgo = fmtAgo(lastSyncMs.value ?? d?.lastSyncMs ?? null);

  return (
    <TopBar
      class="ap-topbar"
      leading={<BrandPulseIcon size={18} />}
      title="Agent Pulse"
      trailing={
        <>
          <Button
            variant="subtle"
            size="sm"
            class={`ap-live-btn${isLive ? " is-on" : ""}`}
            title={isLive ? "Adaptive auto-sync 2–6s (click to pause)" : "Auto-sync paused (click to resume)"}
            onClick={() => {
              const next = !liveSync.value;
              liveSync.value = next;
              persistPrefs({ liveSync: next });
              if (next) {
                resetLiveDelay();
                void runLivePoll();
              } else {
                scheduleLivePoll();
              }
            }}
          >
            <LivePulse live={isLive} />
            <span class="ap-live-label">{isLive ? "Live" : "Paused"}</span>
          </Button>

          <Button
            variant="subtle"
            iconOnly
            size="sm"
            class={isSyncDone ? "orbit-btn-done" : undefined}
            aria-busy={isSyncing}
            title={isSyncDone ? "Synced just now" : `${syncAgo} · Sync logs now`}
            aria-label="Sync logs now"
            onClick={() => void triggerManualSync()}
          >
            <UiIcon
              kind={isSyncDone ? "check" : "refresh"}
              size={13}
              class={isSyncing ? "orbit-spin-smooth" : isSyncDone ? "orbit-check-pop" : undefined}
            />
          </Button>

          <Popover
            open={sourcesOpen.value}
            onOpenChange={(v) => {
              helpOpen.value = false;
              sourcesOpen.value = v;
            }}
            align="end"
            trigger={
              <Button
                variant={sourcesOpen.value ? "primary" : "subtle"}
                iconOnly
                size="sm"
                title="Sources, pricing & definitions"
                aria-label="Sources, pricing & definitions"
                onClick={() => {
                  helpOpen.value = false;
                  sourcesOpen.value = !sourcesOpen.value;
                }}
              >
                <UiIcon kind="sliders" size={13} />
              </Button>
            }
          >
            <p class="ap-pop-title">Local Data Sources</p>
            {(d?.sources ?? []).map((s) => (
              <div key={s.slug} class="ap-src-row">
                <div style={{ minWidth: 0 }}>
                  <div>
                    <span class={`ap-src-dot ap-src-dot--${s.status}`} />
                    <strong>{s.label}</strong>
                  </div>
                  <div class="ap-src-path">{s.paths.length > 0 ? s.paths.join(", ") : "Directory not found"}</div>
                </div>
                <Badge tone={s.status === "active" ? "ok" : s.status === "empty" ? "warn" : "neutral"}>
                  {s.status} · {s.sourceCount}
                </Badge>
              </div>
            ))}
            <div class="ap-src-foot">
              <span>Pricing · cc-switch ({d?.pricingVersion ?? "unknown"})</span>
              <Button
                variant="subtle"
                size="sm"
                class={isPriceDone ? "orbit-btn-done" : undefined}
                aria-busy={isUpdatingPrice}
                onClick={() => void triggerPricingUpdate()}
              >
                <UiIcon
                  kind={isPriceDone ? "check" : isUpdatingPrice ? "refresh" : "download"}
                  size={11}
                  class={isUpdatingPrice ? "orbit-spin-smooth" : isPriceDone ? "orbit-check-pop" : undefined}
                />
                <span>{isPriceDone ? "Updated" : isUpdatingPrice ? "Updating" : "Update"}</span>
              </Button>
            </div>
            <div class="ap-help-note" style={{ marginTop: "8px", paddingTop: "8px", borderTop: "1px solid var(--agy-border)" }}>
              Native timings (Antigravity, OpenCode v2) are exact; estimated values carry ≈. Cache Hit = Hits / (Fresh + Writes + Hits). Source logs are read-only.
            </div>
          </Popover>
        </>
      }
    />
  );
}
