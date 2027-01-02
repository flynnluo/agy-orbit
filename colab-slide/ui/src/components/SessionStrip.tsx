import { Button, InlineConfirm, StatusLed } from "../kit";
import { isHighMemSession } from "../format";
import { CloseIcon } from "../icons";
import {
  activeSessionSig,
  callUiAction,
  confirmStopAllSig,
  dismissAlert,
  dismissedAlertsSig,
  ensureSelectedSessions,
  loadOverview,
  overviewSig,
  secondarySessionSig,
  selectSession,
  showToast,
  splitEnabledSig,
  stopAllSessions,
  wideLayoutSig,
} from "../state";

export function SessionStrip() {
  const ov = overviewSig.value;
  if (!ov) return null;
  const sessions = ov.sessions || [];
  const orphans = ov.orphans || [];
  const pending = ov.pendingCleanupJobs || [];
  const dismissed = dismissedAlertsSig.value;
  const activeAlerts = (ov.alerts || [])
    .filter((a) => (a.level === "error" || a.level === "warning") && !dismissed.has(a.id))
    .slice(-2);
  const active = activeSessionSig.value;
  const secondary = secondarySessionSig.value;
  const wide = wideLayoutSig.value;
  const split = splitEnabledSig.value && sessions.length >= 2;
  const showStrip = sessions.length >= 2 || orphans.length > 0 || pending.length > 0 || activeAlerts.length > 0;

  if (!showStrip) return null;

  const adopt = async (endpoint: string) => {
    try {
      await callUiAction("adopt_orphan", { endpoint });
      showToast(`Adopted ${endpoint.slice(0, 12)}…`);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const dismissCleanup = async (jobId: string) => {
    try {
      await callUiAction("job_dismiss_cleanup", { jobId });
      await loadOverview(false);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div class="strip-wrap">
      {activeAlerts.map((al) => (
        <div key={al.id} class={`alert-banner ${al.level === "error" ? "err" : "warn"}`} role="status">
          <span class="alert-banner-msg">{al.message}</span>
          <Button
            variant="ghost"
            iconOnly
            size="xs"
            onClick={() => dismissAlert(al.id)}
            title="Dismiss alert"
            aria-label="Dismiss alert"
          >
            <CloseIcon size={12} />
          </Button>
        </div>
      ))}

      {pending.length > 0 && (
        <div class="alert-banner warn">
          <span>
            Pending cleanup VM{pending.length > 1 ? ` (${pending.length})` : ""} from job <code>{pending[0].jobId}</code> ({pending[0].endpoint})
          </span>
          <span class="row-gap">
            <Button
              variant="danger"
              size="xs"
              onClick={() =>
                void callUiAction("stop", { endpoint: pending[0].endpoint })
                  .then(() => loadOverview(false))
                  .catch((err) => showToast(err instanceof Error ? err.message : String(err)))
              }
            >
              Stop VM
            </Button>
            <Button variant="ghost" size="xs" onClick={() => void dismissCleanup(pending[0].jobId)}>
              Dismiss
            </Button>
          </span>
        </div>
      )}

      {(sessions.length >= 2 || orphans.length > 0) && (
        <div class="session-strip-bar">
          <div class="session-strip" role="tablist" aria-label="Active Colab sessions">
            {sessions.map((s) => {
              const isPrimary = s.name === active;
              const isSecond = split && s.name === secondary;
              const isHm = isHighMemSession(s);
              return (
                <button
                  key={s.name}
                  class={`sess-chip ${isPrimary ? "active" : ""} ${isSecond ? "secondary" : ""}`}
                  onClick={() => selectSession(s.name, "primary")}
                  title={`${s.name} · ${s.hardwareLabel} (${s.shapeLabel}) · ${s.status}`}
                >
                  <StatusLed tone={s.status === "busy" ? "streaming" : "idle"} size="sm" />
                  <span class="chip-name">{s.name}</span>
                  <span class="chip-hw">{s.hardwareLabel}</span>
                  {isHm && <span class="hm-badge" title="High-RAM machine shape">HM</span>}
                  {split && isPrimary ? <span class="chip-badge pane-a">A</span> : null}
                  {isSecond ? <span class="chip-badge">B</span> : null}
                </button>
              );
            })}

            {orphans.map((o) => (
              <button
                key={o.endpoint}
                class="sess-chip orphan"
                onClick={() => void adopt(o.endpoint)}
                title={`Orphan assignment ${o.endpoint} — click to adopt`}
              >
                <StatusLed tone="aborted" size="sm" />
                <span class="chip-name">Adopt {o.hardwareLabel}</span>
                <span class="chip-hw">{o.endpoint}</span>
              </button>
            ))}
          </div>

          <div class="strip-acts">
            {wide && sessions.length >= 2 && (
              <Button
                variant="subtle"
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
            {confirmStopAllSig.value ? (
              <InlineConfirm
                label="Stop All"
                cancelLabel="Cancel stop all"
                onConfirm={() => void stopAllSessions()}
                onCancel={() => (confirmStopAllSig.value = false)}
              />
            ) : (
              <Button variant="subtle" size="sm" tone="danger" onClick={() => (confirmStopAllSig.value = true)}>
                Stop All
              </Button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
