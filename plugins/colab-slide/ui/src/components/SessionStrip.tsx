import { Button } from "@agy-orbit/ui";
import { isHighMemSession } from "../format";
import {
  activeSessionSig,
  callUiAction,
  loadOverview,
  overviewSig,
  secondarySessionSig,
  selectSession,
  showToast,
  splitEnabledSig,
} from "../state";

export function SessionStrip() {
  const ov = overviewSig.value;
  if (!ov) return null;
  const sessions = ov.sessions || [];
  const orphans = ov.orphans || [];
  const pending = ov.pendingCleanupJobs || [];
  const active = activeSessionSig.value;
  const secondary = secondarySessionSig.value;
  const split = splitEnabledSig.value && sessions.length >= 2;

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

  if (sessions.length === 0 && orphans.length === 0 && pending.length === 0) return null;

  return (
    <div class="strip-wrap">
      {pending.length > 0 && (
        <div class="alert-banner warn">
          <span>
            Pending cleanup VM from job <code>{pending[0].jobId}</code> ({pending[0].endpoint})
          </span>
          <span class="row-gap">
            <Button
              variant="danger"
              size="xs"
              onClick={() => void callUiAction("stop", { endpoint: pending[0].endpoint }).then(() => loadOverview(false))}
            >
              Stop VM
            </Button>
            <Button variant="ghost" size="xs" onClick={() => void dismissCleanup(pending[0].jobId)}>
              Dismiss
            </Button>
          </span>
        </div>
      )}

      {(sessions.length > 0 || orphans.length > 0) && (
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
                <span class={`led ${s.status === "busy" ? "busy" : "ok"}`} />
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
              <span class="led warn" />
              <span class="chip-name">? {o.hardwareLabel}</span>
              <span class="chip-hw">{o.endpoint}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
