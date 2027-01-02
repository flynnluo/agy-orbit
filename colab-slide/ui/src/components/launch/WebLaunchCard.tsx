import { Button, StatusLed } from "../../kit";
import { ExternalIcon, RefreshIcon } from "../../icons";
import { callUiAction, loadOverview, refreshingSig, showToast } from "../../state";
import type { SessionInfo, WebWatchState } from "../../types";
import { WatchCountdown } from "../WatchCountdown";

export function WebLaunchCard({
  defaultWebUrl,
  watch,
  orphans,
  webName,
  onWebNameChange,
  onOpenWebAndWatch,
}: {
  defaultWebUrl: string;
  watch?: WebWatchState | null;
  orphans: SessionInfo[];
  webName: string;
  onWebNameChange: (v: string) => void;
  onOpenWebAndWatch: (url: string, opts?: { name?: string; profile?: string }) => Promise<void>;
}) {
  const adoptOrphan = async (endpoint: string) => {
    try {
      await callUiAction("adopt_orphan", {
        endpoint,
        ...(webName.trim() ? { name: webName.trim() } : {}),
      });
      onWebNameChange("");
      showToast(`Adopted ${endpoint.slice(0, 12)}…`);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <section class="card">
      <div class="card-head">
        <span>Web Launch &amp; Watch</span>
        <span class="ui-badge tone-ok">Priority</span>
      </div>
      <div class="muted-note">
        Opens Colab Web and watches for 3 min to auto-adopt the new runtime with zero CLI 429 risk.
      </div>
      <div class="builder-row">
        <input
          class="input xs grow"
          placeholder="Session name (auto: web-<hw>-1)"
          value={webName}
          onInput={(e) => onWebNameChange((e.target as HTMLInputElement).value)}
        />
      </div>
      <div class="launch-actions">
        <Button
          variant="primary"
          size="sm"
          class="launch-web-btn"
          onClick={() => void onOpenWebAndWatch(defaultWebUrl, { name: webName })}
        >
          <span>Open Colab Web</span>
          <ExternalIcon size={12} />
        </Button>
        <Button
          variant="subtle"
          size="sm"
          class="launch-sync-btn"
          aria-busy={refreshingSig.value}
          onClick={() => void loadOverview(true, true)}
        >
          <RefreshIcon size={14} class={refreshingSig.value ? "cs-spin-smooth" : undefined} />
          <span>Sync</span>
        </Button>
      </div>

      {watch?.active && (
        <div class="watch-banner">
          <span class="row-gap" style={{ minWidth: 0 }}>
            <StatusLed tone="streaming" size="sm" />
            <span class="watch-txt">
              Watching{watch.preferredName ? ` '${watch.preferredName}'` : ""}
              {watch.expiresAt ? <WatchCountdown expiresAt={watch.expiresAt} /> : null}
            </span>
          </span>
          <Button variant="ghost" size="xs" tone="danger" onClick={() => void callUiAction("web_watch_stop")}>
            Stop
          </Button>
        </div>
      )}

      {orphans.length > 0 && (
        <div class="hw-list">
          <div class="hw-section-lbl">DETECTED TO ADOPT · {orphans.length}</div>
          {orphans.map((o) => (
            <div key={o.endpoint} class="orphan-row">
              <div class="row-gap" style={{ minWidth: 0 }}>
                <StatusLed tone="aborted" size="sm" />
                <span class="hw-name">{o.hardwareLabel}</span>
                <span class="hw-detail">{o.endpoint}</span>
              </div>
              <Button variant="primary" size="xs" onClick={() => void adoptOrphan(o.endpoint)}>
                Adopt
              </Button>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
