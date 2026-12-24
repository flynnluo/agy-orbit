import { Button } from "@agy-orbit/ui";
import { CaretDownIcon, CheckIcon, CloseIcon, PiMark, PlusIcon, RefreshIcon } from "../icons";
import {
  activeSessions,
  closeActiveSession,
  currentDetail,
  openInspectPanel,
  openOverlay,
  refreshDone,
  refreshing,
  refreshLists,
  triggerManualRefresh,
  viewingHistorical,
} from "../state";

export function SliceTopBar() {
  const active = currentDetail.value;
  const hist = !active ? viewingHistorical.value : null;
  const isRefreshing = refreshing.value;
  const isDone = refreshDone.value;

  const title = active
    ? active.title
    : hist
      ? hist.title
      : activeSessions.value.length > 0
        ? "Select session"
        : "Pi Slice";
  const status = active ? active.status : hist ? "history" : "idle";
  const dotClass = `ps-status-dot is-${active ? active.status : "idle"}`;
  const modeLabel = active
    ? active.mode === "readonly"
      ? "read-only"
      : active.mode === "write"
        ? "write"
        : "default"
    : null;
  const modeClass =
    active?.mode === "readonly"
      ? "ps-mode-badge is-readonly"
      : active?.mode === "write"
        ? "ps-mode-badge is-write"
        : "ps-mode-badge";

  return (
    <header class="orbit-glass-bar ps-topbar">
      <button
        type="button"
        class="ps-session-btn"
        title={active ? `${active.title}\n${active.cwd}\nid=${active.sessionId}` : hist ? hist.filePath : "Switch or browse sessions"}
        onClick={(e) => {
          e.stopPropagation();
          const willOpen = openOverlay.value !== "sessions";
          openInspectPanel.value = null;
          openOverlay.value = willOpen ? "sessions" : null;
          if (willOpen) void refreshLists();
        }}
      >
        <PiMark size={15} />
        <span class={dotClass} title={status} />
        <span class="ps-session-title">{title}</span>
        <span class={`ps-status-pill is-${status}`}>{status}</span>
        {modeLabel && (
          <span
            class={modeClass}
            title={
              active?.mode === "readonly"
                ? "Read-only: read, grep, find, ls only (--no-mcp, !cmd disabled)"
                : active?.mode === "write"
                  ? "Write mode: edits scoped to session working directory"
                  : "Default mode: standard pi tools and MCP config"
            }
          >
            {modeLabel}
          </span>
        )}
        <CaretDownIcon size={12} />
      </button>

      <div class="ps-topbar-actions">
        <Button
          variant="ghost"
          iconOnly
          size="sm"
          title="New pi session"
          aria-label="New pi session"
          onClick={(e) => {
            e.stopPropagation();
            const willOpen = openOverlay.value !== "new";
            openInspectPanel.value = null;
            openOverlay.value = willOpen ? "new" : null;
          }}
        >
          <PlusIcon size={14} />
        </Button>

        <Button
          variant="ghost"
          iconOnly
          size="sm"
          class={isDone ? "orbit-btn-done" : undefined}
          aria-busy={isRefreshing}
          title={isDone ? "Refreshed" : "Refresh sessions"}
          aria-label="Refresh sessions"
          onClick={() => void triggerManualRefresh()}
        >
          {isDone ? (
            <CheckIcon size={13} class="orbit-check-pop" />
          ) : (
            <RefreshIcon size={13} class={isRefreshing ? "orbit-spin-smooth" : undefined} />
          )}
        </Button>

        {active && (
          <Button
            variant="ghost"
            iconOnly
            size="sm"
            tone="danger"
            title="Close active session"
            aria-label="Close active session"
            onClick={() => void closeActiveSession()}
          >
            <CloseIcon size={13} />
          </Button>
        )}
      </div>
    </header>
  );
}
