import {
  activeSessions,
  autoScrollPinned,
  composerText,
  currentDetail,
  currentSessionKey,
  expandedContexts,
  expandedThinking,
  expandedToolGroups,
  expandedTools,
  isSessionRunning,
  modelsCatalog,
  setSessionAlert,
  showAlertBanner,
  showNotifyBanner,
  syncLiveTimer,
  thinkingDurationsMs,
  thinkingStartedAt,
  viewingHistorical,
  callServer,
} from "./signals";
import { selectActiveSession } from "./sessions";
import type {
  ChatItem,
  InterventionRecord,
  ModelInfo,
  NotificationEntry,
  PendingUiDialog,
  PollResponse,
  ServerEvent,
  SessionDetail,
  SessionSummary,
  TouchedFile,
  WidgetEntry,
} from "../types";

let cursor = 0;
let lastSessionsSeq: number | undefined;
let pollRunning = false;
let pollActive = false;
let pollAbortCount = 0;
let visibilityBound = false;

function applyServerEvent(ev: ServerEvent): void {
  if (ev.type === "session_added") {
    const summary = ev.payload as SessionSummary;
    const list = [...activeSessions.value];
    const idx = list.findIndex((s) => s.sessionKey === summary.sessionKey);
    if (idx >= 0) list[idx] = summary;
    else list.unshift(summary);
    activeSessions.value = list;
    if (!currentSessionKey.value && !viewingHistorical.value) {
      void selectActiveSession(summary.sessionKey);
    } else if (summary.sessionKey !== currentSessionKey.value) {
      setSessionAlert(summary.sessionKey, "new");
    }
    syncLiveTimer();
    return;
  }

  if (ev.type === "session_removed") {
    setSessionAlert(ev.sessionKey, null);
    const next = activeSessions.value.filter((s) => s.sessionKey !== ev.sessionKey);
    activeSessions.value = next;
    if (currentSessionKey.value === ev.sessionKey) {
      const fallback = next[0]?.sessionKey || null;
      currentSessionKey.value = fallback;
      currentDetail.value = null;
      if (fallback) void selectActiveSession(fallback);
    }
    syncLiveTimer();
    return;
  }

  if (ev.type === "session_updated") {
    const summary = ev.payload as SessionSummary;
    const list = [...activeSessions.value];
    const idx = list.findIndex((s) => s.sessionKey === summary.sessionKey);
    const prevStatus = idx >= 0 ? list[idx].status : undefined;
    if (idx >= 0) list[idx] = summary;
    else list.unshift(summary);
    activeSessions.value = list;

    const isBackground = summary.sessionKey !== currentSessionKey.value || Boolean(viewingHistorical.value);
    if (isBackground && prevStatus !== summary.status) {
      if (summary.status === "awaiting_ui") {
        setSessionAlert(summary.sessionKey, "ui");
        showAlertBanner(`${summary.title} needs input`, "warning", summary.sessionKey);
      } else if (summary.status === "error") {
        setSessionAlert(summary.sessionKey, "err");
        showAlertBanner(`${summary.title} hit an error`, "error", summary.sessionKey);
      } else if (isSessionRunning(prevStatus) && summary.status === "idle") {
        setSessionAlert(summary.sessionKey, "done");
      }
    }

    const detail = currentDetail.value;
    if (detail && detail.sessionKey === summary.sessionKey) {
      currentDetail.value = { ...detail, ...summary };
    }
    syncLiveTimer();
    return;
  }

  if (ev.type === "models_updated") {
    const models = (ev.payload as { models?: ModelInfo[] } | null)?.models;
    if (Array.isArray(models) && models.length > 0) {
      modelsCatalog.value = models;
      const cur = currentDetail.value;
      if (cur && cur.availableModels.length === 0) {
        currentDetail.value = { ...cur, availableModels: models };
      }
    }
    return;
  }

  const detail = currentDetail.value;
  if (!detail || detail.sessionKey !== ev.sessionKey) return;

  if (ev.type === "item_upsert") {
    const item = ev.payload as ChatItem;
    const items = [...detail.items];
    const idx = items.findIndex((i) => i.id === item.id);
    if (idx >= 0) items[idx] = item;
    else items.push(item);
    if (item.kind === "assistant" && !item.streaming) {
      for (const bl of item.blocks || []) {
        if (bl.type === "thinking") {
          const key = `${item.id}:${bl.contentIndex}`;
          const started = thinkingStartedAt.get(key);
          if (started !== undefined && !thinkingDurationsMs.has(key)) {
            thinkingDurationsMs.set(key, Math.max(0, Date.now() - started));
          }
        }
      }
    }
    currentDetail.value = { ...detail, items };
  } else if (ev.type === "item_delta") {
    const d = ev.payload as {
      itemId: string;
      contentIndex: number;
      kind: string;
      delta?: string;
      content?: string;
    };
    const items = [...detail.items];
    const idx = items.findIndex((i) => i.id === d.itemId);
    if (idx < 0) return;
    const item = { ...items[idx] };
    const blocks = item.blocks ? item.blocks.map((b) => ({ ...b })) : [];
    let bl = blocks.find((b) => b.contentIndex === d.contentIndex);
    if (d.kind === "text_start" || d.kind === "text_delta" || d.kind === "text_end") {
      if (!bl) {
        bl = { type: "text", contentIndex: d.contentIndex, text: "" };
        blocks.push(bl);
        blocks.sort((a, b) => a.contentIndex - b.contentIndex);
      }
      if (d.kind === "text_delta" && d.delta) bl.text = (bl.text || "") + d.delta;
      if (d.kind === "text_end" && typeof d.content === "string") bl.text = d.content;
    } else if (d.kind === "thinking_start" || d.kind === "thinking_delta" || d.kind === "thinking_end") {
      const thinkKey = `${item.id}:${d.contentIndex}`;
      if ((d.kind === "thinking_start" || d.kind === "thinking_delta") && !thinkingStartedAt.has(thinkKey)) {
        thinkingStartedAt.set(thinkKey, Date.now());
      }
      if (!bl) {
        bl = { type: "thinking", contentIndex: d.contentIndex, thinking: "" };
        blocks.push(bl);
        blocks.sort((a, b) => a.contentIndex - b.contentIndex);
      }
      if (d.kind === "thinking_delta" && d.delta) bl.thinking = (bl.thinking || "") + d.delta;
      if (d.kind === "thinking_end") {
        if (typeof d.content === "string") bl.thinking = d.content;
        const started = thinkingStartedAt.get(thinkKey);
        if (started !== undefined && !thinkingDurationsMs.has(thinkKey)) {
          thinkingDurationsMs.set(thinkKey, Math.max(0, Date.now() - started));
        }
      }
    }
    item.blocks = blocks;
    items[idx] = item;
    currentDetail.value = { ...detail, items };
  } else if (ev.type === "tool_update") {
    const item = ev.payload as ChatItem;
    const items = [...detail.items];
    const idx = items.findIndex((i) => i.id === item.id);
    if (idx >= 0) items[idx] = item;
    else items.push(item);
    currentDetail.value = { ...detail, items };
  } else if (ev.type === "ui_request") {
    const dlg = ev.payload as PendingUiDialog;
    if (!detail.pendingDialogs.some((x) => x.id === dlg.id)) {
      currentDetail.value = { ...detail, pendingDialogs: [...detail.pendingDialogs, dlg] };
      syncLiveTimer();
    }
  } else if (ev.type === "ui_resolved") {
    const { id } = ev.payload as { id: string };
    currentDetail.value = {
      ...detail,
      pendingDialogs: detail.pendingDialogs.filter((x) => x.id !== id),
    };
    syncLiveTimer();
  } else if (ev.type === "notify") {
    const entry = ev.payload as NotificationEntry;
    currentDetail.value = { ...detail, notifications: [...detail.notifications, entry] };
    showNotifyBanner(entry);
  } else if (ev.type === "status_bar") {
    const { statuses } = ev.payload as { statuses?: Record<string, string> };
    currentDetail.value = { ...detail, statuses: statuses || {} };
  } else if (ev.type === "widget") {
    const { widgets } = ev.payload as { widgets?: WidgetEntry[] };
    currentDetail.value = { ...detail, widgets: widgets || [] };
  } else if (ev.type === "editor_text") {
    const { text } = ev.payload as { text?: string };
    composerText.value = text || "";
  } else if (ev.type === "queue_update") {
    currentDetail.value = { ...detail, queue: ev.payload as SessionSummary["queue"] };
  } else if (ev.type === "files_updated") {
    const { touchedFiles } = ev.payload as { touchedFiles?: TouchedFile[] };
    const list = touchedFiles || [];
    currentDetail.value = { ...detail, touchedFiles: list, touchedFilesCount: list.length };
  } else if (ev.type === "interventions_updated") {
    const { interventions } = ev.payload as { interventions?: InterventionRecord[] };
    const list = interventions || [];
    currentDetail.value = { ...detail, interventions: list, interventionsCount: list.length };
  } else if (ev.type === "session_reset") {
    currentDetail.value = ev.payload as SessionDetail;
    expandedTools.value = new Set();
    expandedToolGroups.value = new Set();
    expandedThinking.value = new Set();
    expandedContexts.value = new Set();
    autoScrollPinned.value = true;
    syncLiveTimer();
  } else if (ev.type === "run_settled") {
    syncLiveTimer();
  }
}


