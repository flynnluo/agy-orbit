import { callToolJson, createOrbitBridge, createRefreshAction, pushToast } from "@agy-orbit/ui";
import { signal } from "@preact/signals";
import {
  buildHandoffText,
  parseSlashCommand,
  type HandoffSource,
} from "./handoff";
import {
  copyTextToClipboard,
  extractLatestAssistantText,
  shortModelLabel,
  summarizeToolArgs,
} from "./render-utils";
import type {
  AlertBannerState,
  ChatItem,
  DraftState,
  HistoricalPreviewState,
  HistoricalSessionInfo,
  ImageAttachment,
  InterventionRecord,
  ModelInfo,
  NotificationEntry,
  PendingUiDialog,
  PollResponse,
  ServerEvent,
  SessionDetail,
  SessionMode,
  SessionSummary,
  ThinkingLevel,
  TouchedFile,
  WidgetEntry,
} from "./types";
import { THINKING_LEVELS } from "./types";

declare const __APP_VERSION__: string | undefined;

export const APP_VERSION =
  typeof __APP_VERSION__ === "string" && __APP_VERSION__.trim() ? __APP_VERSION__.trim() : "0.0.0";

export const CTX_RING_CIRCUMFERENCE = 2 * Math.PI * 6.5;
const MAX_IMAGES = 4;
const MAX_IMAGE_BYTES = 5 * 1024 * 1024;
const ALLOWED_IMAGE_TYPES = new Set(["image/png", "image/jpeg", "image/webp", "image/gif"]);
const CANONICAL_THINKING_ORDER: ThinkingLevel[] = [...THINKING_LEVELS];

export const bridge = createOrbitBridge({
  name: "Pi Slice",
  version: APP_VERSION,
  defaultTimeoutMs: 30_000,
});

export const hostReady = signal(false);
export const activeSessions = signal<SessionSummary[]>([]);
export const historicalSessions = signal<HistoricalSessionInfo[]>([]);
export const modelsCatalog = signal<ModelInfo[]>([]);
export const thinkingLevels = signal<ThinkingLevel[]>([...THINKING_LEVELS]);
export const defaultCwd = signal("");
export const currentSessionKey = signal<string | null>(null);
export const currentDetail = signal<SessionDetail | null>(null);
export const viewingHistorical = signal<HistoricalPreviewState | null>(null);

export const openOverlay = signal<null | "sessions" | "new">(null);
export const openInspectPanel = signal<null | "files" | "agy">(null);
export const modelPopoverOpen = signal(false);
export const usagePopoverOpen = signal(false);
export const runningSendMode = signal<"steer" | "followUp">("steer");
export const composerText = signal("");
export const pendingImages = signal<ImageAttachment[]>([]);
export const autoScrollPinned = signal(true);

export const sessionAlerts = signal<Record<string, "new" | "done" | "ui" | "err">>({});
export const alertBanner = signal<AlertBannerState | null>(null);
export const notifyBanner = signal<NotificationEntry | null>(null);
export const pendingDeleteFilePath = signal<string | null>(null);
export const highlightedItemId = signal<string | null>(null);

export const expandedTools = signal<Set<string>>(new Set());
export const expandedToolGroups = signal<Set<string>>(new Set());
export const expandedThinking = signal<Set<string>>(new Set());
export const expandedContexts = signal<Set<string>>(new Set());
export const tickSec = signal(0);

export const thinkingStartedAt = new Map<string, number>();
export const thinkingDurationsMs = new Map<string, number>();
export const draftsByScope = new Map<string, DraftState>();
export const promptHistoryByScope = new Map<string, string[]>();
export const historyNav = { cursor: -1, stash: "" };

export const composerElRef: { current: HTMLTextAreaElement | null } = { current: null };
export const timelineElRef: { current: HTMLDivElement | null } = { current: null };

let cursor = 0;
let lastSessionsSeq: number | undefined;
let pollRunning = false;
let pollAbortCount = 0;
let timerId: number | null = null;
let notifyTimer: number | null = null;
let highlightTimer: number | null = null;
let pendingDeleteTimer: number | null = null;

export function getActiveScopeKey(): string {
  const sk = currentSessionKey.value;
  if (sk) return `sess:${sk}`;
  const hp = viewingHistorical.value?.filePath;
  if (hp) return `hist:${hp}`;
  return "home";
}

