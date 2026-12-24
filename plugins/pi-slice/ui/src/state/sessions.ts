import { createRefreshAction } from "@agy-orbit/ui";
import {
  ALLOWED_IMAGE_TYPES,
  MAX_IMAGES,
  MAX_IMAGE_BYTES,
  activeSessions,
  autoScrollPinned,
  composerElRef,
  currentDetail,
  currentSessionKey,
  defaultCwd,
  getActiveScopeKey,
  getThinkingLevelsForModel,
  historicalSessions,
  modelPopoverOpen,
  modelsCatalog,
  openOverlay,
  pendingImages,
  restoreCurrentDraft,
  saveCurrentDraft,
  setSessionAlert,
  showError,
  showNotifyBanner,
  syncLiveTimer,
  thinkingLevels,
  usagePopoverOpen,
  viewingHistorical,
  callServer,
} from "./signals";
import type {
  ChatItem,
  HistoricalSessionInfo,
  ModelInfo,
  SessionDetail,
  SessionMode,
  SessionSummary,
  ThinkingLevel,
} from "../types";

export function applyInitialPayload(data: Record<string, unknown>): Promise<void> {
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
    return selectActiveSession(focus);
  }
  return Promise.resolve();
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

