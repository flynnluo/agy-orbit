import { CloseIcon } from "../icons";
import { shortModelLabel } from "../render-utils";
import {
  activeSessions,
  armDeleteHistory,
  clearPendingDelete,
  currentSessionKey,
  deleteHistoricalSession,
  historicalSessions,
  isSessionRunning,
  modelsCatalog,
  openHistoricalPreview,
  openOverlay,
  pendingDeleteFilePath,
  selectActiveSession,
  viewingHistorical,
} from "../state";

export function SessionsDrawer() {
  if (openOverlay.value !== "sessions") return null;
  const active = activeSessions.value;
  const historical = historicalSessions.value;
  const catalog = modelsCatalog.value;
  const curKey = currentSessionKey.value;
  const curHist = viewingHistorical.value?.filePath ?? null;
  const pendingDel = pendingDeleteFilePath.value;

  return (
    <section
      class="orbit-glass-popover ps-drawer"
      aria-label="Sessions"
      onClick={(e) => e.stopPropagation()}
    >
      <div class="ps-drawer-head">
        <strong>Sessions</strong>
        <button
          type="button"
          class="ps-link-btn"
          onClick={() => {
            clearPendingDelete();
            openOverlay.value = null;
          }}
        >
          Close
        </button>
      </div>

      <div class="ps-drawer-sec">Active RPC sessions ({active.length})</div>
      {active.length === 0 ? (
        <div class="ps-drawer-empty">No active sessions</div>
      ) : (
        active.map((s) => {
          const modeTag = s.mode === "readonly" ? "read-only" : s.mode === "write" ? "write" : "default";
          const selected = s.sessionKey === curKey && !curHist;
          return (
            <button
              key={s.sessionKey}
              type="button"
              class={`ps-session-item${selected ? " is-active" : ""}`}
              onClick={() => {
                openOverlay.value = null;
                void selectActiveSession(s.sessionKey);
              }}
            >
              <span class={`ps-status-dot is-${s.status}`} />
              <div class="ps-session-item-main">
                <div class="ps-session-item-title">{s.title}</div>
                <div class="ps-session-item-meta">
                  {s.status} · {modeTag} · {shortModelLabel(s.model, catalog)} · {s.thinkingLevel || "?"} · {s.messageCount} msgs
                </div>
              </div>
            </button>
          );
        })
      )}

      <div class="ps-drawer-sec">History ({historical.length})</div>
      {historical.length === 0 ? (
        <div class="ps-drawer-empty">No history found under ~/.pi/agent/sessions/</div>
      ) : (
        historical.map((h) => {
          const d = new Date(h.mtimeMs);
          const stamp = `${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")} ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
          const activeMatch = h.activeSessionKey ? active.find((s) => s.sessionKey === h.activeSessionKey) : undefined;
          const isBusy = Boolean(activeMatch && isSessionRunning(activeMatch.status));
          const isConfirming = pendingDel === h.filePath;
          return (
            <div key={h.filePath} class="ps-session-row">
              <button
                type="button"
                class={`ps-session-item${curHist === h.filePath ? " is-active" : ""}`}
                onClick={() => {
                  clearPendingDelete();
                  openOverlay.value = null;
                  if (h.activeSessionKey) void selectActiveSession(h.activeSessionKey);
                  else void openHistoricalPreview(h);
                }}
              >
                <div class="ps-session-item-main">
                  <div class="ps-session-item-title">{h.activeSessionKey ? `● ${h.title}` : h.title}</div>
                  <div class="ps-session-item-meta">
                    {stamp} · {shortModelLabel(h.model, catalog)} · {h.messageCount} msgs
                  </div>
                </div>
              </button>
              <button
                type="button"
                class={`ps-del-btn${isConfirming ? " is-confirming" : ""}`}
                disabled={isBusy}
                aria-label={isConfirming ? "Confirm delete" : "Delete historical session"}
                title={
                  isBusy
                    ? "Stop the active session before deleting"
                    : isConfirming
                      ? "Click again to move this session to Trash"
                      : "Delete historical session"
                }
                onClick={(e) => {
                  e.stopPropagation();
                  if (isBusy) return;
                  if (!isConfirming) {
                    armDeleteHistory(h.filePath);
                    return;
                  }
                  clearPendingDelete();
                  void deleteHistoricalSession(h.filePath);
                }}
              >
                {isConfirming ? "Delete?" : <CloseIcon size={12} />}
              </button>
            </div>
          );
        })
      )}
    </section>
  );
}