export function isSessionRunning(status?: string): boolean {
  return status === "running" || status === "compacting" || status === "awaiting_ui";
}

export function isDetailBusy(detail: SessionDetail | null): boolean {
  if (!detail) return false;
  return isSessionRunning(detail.status) || Boolean(detail.isBashRunning);
}

export function getThinkingLevelsForModel(
  modelFullId: string | undefined,
  catalog: ModelInfo[],
  fallback?: ThinkingLevel[],
): ThinkingLevel[] {
  if (modelFullId) {
    const match = catalog.find((m) => m.fullId === modelFullId);
    if (match?.availableThinkingLevels && match.availableThinkingLevels.length > 0) {
      return match.availableThinkingLevels;
    }
  }
  if (fallback && fallback.length > 0) return fallback;
  const union = new Set<ThinkingLevel>();
  for (const m of catalog) {
    for (const lvl of m.availableThinkingLevels || []) union.add(lvl);
  }
  return union.size > 0 ? CANONICAL_THINKING_ORDER.filter((lvl) => union.has(lvl)) : thinkingLevels.value;
}

export function getEffectiveThinking(selected: string | undefined, levels: ThinkingLevel[]): ThinkingLevel | "" {
  if (selected && levels.includes(selected as ThinkingLevel)) return selected as ThinkingLevel;
  if (levels.includes("high")) return "high";
  return levels[0] || "";
}

export async function callServer<T>(toolName: string, args: Record<string, unknown>): Promise<T> {
  const timeoutMs = toolName === "ui_poll_events" ? 25_000 : 120_000;
  return callToolJson<T>(bridge, toolName, args, timeoutMs);
}

export function showError(msg: string): void {
  pushToast(msg, "err", 3600);
}

export function showFlash(msg: string): void {
  pushToast(msg, "ok", 2200);
}

export function showNotifyBanner(entry: NotificationEntry): void {
  alertBanner.value = null;
  notifyBanner.value = entry;
  if (notifyTimer !== null) window.clearTimeout(notifyTimer);
  notifyTimer = window.setTimeout(() => {
    notifyBanner.value = null;
    notifyTimer = null;
  }, 5500);
}

export function showAlertBanner(message: string, tone: "warning" | "error", sessionKey: string): void {
  notifyBanner.value = null;
  alertBanner.value = { message, tone, sessionKey };
  if (notifyTimer !== null) window.clearTimeout(notifyTimer);
  notifyTimer = window.setTimeout(() => {
    alertBanner.value = null;
    notifyTimer = null;
  }, 8000);
}

export function dismissBanners(): void {
  notifyBanner.value = null;
  alertBanner.value = null;
  if (notifyTimer !== null) {
    window.clearTimeout(notifyTimer);
    notifyTimer = null;
  }
}

export function syncLiveTimer(): void {
  const runningAny = activeSessions.value.some((s) => s.activeRun && isSessionRunning(s.status));
  const hasDialogCountdown = Boolean(
    currentDetail.value?.pendingDialogs.some((d) => typeof d.timeout === "number" && d.timeout > 0),
  );
  if ((runningAny || hasDialogCountdown) && timerId === null) {
    timerId = window.setInterval(() => {
      tickSec.value += 1;
    }, 1000);
  } else if (!runningAny && !hasDialogCountdown && timerId !== null) {
    window.clearInterval(timerId);
    timerId = null;
  }
}

function setSessionAlert(key: string, level: "new" | "done" | "ui" | "err" | null): void {
  const cur = { ...sessionAlerts.value };
  if (level === null) {
    if (!(key in cur)) return;
    delete cur[key];
  } else {
    cur[key] = level;
  }
  sessionAlerts.value = cur;
}

export function saveCurrentDraft(): void {
  const key = getActiveScopeKey();
  const text = composerText.value;
  const imgs = pendingImages.value;
  if (text || imgs.length > 0) {
    draftsByScope.set(key, { text, images: [...imgs] });
  } else {
    draftsByScope.delete(key);
  }
}

export function restoreCurrentDraft(): void {
  const draft = draftsByScope.get(getActiveScopeKey());
  historyNav.cursor = -1;
  historyNav.stash = "";
  composerText.value = draft?.text || "";
  pendingImages.value = draft?.images ? [...draft.images] : [];
}

