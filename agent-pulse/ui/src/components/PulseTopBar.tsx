import { Button, Collapse, CustomSelect, Popover, StatusLed } from "../kit";
import { useEffect, useState } from "preact/hooks";
import {
  RANGE_LABELS,
  buildMarkdownReport,
  fmtAgo,
  fmtAgoCompact,
  fmtElapsedMs,
  shortenHomePath,
} from "../format";
import { PulseBars, UiIcon } from "../icons";
import { copyTextWithToast } from "../metrics";
import {
  agentFilter,
  clearBucketSelection,
  clearCustomWindow,
  customEndMs,
  customWindowLabel,
  data,
  expandedLogUid,
  flushPendingPayload,
  lastSyncMs,
  liveSync,
  page,
  persistPrefs,
  pricingBusySource,
  pricingDone,
  pricingError,
  range,
  resetLiveDelay,
  runLivePoll,
  runQuery,
  scheduleLivePoll,
  sourcesOpen,
  stepPeriod,
  syncDone,
  syncRefreshing,
  triggerManualSync,
  triggerPricingUpdate,
  wideSplit,
} from "../state";
import type { PricingSourceDiag, PricingSourceId, TimeRangePreset } from "../types";
import { AgentInlineStrip } from "./FilterBar";

const RANGE_OPTIONS: ReadonlyArray<{ value: TimeRangePreset; label: string }> = [
  { value: "today", label: RANGE_LABELS.today },
  { value: "24h", label: RANGE_LABELS["24h"] },
  { value: "yesterday", label: RANGE_LABELS.yesterday },
  { value: "7d", label: RANGE_LABELS["7d"] },
  { value: "30d", label: RANGE_LABELS["30d"] },
  { value: "all", label: RANGE_LABELS.all },
];

const DEFAULT_PRICING_SLOTS: ReadonlyArray<{ id: PricingSourceId; label: string }> = [
  { id: "magpie", label: "Magpie" },
  { id: "models_dev", label: "models.dev" },
  { id: "ccswitch", label: "cc-switch" },
];

