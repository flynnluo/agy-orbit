import { pushToast } from "@agy-orbit/ui";
import {
  buildHandoffText,
  parseSlashCommand,
  type HandoffSource,
} from "../handoff";
import {
  copyTextToClipboard,
  extractLatestAssistantText,
  shortModelLabel,
  summarizeToolArgs,
} from "../render-utils";
import {
  autoScrollPinned,
  bridge,
  callServer,
  composerElRef,
  composerText,
  currentDetail,
  draftsByScope,
  expandedContexts,
  expandedThinking,
  expandedToolGroups,
  expandedTools,
  getActiveScopeKey,
  getThinkingLevelsForModel,
  isDetailBusy,
  isSessionRunning,
  modelPopoverOpen,
  modelsCatalog,
  openOverlay,
  pendingImages,
  recordPromptHistory,
  runningSendMode,
  showError,
  showFlash,
  showNotifyBanner,
  usagePopoverOpen,
  viewingHistorical,
} from "./signals";
import { refreshLists } from "./sessions";
import type { SessionDetail, SessionSummary } from "../types";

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