export function closeAllPopovers(): void {
  modelPopoverOpen.value = false;
  usagePopoverOpen.value = false;
  openInspectPanel.value = null;
  openOverlay.value = null;
  clearPendingDelete();
}

export function clearPendingDelete(): void {
  pendingDeleteFilePath.value = null;
  if (pendingDeleteTimer !== null) {
    window.clearTimeout(pendingDeleteTimer);
    pendingDeleteTimer = null;
  }
}

export function armDeleteHistory(filePath: string): void {
  pendingDeleteFilePath.value = filePath;
  if (pendingDeleteTimer !== null) window.clearTimeout(pendingDeleteTimer);
  pendingDeleteTimer = window.setTimeout(() => {
    if (pendingDeleteFilePath.value === filePath) {
      pendingDeleteFilePath.value = null;
      pendingDeleteTimer = null;
    }
  }, 4000);
}

export function toggleSetSignal(sig: typeof expandedTools, key: string): void {
  const next = new Set(sig.value);
  if (next.has(key)) next.delete(key);
  else next.add(key);
  sig.value = next;
}

export function jumpToTimelineItem(itemId: string): void {
  const root = timelineElRef.current;
  if (!root) return;
  const escaped = itemId.replace(/"/g, '\\"');
  const node = root.querySelector<HTMLElement>(`[data-item-id="${escaped}"]`);
  if (!node) return;
  autoScrollPinned.value = false;
  node.scrollIntoView({ behavior: "smooth", block: "center" });
  highlightedItemId.value = null;
  if (highlightTimer !== null) window.clearTimeout(highlightTimer);
  window.requestAnimationFrame(() => {
    highlightedItemId.value = itemId;
    highlightTimer = window.setTimeout(() => {
      if (highlightedItemId.value === itemId) highlightedItemId.value = null;
      highlightTimer = null;
    }, 1500);
  });
}

export function applyInitialPayload(data: Record<string, unknown>): void {
  if (Array.isArray(data.sessions)) activeSessions.value = data.sessions as SessionSummary[];
  if (Array.isArray(data.historical)) historicalSessions.value = data.historical as HistoricalSessionInfo[];
  if (Array.isArray(data.models)) modelsCatalog.value = data.models as ModelInfo[];
  if (Array.isArray(data.thinkingLevels)) thinkingLevels.value = data.thinkingLevels as ThinkingLevel[];
  if (typeof data.defaultCwd === "string" && data.defaultCwd) defaultCwd.value = data.defaultCwd;

  const focus =
    (typeof data.focusSessionKey === "string" && data.focusSessionKey) ||
    (typeof data.sessionKey === "string" && data.sessionKey) ||
    activeSessions.value[0]?.sessionKey ||
    null;

  syncLiveTimer();
  if (focus) {
    void selectActiveSession(focus);
  }
}

export async function refreshLists(refreshModels = false): Promise<boolean> {
  let ok = false;
  try {
    const res = await callServer<{
      sessions?: SessionSummary[];
      historical?: HistoricalSessionInfo[];
      models?: ModelInfo[];
      thinkingLevels?: ThinkingLevel[];
      defaultCwd?: string;
    }>("ui_sessions", refreshModels ? { action: "list", limit: 60, refreshModels: true } : { action: "list", limit: 60 });
    if (Array.isArray(res.sessions)) activeSessions.value = res.sessions;
    if (Array.isArray(res.historical)) historicalSessions.value = res.historical;
    if (Array.isArray(res.models)) {
      modelsCatalog.value = res.models;
      if (refreshModels && currentDetail.value && res.models.length > 0) {
        currentDetail.value = { ...currentDetail.value, availableModels: res.models };
      }
    }
    if (Array.isArray(res.thinkingLevels)) thinkingLevels.value = res.thinkingLevels;
    if (typeof res.defaultCwd === "string") defaultCwd.value = res.defaultCwd;
    syncLiveTimer();
    ok = true;
  } catch (err) {
    showError(err instanceof Error ? err.message : String(err));
  }
  return ok;
}

const manualRefreshAction = createRefreshAction(async () => {
  const ok = await refreshLists();
  if (ok && currentSessionKey.value) {
    await selectActiveSession(currentSessionKey.value);
  }
  return ok;
});
export const refreshing = manualRefreshAction.refreshing;
export const refreshDone = manualRefreshAction.done;
export const triggerManualRefresh = manualRefreshAction.trigger;

const modelsRefreshAction = createRefreshAction(async () => refreshLists(true));
export const modelsRefreshing = modelsRefreshAction.refreshing;
export const modelsRefreshDone = modelsRefreshAction.done;
export const triggerModelsRefresh = modelsRefreshAction.trigger;

export async function selectActiveSession(sessionKey: string): Promise<void> {
  if (`sess:${sessionKey}` !== getActiveScopeKey()) {
    saveCurrentDraft();
  }
  currentSessionKey.value = sessionKey;
  viewingHistorical.value = null;
  modelPopoverOpen.value = false;
  usagePopoverOpen.value = false;
  setSessionAlert(sessionKey, null);
  restoreCurrentDraft();
  try {
    const detail = await callServer<SessionDetail>("ui_sessions", { action: "get", sessionKey });
    if (currentSessionKey.value !== sessionKey) return;
    currentDetail.value = detail;
    autoScrollPinned.value = true;
    syncLiveTimer();
  } catch (err) {
    showError(err instanceof Error ? err.message : String(err));
    currentDetail.value = null;
  }
}

export async function openHistoricalPreview(
  info: Pick<HistoricalSessionInfo, "filePath" | "title" | "cwd">,
): Promise<void> {
  saveCurrentDraft();
  currentSessionKey.value = null;
  currentDetail.value = null;
  try {
    const res = await callServer<{
      meta: { filePath: string; title: string; cwd: string; model?: string; thinkingLevel?: string };
      items: ChatItem[];
      stats: SessionSummary["stats"];
    }>("ui_sessions", { action: "history", filePath: info.filePath, maxItems: 400 });
    viewingHistorical.value = {
      filePath: res.meta.filePath,
      title: res.meta.title,
      cwd: res.meta.cwd,
      model: res.meta.model,
      thinkingLevel: res.meta.thinkingLevel,
      items: res.items,
      stats: res.stats,
    };
    restoreCurrentDraft();
    autoScrollPinned.value = true;
    syncLiveTimer();
  } catch (err) {
    showError(err instanceof Error ? err.message : String(err));
  }
}

export async function resumeHistoricalSession(): Promise<void> {
  const hist = viewingHistorical.value;
  if (!hist) return;
  try {
    const detail = await callServer<SessionDetail>("ui_sessions", {
      action: "resume",
      filePath: hist.filePath,
      cwd: hist.cwd || undefined,
    });
    currentSessionKey.value = detail.sessionKey;
    viewingHistorical.value = null;
    currentDetail.value = detail;
    autoScrollPinned.value = true;
    await refreshLists();
  } catch (err) {
    showError(err instanceof Error ? err.message : String(err));
  }
}

export async function createNewSession(params: {
  cwd?: string;
  mode?: SessionMode;
  model?: string;
  thinking?: string;
  name?: string;
  prompt?: string;
}): Promise<boolean> {
  try {
    const detail = await callServer<SessionDetail>("ui_sessions", {
      action: "create",
      cwd: params.cwd?.trim() || undefined,
      mode: params.mode,
      model: params.model || undefined,
      thinking: params.thinking || undefined,
      name: params.name?.trim() || undefined,
      prompt: params.prompt?.trim() || undefined,
    });
    openOverlay.value = null;
    currentSessionKey.value = detail.sessionKey;
    viewingHistorical.value = null;
    currentDetail.value = detail;
    autoScrollPinned.value = true;
    await refreshLists();
    return true;
  } catch (err) {
    showError(err instanceof Error ? err.message : String(err));
    return false;
  }
}

export async function closeActiveSession(): Promise<void> {
  const sk = currentSessionKey.value;
  if (!sk) return;
  try {
    await callServer("ui_sessions", { action: "close", sessionKey: sk });
    await refreshLists();
  } catch (err) {
    showError(err instanceof Error ? err.message : String(err));
  }
}

export async function deleteHistoricalSession(filePath: string): Promise<void> {
  try {
    const res = await callServer<{
      method?: "trash" | "unlink";
      sessions?: SessionSummary[];
      historical?: HistoricalSessionInfo[];
    }>("ui_sessions", { action: "delete_history", filePath });
    if (Array.isArray(res.sessions)) activeSessions.value = res.sessions;
    if (Array.isArray(res.historical)) historicalSessions.value = res.historical;
    if (viewingHistorical.value?.filePath === filePath) {
      viewingHistorical.value = null;
      if (!currentSessionKey.value && activeSessions.value.length > 0) {
        await selectActiveSession(activeSessions.value[0].sessionKey);
      }
    }
    showNotifyBanner({
      id: `del-${Date.now()}`,
      message: res.method === "trash" ? "Moved session to Trash." : "Deleted session file.",
      notifyType: "info",
      timestamp: Date.now(),
    });
  } catch (err) {
    showError(err instanceof Error ? err.message : String(err));
  }
}

export async function applyModelSelection(modelFullId: string, level?: ThinkingLevel): Promise<void> {
  const active = currentDetail.value;
  if (!active) return;
  const sessionKey = active.sessionKey;
  const prevModel = active.model;
  const prevThinking = active.thinkingLevel;
  const modelChanged = prevModel !== modelFullId;
  const thinkingChanged = Boolean(level && level !== prevThinking);
  const modelList = active.availableModels.length > 0 ? active.availableModels : modelsCatalog.value;

  modelPopoverOpen.value = false;
  currentDetail.value = {
    ...active,
    ...(modelChanged ? { model: modelFullId } : {}),
    ...(level ? { thinkingLevel: level } : {}),
  };

  try {
    if (modelChanged) {
      const modelSpec = level ? `${modelFullId}:${level}` : modelFullId;
      const summary = await callServer<SessionSummary>("ui_action", {
        action: "set_model",
        sessionKey,
        model: modelSpec,
      });
      if (currentDetail.value?.sessionKey === summary.sessionKey) {
        currentDetail.value = {
          ...currentDetail.value,
          ...summary,
          availableThinkingLevels: getThinkingLevelsForModel(summary.model, modelList),
        };
      }
    } else if (thinkingChanged && level) {
      const summary = await callServer<SessionSummary>("ui_action", {
        action: "set_thinking",
        sessionKey,
        level,
      });
      if (currentDetail.value?.sessionKey === summary.sessionKey) {
        currentDetail.value = { ...currentDetail.value, ...summary };
      }
    }
  } catch (err) {
    if (currentDetail.value?.sessionKey === sessionKey) {
      currentDetail.value = { ...currentDetail.value, model: prevModel, thinkingLevel: prevThinking };
    }
    showError(err instanceof Error ? err.message : String(err));
  }
}

export function currentModelSupportsImages(): boolean {
  const detail = currentDetail.value;
  if (!detail) return false;
  const list = detail.availableModels.length > 0 ? detail.availableModels : modelsCatalog.value;
  const match = list.find((m) => m.fullId === detail.model);
  return match ? match.images !== false : true;
}

function readFileAsBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const comma = result.indexOf(",");
      if (comma < 0) reject(new Error("Failed to read image data."));
      else resolve(result.slice(comma + 1));
    };
    reader.onerror = () => reject(new Error("Failed to read image file."));
    reader.readAsDataURL(file);
  });
}

