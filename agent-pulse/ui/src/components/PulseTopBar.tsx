import { Badge, Button, CustomSelect, LivePulse, Popover } from "../kit";
import { useEffect, useState } from "preact/hooks";
import { RANGE_LABELS, fmtAgo, fmtAgoCompact, shortenHomePath } from "../format";
import { UiIcon } from "../icons";
import {
  data,
  expandedLogUid,
  flushPendingPayload,
  lastSyncMs,
  liveSync,
  logEndMs,
  logStartMs,
  page,
  persistPrefs,
  pricingDone,
  pricingRefreshing,
  range,
  resetLiveDelay,
  runLivePoll,
  runQuery,
  scheduleLivePoll,
  selectedBucketKey,
  sourcesOpen,
  syncDone,
  syncRefreshing,
  triggerManualSync,
  triggerPricingUpdate,
} from "../state";
import type { TimeRangePreset } from "../types";

const RANGE_OPTIONS: ReadonlyArray<{ value: TimeRangePreset; label: string }> = [
  { value: "today", label: RANGE_LABELS.today },
  { value: "yesterday", label: RANGE_LABELS.yesterday },
  { value: "7d", label: RANGE_LABELS["7d"] },
  { value: "30d", label: RANGE_LABELS["30d"] },
  { value: "all", label: RANGE_LABELS.all },
];

export function PulseTopBar() {
  const [, setTick] = useState(0);
  const [notesOpen, setNotesOpen] = useState(false);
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
  const syncMs = lastSyncMs.value ?? d?.lastSyncMs ?? null;
  const syncAgo = fmtAgo(syncMs);
  const compactAgo = fmtAgoCompact(syncMs);

  return (
    <header class="orbit-topbar ap-topbar">
      <div class="ap-topbar-left">
        <CustomSelect
          class="ap-range-select"
          ariaLabel="Time range"
          options={RANGE_OPTIONS}
          value={range.value}
          onChange={(next) => {
            range.value = next;
            selectedBucketKey.value = null;
            logStartMs.value = null;
            logEndMs.value = null;
            expandedLogUid.value = null;
            page.value = 1;
            void runQuery({ savePrefs: { range: next } });
          }}
        />

        <button
          type="button"
          class={`ap-live-pill${isLive ? " is-on" : ""}`}
          aria-pressed={isLive}
          title={
            isLive
              ? `${syncAgo} · Adaptive auto-sync 2–6s (click to pause)`
              : `${syncAgo} · Auto-sync paused (click to resume)`
          }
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
          {compactAgo !== null && (
            <>
              <span class="ap-live-sep" aria-hidden="true">·</span>
              <span class="ap-live-age ap-num">{compactAgo}</span>
            </>
          )}
        </button>
      </div>

      <div class="ap-topbar-right">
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
            sourcesOpen.value = v;
            if (!v) {
              setNotesOpen(false);
              flushPendingPayload();
            }
          }}
          align="end"
          class="ap-sources-pop"
          trigger={
            <Button
              variant="subtle"
              iconOnly
              size="sm"
              class={sourcesOpen.value ? "ap-icon-btn--active" : undefined}
              title="Settings & Sources"
              aria-label="Settings & Sources"
              aria-expanded={sourcesOpen.value}
              onClick={() => {
                const next = !sourcesOpen.value;
                sourcesOpen.value = next;
                if (!next) {
                  setNotesOpen(false);
                  flushPendingPayload();
                }
              }}
            >
              <UiIcon kind="sliders" size={13} />
            </Button>
          }
        >
          <div class="ap-pop-head">
            <p class="ap-pop-title">Settings &amp; Sources</p>
          </div>

          <div class="ap-pop-stack">
            <section class="ap-pop-card">
              <div class="ap-pop-card-head">
                <span class="ap-pop-card-title">Data Sources</span>
                <span class="ap-pop-card-meta">
                  <span class="ap-num">
                    {(d?.sources ?? []).filter((s) => s.status === "active").length}/{(d?.sources ?? []).length}
                  </span>{" "}
                  active
                </span>
              </div>
              <div class="ap-src-list">
                {(d?.sources ?? []).map((s) => (
                  <div key={s.slug} class="ap-src-row">
                    <div class="ap-src-row-head">
                      <span class="ap-src-name">
                        <span class={`ap-src-dot ap-src-dot--${s.status}`} />
                        <span>{s.label}</span>
                      </span>
                      <Badge
                        tone={s.status === "active" ? "ok" : s.status === "empty" ? "warn" : "neutral"}
                        class="ap-src-badge"
                      >
                        <span>{s.status}</span>
                        <span class="ap-src-badge-sep" aria-hidden="true">·</span>
                        <span class="ap-num">{s.sourceCount}</span>
                      </Badge>
                    </div>
                    {s.paths.length > 0 ? (
                      <div class="ap-src-path-list">
                        {s.paths.map((p) => (
                          <div key={p} class="ap-src-path" title={p}>
                            {shortenHomePath(p)}
                          </div>
                        ))}
                      </div>
                    ) : (
                      <div class="ap-src-empty">Directory not found</div>
                    )}
                  </div>
                ))}
              </div>
            </section>

            <section class="ap-pop-card ap-pricing-card">
              <div class="ap-pricing-info">
                <div class="ap-pop-card-title">Pricing · cc-switch</div>
                <div class="ap-pricing-ver">{d?.pricingVersion ?? "unknown"}</div>
              </div>
              <Button
                variant="subtle"
                size="sm"
                class={`ap-pricing-btn${isPriceDone ? " orbit-btn-done" : ""}`}
                aria-busy={isUpdatingPrice}
                onClick={() => void triggerPricingUpdate()}
              >
                <UiIcon
                  kind={isPriceDone ? "check" : isUpdatingPrice ? "refresh" : "download"}
                  size={12}
                  class={isUpdatingPrice ? "orbit-spin-smooth" : isPriceDone ? "orbit-check-pop" : undefined}
                />
                <span>{isPriceDone ? "Updated" : isUpdatingPrice ? "Updating" : "Update"}</span>
              </Button>
            </section>

            <section class="ap-pop-card ap-notes-card">
              <button
                type="button"
                class="ap-notes-toggle"
                aria-expanded={notesOpen}
                onClick={() => setNotesOpen((v) => !v)}
              >
                <span class="ap-pop-card-title">Methodology &amp; Notes</span>
                <UiIcon kind="chevron" size={12} class={`ap-chart-chev${notesOpen ? " is-open" : ""}`} />
              </button>
              {notesOpen && (
                <ul class="ap-notes-list">
                  <li>
                    <strong>Timings:</strong> Antigravity &amp; OpenCode v2 are exact; estimated values carry{" "}
                    <span class="ap-num">≈</span>.
                  </li>
                  <li>
                    <strong>Cache Hit:</strong>{" "}
                    <span class="ap-num">Hits / (Fresh + Writes + Hits)</span>.
                  </li>
                  <li>
                    <strong>Privacy:</strong> Local source logs are accessed read-only.
                  </li>
                </ul>
              )}
            </section>
          </div>
        </Popover>
      </div>
    </header>
  );
}
