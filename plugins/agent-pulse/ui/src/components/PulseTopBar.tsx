import { Badge, Button, LivePulse, Popover, TopBar } from "@agy-orbit/ui";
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
      if (document.hidden) {
        stop();
      } else {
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
      titleAddon={
        <Popover
          open={helpOpen.value}
          onOpenChange={(v) => {
            sourcesOpen.value = false;
            helpOpen.value = v;
          }}
          align="start"
          trigger={
            <Button
              variant="ghost"
              iconOnly
              size="sm"
              title="Metric definitions"
              aria-label="Metric definitions"
              onClick={() => {
                const next = !helpOpen.value;
                sourcesOpen.value = false;
                helpOpen.value = next;
              }}
            >
              <UiIcon kind="info" size={13} />
            </Button>
          }
        >
          <p class="ap-pop-title">Metric Definitions</p>
          <div class="ap-help-note">
            Tier 1 native timings (Antigravity, OpenCode v2) show exact TTFT and streaming TPS including thinking
            tokens. Estimated values (Pi, Codex, OpenCode v1) carry the ≈ prefix.
          </div>
          <div class="ap-help-note">
            Cache Hit Rate = Cache Hits / (Fresh Input + Cache Writes + Cache Hits). Source logs are strictly
            read-only.
          </div>
        </Popover>
      }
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

          <Button
            variant="subtle"
            iconOnly
            size="sm"
            class={isPriceDone ? "orbit-btn-done" : undefined}
            aria-busy={isUpdatingPrice}
            title={
              isPriceDone
                ? `Pricing updated (${d?.pricingVersion ?? "latest"})`
                : isUpdatingPrice
                  ? "Updating pricing from cc-switch…"
                  : `Update pricing from cc-switch (${d?.pricingVersion ?? "unknown"})`
            }
            aria-label="Update pricing from cc-switch"
            onClick={() => void triggerPricingUpdate()}
          >
            <UiIcon
              kind={isPriceDone ? "check" : isUpdatingPrice ? "refresh" : "download"}
              size={13}
              class={isUpdatingPrice ? "orbit-spin-smooth" : isPriceDone ? "orbit-check-pop" : undefined}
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
                title="Detected data sources"
                aria-label="Detected data sources"
                onClick={() => {
                  const next = !sourcesOpen.value;
                  helpOpen.value = false;
                  sourcesOpen.value = next;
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
              <span>Pricing · cc-switch</span>
              <Badge>{d?.pricingVersion ?? "unknown"}</Badge>
            </div>
          </Popover>
        </>
      }
    />
  );
}