export async function addImageFiles(files: FileList | File[]): Promise<void> {
  const arr = Array.from(files).filter((f) => f.type.startsWith("image/"));
  if (arr.length === 0) return;
  if (!currentDetail.value || currentDetail.value.status === "closed") {
    showError("Start or resume an active session before attaching images.");
    return;
  }
  if (!currentModelSupportsImages()) {
    showError("Current model does not support image input.");
    return;
  }
  const next = [...pendingImages.value];
  for (const file of arr) {
    if (next.length >= MAX_IMAGES) {
      showError(`Maximum ${MAX_IMAGES} images per message.`);
      break;
    }
    if (!ALLOWED_IMAGE_TYPES.has(file.type)) {
      showError(`Unsupported image type: ${file.type}. Use PNG, JPEG, WebP, or GIF.`);
      continue;
    }
    if (file.size > MAX_IMAGE_BYTES) {
      showError(`Image "${file.name}" exceeds the 5 MiB limit.`);
      continue;
    }
    try {
      const data = await readFileAsBase64(file);
      next.push({ data, mimeType: file.type });
    } catch (err) {
      showError(err instanceof Error ? err.message : String(err));
    }
  }
  pendingImages.value = next;
  composerElRef.current?.focus();
}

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
  if (pollRunning) return;
  pollRunning = true;
  while (pollRunning) {
    try {
      const res = await callServer<PollResponse>("ui_poll_events", {
        cursor,
        waitMs: 10_000,
        ...(lastSessionsSeq !== undefined ? { sessionsSeq: lastSessionsSeq } : {}),
      });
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
      pollAbortCount += 1;
      const delay = Math.min(4000, 400 * pollAbortCount);
      await new Promise((r) => window.setTimeout(r, delay));
    }
  }
}