export function PulseTopBar() {
  const [, setTick] = useState(0);
  const [notesOpen, setNotesOpen] = useState(false);
  const [copiedReport, setCopiedReport] = useState(false);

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
  const isWide = wideSplit.value;
  const isLive = liveSync.value;
  const isSyncing = syncRefreshing.value;
  const isSyncDone = syncDone.value;
  const busySrc = pricingBusySource.value;
  const isUpdatingAll = busySrc === "all";
  const isPriceDone = pricingDone.value;
  const syncMs = lastSyncMs.value ?? d?.lastSyncMs ?? null;
  const syncAgo = fmtAgo(syncMs);
  const compactAgo = fmtAgoCompact(syncMs);

  const diagMap = new Map<string, PricingSourceDiag>();
  for (const s of d?.pricingSources ?? []) diagMap.set(s.id, s);
  const hasPricingIssue =
    pricingError.value !== null || (d?.pricingSources ?? []).some((s) => !s.ok);

  const handleCopyReport = () => {
    if (!d) return;
    const md = buildMarkdownReport(d);
    void copyTextWithToast(md, "Copied report", 1600).then((ok) => {
      if (ok) {
        setCopiedReport(true);
        window.setTimeout(() => setCopiedReport(false), 1400);
      }
    });
  };

  const toggleLive = () => {
    const next = !liveSync.value;
    liveSync.value = next;
    persistPrefs({ liveSync: next });
    if (next) {
      resetLiveDelay();
      void runLivePoll();
    } else {
      scheduleLivePoll();
    }
  };

  const canStep = range.value !== "all" && range.value !== "24h";
  const tzMs = -new Date().getTimezoneOffset() * 60_000;
  const todayStart = Math.floor((Date.now() + tzMs) / 86_400_000) * 86_400_000 - tzMs;
  const todayEnd = todayStart + 86_400_000 - 1;
  const curEnd = customEndMs.value ?? d?.endMs ?? todayEnd;
  const canStepForward = canStep && curEnd < todayEnd - 1000;
  const isHistorical =
    !isSyncing && (range.value === "yesterday" || range.value === "all" || canStepForward);

  const liveControl = (
    <button
      type="button"
      class={`ap-live-btn${isSyncing ? " is-syncing" : isLive ? " is-on" : ""}${isHistorical ? " is-historical" : ""}`}
      aria-pressed={isLive}
      title={
        isLive
          ? `${syncAgo} · Auto-sync enabled (click to pause)`
          : `${syncAgo} · Auto-sync paused (click to resume)`
      }
      onClick={toggleLive}
    >
      <PulseBars state={isSyncing ? "syncing" : isLive ? "live" : "paused"} />
      <span class="ap-live-label">{isSyncing ? "Syncing" : isLive ? "Live" : "Paused"}</span>
      {compactAgo !== null && (
        <>
          <span class="ap-live-sep" aria-hidden="true">·</span>
          <span class="ap-live-age ap-num">{compactAgo}</span>
        </>
      )}
    </button>
  );

  return (
    <header class="ap-topbar">
      <div class="ap-topbar-inner">
        <div class="ap-topbar-left">
          <div class="ap-range-group">
            {canStep && (
              <button
                type="button"
                class="ap-step-btn"
                title="Previous period"
                aria-label="Previous period"
                onClick={() => stepPeriod(-1)}
              >
                <UiIcon kind="chevron" size={12} class="ap-step-prev" />
              </button>
            )}
            <CustomSelect
              class="ap-range-select"
              ariaLabel="Range"
              options={RANGE_OPTIONS}
              displayLabel={customWindowLabel.value ?? undefined}
              value={range.value}
              onChange={(next) => {
                clearCustomWindow();
                range.value = next;
                clearBucketSelection();
                expandedLogUid.value = null;
                page.value = 1;
                void runQuery({ savePrefs: { range: next } });
              }}
            />
            {canStep && (
              <button
                type="button"
                class="ap-step-btn"
                disabled={!canStepForward}
                title="Next period"
                aria-label="Next period"
                onClick={() => stepPeriod(1)}
              >
                <UiIcon kind="chevron" size={12} />
              </button>
            )}
          </div>

          {isWide ? (
            d && (
              <>
                <span class="ap-v-sep" aria-hidden="true" />
                <AgentInlineStrip
                  agents={d.availableAgents}
                  value={agentFilter.value}
                  onChange={(next) => {
                    agentFilter.value = next;
                    expandedLogUid.value = null;
                    page.value = 1;
                    void runQuery();
                  }}
                />
              </>
            )
          ) : (
            liveControl
          )}
        </div>

        <div class="ap-topbar-right">
          {isWide && liveControl}

          {d && (
            <Button
              variant="ghost"
              iconOnly
              size="sm"
              class={copiedReport ? "ap-btn-done" : undefined}
              title="Copy Markdown report"
              aria-label="Copy Markdown report"
              onClick={handleCopyReport}
            >
              <UiIcon
                kind={copiedReport ? "check" : "export"}
                size={14}
                class={copiedReport ? "ap-check-pop" : undefined}
              />
            </Button>
          )}

          <Button
            variant="ghost"
            iconOnly
            size="sm"
            class={isSyncDone ? "ap-btn-done" : undefined}
            aria-busy={isSyncing}
            title={isSyncDone ? "Synced" : `${syncAgo} · Sync (R)`}
            aria-label="Sync"
            onClick={() => void triggerManualSync()}
          >
            <UiIcon
              kind={isSyncDone ? "check" : "refresh"}
              size={14}
              class={isSyncing ? "ap-spin-smooth" : isSyncDone ? "ap-check-pop" : undefined}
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
                variant="ghost"
                iconOnly
                size="sm"
                class={`ap-settings-btn${sourcesOpen.value ? " ap-icon-btn--active" : ""}`}
                title="Settings"
                aria-label="Settings"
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
                <UiIcon kind="sliders" size={14} />
                {hasPricingIssue && <span class="ap-warn-dot" aria-hidden="true" />}
              </Button>
            }
          >
            <div class="ap-pop-head">
              <p class="ap-pop-title">Settings</p>
              <span class="ap-pop-meta ap-num">
                {(d?.sources ?? []).filter((s) => s.status === "active").length}/{(d?.sources ?? []).length} active
              </span>
            </div>

            <div class="ap-pop-sec">
              <div class="ap-pop-sec-k">Sources</div>
              <div class="ap-src-list">
                {(d?.sources ?? []).map((s) => (
                  <div key={s.slug} class="ap-src-row">
                    <div class="ap-src-row-head">
                      <span class="ap-src-name">
                        <StatusLed
                          tone={s.status === "active" ? "idle" : s.status === "empty" ? "aborted" : "hibernated"}
                          size="sm"
                        />
                        <span>{s.label}</span>
                      </span>
                      <span class={`ap-src-stat is-${s.status} ap-num`}>
                        {s.status} · {s.sourceCount}
                      </span>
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
            </div>

            <div class="ap-pop-sec">
              <div class="ap-pricing-head">
                <div class="ap-pricing-info">
                  <div class="ap-pop-sec-k">Pricing</div>
                  <div class="ap-pricing-ver">{d?.pricingVersion ?? "embedded"}</div>
                </div>
                <Button
                  variant="subtle"
                  size="sm"
                  disabled={busySrc !== null}
                  class={`ap-pricing-btn${isPriceDone ? " ap-btn-done" : ""}`}
                  aria-busy={isUpdatingAll}
                  onClick={() => void triggerPricingUpdate("all")}
                >
                  <UiIcon
                    kind={isPriceDone ? "check" : isUpdatingAll ? "refresh" : "download"}
                    size={12}
                    class={isUpdatingAll ? "ap-spin-smooth" : isPriceDone ? "ap-check-pop" : undefined}
                  />
                  <span>{isPriceDone ? "Updated" : isUpdatingAll ? "Updating" : "Update"}</span>
                </Button>
              </div>

              {pricingError.value && (
                <div class="ap-pricing-err" title={pricingError.value}>
                  {pricingError.value}
                </div>
              )}

              <div class="ap-price-src-list">
                {DEFAULT_PRICING_SLOTS.map((slot) => {
                  const diag = diagMap.get(slot.id);
                  const isBusy = busySrc === slot.id || busySrc === "all";
                  return (
                    <div key={slot.id} class="ap-price-src-row">
                      <div class="ap-price-src-left">
                        <StatusLed
                          tone={
                            isBusy
                              ? "streaming"
                              : !diag
                                ? "hibernated"
                                : diag.ok
                                  ? "idle"
                                  : "error"
                          }
                          size="sm"
                        />
                        <div class="ap-price-src-meta">
                          <span class="ap-price-src-name">{slot.label}</span>
                          <span class="ap-price-src-sub ap-num">
                            {isBusy
                              ? "Fetching…"
                              : diag
                                ? diag.ok
                                  ? `${diag.count} models · ${diag.mirror ?? "ok"} · ${fmtElapsedMs(diag.elapsedMs)}`
                                  : `Failed · ${fmtElapsedMs(diag.elapsedMs)}`
                                : "Not synced"}
                          </span>
                          {diag && !diag.ok && diag.error && (
                            <span class="ap-price-src-err" title={diag.error}>
                              {diag.error}
                            </span>
                          )}
                        </div>
                      </div>
                      <button
                        type="button"
                        class="ap-price-retry"
                        disabled={busySrc !== null}
                        title={`Retry ${slot.label}`}
                        aria-label={`Retry ${slot.label}`}
                        onClick={() => void triggerPricingUpdate(slot.id)}
                      >
                        <UiIcon
                          kind="refresh"
                          size={11}
                          class={busySrc === slot.id ? "ap-spin-smooth" : undefined}
                        />
                      </button>
                    </div>
                  );
                })}
              </div>
            </div>

            <div class="ap-pop-sec ap-notes-sec">
              <button
                type="button"
                class="ap-notes-toggle"
                aria-expanded={notesOpen}
                onClick={() => setNotesOpen((v) => !v)}
              >
                <span class="ap-pop-sec-k">Methodology</span>
                <UiIcon kind="chevron" size={13} class={`ap-chart-chev${notesOpen ? " is-open" : ""}`} />
              </button>
              <Collapse open={notesOpen}>
                <ul class="ap-notes-list">
                  <li>
                    <strong>Pricing:</strong> Magpie &gt; models.dev &gt; cc-switch (jsDelivr CDN
                    primary, GitHub Raw fallback).
                  </li>
                  <li>
                    <strong>Timings:</strong> Antigravity &amp; OpenCode v2 are exact; estimated
                    values carry <span class="ap-num">≈</span>.
                  </li>
                  <li>
                    <strong>Shortcuts:</strong> <span class="ap-mono">1/2/3</span> tabs ·{" "}
                    <span class="ap-mono">↑/↓</span> inspect · <span class="ap-mono">←/→</span> page ·{" "}
                    <span class="ap-mono">C</span> chart · <span class="ap-mono">R</span> sync.
                  </li>
                </ul>
              </Collapse>
            </div>
          </Popover>
        </div>
      </div>
    </header>
  );
}
