declare const __APP_VERSION__: string | undefined;

import { callToolJson, createOrbitBridge, pushToast } from "@agy-orbit/ui";
import { signal } from "@preact/signals";
import type {
  AlertBannerState,
  DraftState,
  HistoricalPreviewState,
  HistoricalSessionInfo,
  ImageAttachment,
  ModelInfo,
  NotificationEntry,
  SessionDetail,
  SessionSummary,
  ThinkingLevel,
} from "../types";
import { THINKING_LEVELS } from "../types";

export const APP_VERSION =
  typeof __APP_VERSION__ === "string" && __APP_VERSION__.trim() ? __APP_VERSION__.trim() : "0.0.0";

export const CTX_RING_CIRCUMFERENCE = 2 * Math.PI * 6.5;
export const MAX_IMAGES = 4;
export const MAX_IMAGE_BYTES = 5 * 1024 * 1024;
export const ALLOWED_IMAGE_TYPES = new Set(["image/png", "image/jpeg", "image/webp", "image/gif"]);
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

export function setSessionAlert(key: string, level: "new" | "done" | "ui" | "err" | null): void {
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


export function recordPromptHistory(text: string): void {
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