function getCurrentHandoffSource(): HandoffSource | null {
  const detail = currentDetail.value;
  if (detail) {
    return {
      title: detail.title,
      sessionId: detail.sessionId,
      model: detail.model,
      thinkingLevel: detail.thinkingLevel,
      items: detail.items,
    };
  }
  const hist = viewingHistorical.value;
  if (hist) {
    return {
      title: hist.title,
      model: hist.model,
      thinkingLevel: hist.thinkingLevel,
      items: hist.items,
    };
  }
  return null;
}

function makeHandoffText(mode: "latest" | "all", note: string, forContext = false): string {
  return buildHandoffText(
    getCurrentHandoffSource(),
    mode,
    note,
    forContext,
    summarizeToolArgs,
    (full) => shortModelLabel(full, modelsCatalog.value),
  );
}

async function tryHandleSlashCommand(raw: string): Promise<boolean> {
  const parsed = parseSlashCommand(raw);
  if (!parsed || parsed.kind === "passthrough") return false;

  if (parsed.kind === "help") {
    showNotifyBanner({
      id: `help-${Date.now()}`,
      message:
        "Handoff: /agy [all] [note] · /ctx [all|clear] · /agy-new · pi: /compact · /new · /name · /model · /thinking · /session · /resume · /copy · !cmd / !!cmd",
      notifyType: "info",
      timestamp: Date.now(),
    });
    return true;
  }

  if (parsed.kind === "tui_only") {
    const hint =
      parsed.cmd === "quit"
        ? "Use the × button in the top bar to close the active session."
        : `/${parsed.cmd} is a pi TUI-only command and is not executed in RPC sidebar mode.`;
    showNotifyBanner({
      id: `tui-${Date.now()}`,
      message: hint,
      notifyType: "warning",
      timestamp: Date.now(),
    });
    return true;
  }

  if (parsed.kind === "resume") {
    openOverlay.value = "sessions";
    void refreshLists();
    return true;
  }

  if (parsed.kind === "copy") {
    const src = getCurrentHandoffSource();
    const latest = src ? extractLatestAssistantText(src.items) : "";
    if (!latest) throw new Error("No assistant reply to copy yet.");
    if (!(await copyTextToClipboard(latest))) throw new Error("Clipboard copy failed in this view.");
    showFlash("Copied latest reply");
    return true;
  }

  if (parsed.kind === "session") {
    if (!currentDetail.value && !viewingHistorical.value) throw new Error("No active or previewed session.");
    usagePopoverOpen.value = true;
    return true;
  }

  if (parsed.kind === "agy") {
    const caps = bridge.getHostCapabilities();
    if (!caps?.message) {
      throw new Error("Sending to AGY is only available in the conversation side pane (not global view).");
    }
    const text = makeHandoffText(parsed.mode, parsed.note);
    const res = await bridge.sendMessage({ role: "user", content: [{ type: "text", text }] });
    if (res?.isError) throw new Error("AGY rejected the message.");
    showFlash(parsed.mode === "all" ? "Sent transcript" : "Sent to AGY");
    return true;
  }

  if (parsed.kind === "agy-new") {
    const caps = bridge.getHostCapabilities();
    if (!caps?.message) {
      throw new Error("Starting an AGY conversation is only available in the conversation side pane.");
    }
    const text = makeHandoffText(parsed.mode, parsed.note);
    const res = await bridge.sendMessage({
      role: "user",
      content: [{ type: "text", text }],
      _meta: { "com.google.antigravity/message": { target: "new" } },
    });
    if (res?.isError) throw new Error("AGY rejected creating a new conversation.");
    const meta = (res as { _meta?: Record<string, { conversationId?: string }> })?._meta;
    const convId = meta?.["com.google.antigravity/message"]?.conversationId;
    showFlash(convId ? `New chat (${convId.slice(0, 6)}…)` : "New AGY chat");
    return true;
  }

  if (parsed.kind === "ctx") {
    const caps = bridge.getHostCapabilities();
    if (!caps?.updateModelContext) {
      throw new Error("Attaching AGY context is only available in the conversation side pane.");
    }
    if (parsed.clear) {
      await bridge.updateModelContext({ content: [] });
      showFlash("Context cleared");
      return true;
    }
    const src = getCurrentHandoffSource();
    const text = makeHandoffText(parsed.mode, parsed.note, true);
    await bridge.updateModelContext({
      content: [
        {
          type: "text",
          text,
          _meta: { "com.google.antigravity/ui": { label: `pi: ${src?.title || "session"}` } },
        },
      ],
    });
    showFlash(parsed.mode === "all" ? "Transcript attached" : "Attached to next msg");
    return true;
  }

  const detail = currentDetail.value;
  if (!detail) throw new Error("No active live pi session. Resume or start a session first.");
  const busy = isDetailBusy(detail);

  if (parsed.kind === "name") {
    if (!parsed.title) {
      showNotifyBanner({
        id: `name-${Date.now()}`,
        message: `Session name: ${detail.sessionName || "(unset)"} · Usage: /name <title>`,
        notifyType: "info",
        timestamp: Date.now(),
      });
      return true;
    }
    const summary = await callServer<SessionSummary>("ui_action", {
      action: "set_name",
      sessionKey: detail.sessionKey,
      name: parsed.title,
    });
    if (currentDetail.value?.sessionKey === summary.sessionKey) {
      currentDetail.value = { ...currentDetail.value, ...summary };
    }
    showFlash("Renamed");
    return true;
  }

  if (parsed.kind === "model") {
    if (!parsed.spec) {
      modelPopoverOpen.value = true;
      return true;
    }
    const summary = await callServer<SessionSummary>("ui_action", {
      action: "set_model",
      sessionKey: detail.sessionKey,
      model: parsed.spec,
    });
    if (currentDetail.value?.sessionKey === summary.sessionKey) {
      currentDetail.value = { ...currentDetail.value, ...summary };
    }
    showFlash(`Model: ${shortModelLabel(summary.model, modelsCatalog.value)}`);
    return true;
  }

  if (parsed.kind === "thinking") {
    if (!parsed.level) {
      const levels = getThinkingLevelsForModel(
        detail.model,
        detail.availableModels.length > 0 ? detail.availableModels : modelsCatalog.value,
        detail.availableThinkingLevels,
      );
      showNotifyBanner({
        id: `think-${Date.now()}`,
        message: `Thinking: ${detail.thinkingLevel || "default"} (available: ${levels.join(", ")})`,
        notifyType: "info",
        timestamp: Date.now(),
      });
      return true;
    }
    const summary = await callServer<SessionSummary>("ui_action", {
      action: "set_thinking",
      sessionKey: detail.sessionKey,
      level: parsed.level,
    });
    if (currentDetail.value?.sessionKey === summary.sessionKey) {
      currentDetail.value = { ...currentDetail.value, ...summary };
    }
    showFlash(`Thinking: ${summary.thinkingLevel || parsed.level}`);
    return true;
  }

  if (parsed.kind === "compact") {
    if (busy) throw new Error("Wait for the current run to finish (or Abort) before running /compact.");
    pushToast("Compacting…", "info", 1800);
    const updated = await callServer<SessionDetail>("ui_action", {
      action: "compact",
      sessionKey: detail.sessionKey,
      ...(parsed.instructions ? { customInstructions: parsed.instructions } : {}),
    });
    if (currentDetail.value?.sessionKey === updated.sessionKey) {
      currentDetail.value = updated;
    }
    showFlash("Compacted");
    return true;
  }

  if (parsed.kind === "new") {
    if (busy) throw new Error("Wait for the current run to finish (or Abort) before running /new.");
    const updated = await callServer<SessionDetail>("ui_action", {
      action: "new",
      sessionKey: detail.sessionKey,
    });
    if (currentDetail.value?.sessionKey === updated.sessionKey) {
      currentDetail.value = updated;
      expandedTools.value = new Set();
      expandedToolGroups.value = new Set();
      expandedThinking.value = new Set();
      expandedContexts.value = new Set();
      autoScrollPinned.value = true;
    }
    showFlash("New session");
    return true;
  }

  if (parsed.kind === "bash") {
    if (detail.mode === "readonly") throw new Error("Shell execution (!cmd) is disabled in readonly sessions.");
    if (!parsed.command) {
      showError("Usage: !<command> (added to context) or !!<command> (excluded from context)");
      return true;
    }
    if (busy) throw new Error("Wait for the current run to finish (or Abort) before running !cmd.");
    autoScrollPinned.value = true;
    void callServer("ui_action", {
      action: "bash",
      sessionKey: detail.sessionKey,
      command: parsed.command,
      excludeFromContext: parsed.excludeFromContext,
    }).catch((err) => {
      showError(err instanceof Error ? err.message : String(err));
    });
    return true;
  }

  return false;
}

