import { formatElapsed, shortModelLabel } from "../render-utils";
import {
  activeSessions,
  currentSessionKey,
  isSessionRunning,
  modelsCatalog,
  selectActiveSession,
  sessionAlerts,
  tickSec,
  viewingHistorical,
} from "../state";

export function SessionTabs() {
  const sessions = activeSessions.value;
  if (sessions.length < 2) return null;
  void tickSec.value;
  const alerts = sessionAlerts.value;
  const activeKey = currentSessionKey.value;
  const isHist = Boolean(viewingHistorical.value);
  const catalog = modelsCatalog.value;

  return (
    <nav class="ps-tabs" aria-label="Active sessions">
      {sessions.map((s) => {
        const isActive = s.sessionKey === activeKey && !isHist;
        const alert = isActive ? undefined : alerts[s.sessionKey];
        const cls = [
          "ps-tab",
          isActive ? "is-active" : "",
          alert === "ui" ? "alert-ui" : alert === "err" ? "alert-err" : "",
        ]
          .filter(Boolean)
          .join(" ");
        return (
          <button
            key={s.sessionKey}
            type="button"
            class={cls}
            title={`${s.title} (${s.status} · ${shortModelLabel(s.model, catalog)})`}
            onClick={() => void selectActiveSession(s.sessionKey)}
          >
            <span class={`ps-status-dot is-${s.status}`} />
            <span class="ps-tab-title">{s.title}</span>
            {s.activeRun && isSessionRunning(s.status) && (
              <span class="ps-tab-time">{formatElapsed(s.activeRun.startedAt)}</span>
            )}
            {alert && <span class={`ps-tab-badge ${alert}`} />}
          </button>
        );
      })}
    </nav>
  );
}