export async function startPollLoop(): Promise<void> {
  if (!visibilityBound && typeof document !== "undefined") {
    visibilityBound = true;
    document.addEventListener("visibilitychange", () => {
      if (document.hidden) {
        pollActive = false;
      } else if (pollRunning && !pollActive) {
        void runPollLoop();
      }
    });
  }
  if (pollRunning) return;
  pollRunning = true;
  if (typeof document !== "undefined" && document.hidden) return;
  await runPollLoop();
}

async function runPollLoop(): Promise<void> {
  if (pollActive) return;
  pollActive = true;
  while (pollRunning && pollActive && (typeof document === "undefined" || !document.hidden)) {
    try {
      const res = await callServer<PollResponse>("ui_poll_events", {
        cursor,
        waitMs: 10_000,
        ...(lastSessionsSeq !== undefined ? { sessionsSeq: lastSessionsSeq } : {}),
      });
      if (!pollActive) break;
      pollAbortCount = 0;
      cursor = res.cursor;
      if (typeof res.sessionsSeq === "number") lastSessionsSeq = res.sessionsSeq;
      if (Array.isArray(res.sessions)) activeSessions.value = res.sessions;
      if (res.reset) {
        if (currentSessionKey.value) {
          await selectActiveSession(currentSessionKey.value);
        } else if (activeSessions.value.length > 0 && !viewingHistorical.value) {
          await selectActiveSession(activeSessions.value[0].sessionKey);
        }
      } else {
        for (const ev of res.events || []) {
          applyServerEvent(ev);
        }
      }
    } catch {
      if (!pollActive) break;
      pollAbortCount += 1;
      const delay = Math.min(4000, 400 * pollAbortCount);
      await new Promise((r) => window.setTimeout(r, delay));
    }
  }
  pollActive = false;
}