function recordPromptHistory(text: string): void {
  const clean = text.trim();
  if (!clean) return;
  const scope = getActiveScopeKey();
  const list = promptHistoryByScope.get(scope) || [];
  if (list[list.length - 1] !== clean) {
    list.push(clean);
    if (list.length > 50) list.shift();
    promptHistoryByScope.set(scope, list);
  }
  historyNav.cursor = -1;
  historyNav.stash = "";
}

export async function handleSend(): Promise<void> {
  const text = composerText.value.trim();
  const images = [...pendingImages.value];
  if (!text && images.length === 0) return;

  const scope = getActiveScopeKey();
  draftsByScope.delete(scope);
  composerText.value = "";
  pendingImages.value = [];

  try {
    if (text && images.length === 0) {
      const handled = await tryHandleSlashCommand(text);
      if (handled) {
        recordPromptHistory(text);
        return;
      }
    }
    const detail = currentDetail.value;
    if (!detail) {
      composerText.value = text;
      pendingImages.value = images;
      showError("Resume this session to chat with pi, or use /agy, /ctx, /agy-new.");
      return;
    }
    const running = isSessionRunning(detail.status);
    const delivery = running ? (runningSendMode.value === "steer" ? "steer" : "follow_up") : "prompt";
    await callServer("ui_action", {
      action: "send",
      sessionKey: detail.sessionKey,
      message: text,
      delivery,
      ...(images.length > 0 ? { images } : {}),
    });
    recordPromptHistory(text);
    autoScrollPinned.value = true;
  } catch (err) {
    composerText.value = text;
    pendingImages.value = images;
    showError(err instanceof Error ? err.message : String(err));
  } finally {
    composerElRef.current?.focus();
  }
}

export async function abortActiveRun(): Promise<void> {
  const detail = currentDetail.value;
  if (!detail) return;
  try {
    await callServer("ui_action", {
      action: detail.isBashRunning ? "abort_bash" : "abort",
      sessionKey: detail.sessionKey,
    });
  } catch (err) {
    showError(err instanceof Error ? err.message : String(err));
  }
}

export async function clearQueuedMessages(): Promise<void> {
  const detail = currentDetail.value;
  if (!detail) return;
  try {
    const cleared = await callServer<{ steering?: string[]; followUp?: string[] }>("ui_action", {
      action: "clear_queue",
      sessionKey: detail.sessionKey,
    });
    const restored = [...(cleared.steering || []), ...(cleared.followUp || [])].join("\n");
    if (restored) {
      composerText.value = composerText.value ? `${composerText.value}\n${restored}` : restored;
    }
  } catch (err) {
    showError(err instanceof Error ? err.message : String(err));
  }
}

export async function respondUiDialog(
  dialogId: string,
  payload: { value?: string; confirmed?: boolean; cancelled?: boolean },
): Promise<void> {
  const detail = currentDetail.value;
  if (!detail) return;
  try {
    await callServer("ui_action", {
      action: "respond_ui",
      sessionKey: detail.sessionKey,
      dialogId,
      ...payload,
    });
  } catch (err) {
    showError(err instanceof Error ? err.message : String(err));
  }
}

export async function compactActiveSession(): Promise<void> {
  const cur = currentDetail.value;
  if (!cur || isDetailBusy(cur) || cur.status === "closed") return;
  usagePopoverOpen.value = false;
  pushToast("Compacting…", "info", 1800);
  try {
    const updated = await callServer<SessionDetail>("ui_action", {
      action: "compact",
      sessionKey: cur.sessionKey,
    });
    if (currentDetail.value?.sessionKey === updated.sessionKey) {
      currentDetail.value = updated;
    }
    showFlash("Compacted");
  } catch (err) {
    showError(err instanceof Error ? err.message : String(err));
  }
}
