import { Button, SegmentedTabs } from "@agy-orbit/ui";
import { useEffect, useRef, useState } from "preact/hooks";
import { SLASH_COMMANDS, type SlashCommandDef } from "../handoff";
import { ArrowUpIcon, CaretDownIcon, CloseIcon, PlusIcon, StopIcon } from "../icons";
import {
  formatDuration,
  formatElapsed,
  formatThinkingLabel,
  formatTokens,
  shortModelLabel,
} from "../render-utils";
import {
  abortActiveRun,
  addImageFiles,
  clearQueuedMessages,
  composerElRef,
  composerText,
  CTX_RING_CIRCUMFERENCE,
  currentDetail,
  currentModelSupportsImages,
  getActiveScopeKey,
  getEffectiveThinking,
  getThinkingLevelsForModel,
  handleSend,
  historyNav,
  isSessionRunning,
  modelPopoverOpen,
  modelsCatalog,
  pendingImages,
  promptHistoryByScope,
  runningSendMode,
  tickSec,
  usagePopoverOpen,
  viewingHistorical,
} from "../state";
import {
  buildUsageRailParts,
  flattenUsageRailParts,
  formatCtxPct,
  formatTps,
  formatTpsForRail,
  getCacheHitRate,
  shouldShowAvgTps,
} from "../usage-format";
import { ModelPopover } from "./ModelPopover";
import { getContextMetrics, UsagePopover } from "./UsagePopover";

export function ComposerDock() {
  const detail = currentDetail.value;
  const hist = !detail ? viewingHistorical.value : null;
  const text = composerText.value;
  const images = pendingImages.value;
  const running = Boolean(detail && isSessionRunning(detail.status));
  const closed = Boolean(detail && detail.status === "closed");
  const disabled = !detail ? !hist : closed;
  const canAttach = Boolean(detail && !closed && currentModelSupportsImages());
  const empty = !text.trim() && images.length === 0;

  void tickSec.value;

  const taRef = useRef<HTMLTextAreaElement>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  const [dragOver, setDragOver] = useState(false);
  const [slashIdx, setSlashIdx] = useState(0);

  useEffect(() => {
    composerElRef.current = taRef.current;
    return () => {
      if (composerElRef.current === taRef.current) composerElRef.current = null;
    };
  }, []);

  useEffect(() => {
    const ta = taRef.current;
    if (!ta) return;
    ta.style.height = "auto";
    const nextH = Math.min(Math.max(ta.scrollHeight, 26), 140);
    ta.style.height = `${nextH}px`;
    ta.style.overflowY = ta.scrollHeight > 140 ? "auto" : "hidden";
  }, [text]);

  const slashMatches: SlashCommandDef[] =
    (text.startsWith("/") || text.startsWith("!")) && !text.includes("\n")
      ? SLASH_COMMANDS.filter((c) => {
          const token = text.split(/\s+/)[0].toLowerCase();
          return token.startsWith("!") ? c.cmd.startsWith("!") : c.cmd.toLowerCase().startsWith(token);
        })
      : [];
  const safeSlashIdx = slashMatches.length > 0 ? Math.min(slashIdx, slashMatches.length - 1) : 0;

  const catalog = detail && detail.availableModels.length > 0 ? detail.availableModels : modelsCatalog.value;
  const ctx = detail ? getContextMetrics(detail) : null;
  const st = detail ? detail.stats : hist ? hist.stats : null;
  const railSpans = st
    ? flattenUsageRailParts(
        buildUsageRailParts(
          st,
          ctx,
          running,
          formatElapsed,
          formatDuration,
          running ? detail?.activeRun?.startedAt : undefined,
        ),
      )
    : [];

  const usageTooltip = detail
    ? [
        ctx ? `Context: ${formatTokens(ctx.tokens)} / ${formatTokens(ctx.window)} (${formatCtxPct(ctx.pctExact)})` : "",
        `Tokens: ${formatTokens(detail.stats.totalTokens)} (in ${formatTokens(detail.stats.input)}, out ${formatTokens(detail.stats.output)})`,
        (() => {
          const h = getCacheHitRate(detail.stats);
          return h ? `Cache hit: ${h.pct.toFixed(1)}%` : "";
        })(),
        (() => {
          const t = formatTpsForRail(detail.stats, running);
          if (!t) return "";
          const e2e = !running && detail.stats.lastE2eTps !== undefined ? ` · E2E ${formatTps(detail.stats.lastE2eTps)}` : "";
          const avg = shouldShowAvgTps(detail.stats, running) ? ` · avg ${formatTps(detail.stats.avgDecodeTps)}` : "";
          return `Speed: ${t}${e2e}${avg}`;
        })(),
        detail.stats.costTotal > 0 ? `Cost: $${detail.stats.costTotal.toFixed(4)}` : "",
        "Click for details",
      ]
        .filter(Boolean)
        .join("\n")
    : undefined;

  const pickerName = detail
    ? detail.model
      ? shortModelLabel(detail.model, catalog)
      : "model"
    : hist?.model
      ? shortModelLabel(hist.model, catalog)
      : "model";
  const pickerThink = detail
    ? formatThinkingLabel(
        getEffectiveThinking(
          detail.thinkingLevel,
          getThinkingLevelsForModel(detail.model, catalog, detail.availableThinkingLevels),
        ),
      )
    : formatThinkingLabel(hist?.thinkingLevel);

  const acceptSlash = (mode: "tab" | "enter"): "run" | "handled" => {
    const hit = slashMatches[safeSlashIdx];
    if (!hit) return "handled";
    const hasArgs = /\s+\S/.test(text) || (text.startsWith("!") && text.replace(/^!+/, "").trim().length > 0);
    if (mode === "enter" && (hit.autoRun || hasArgs)) {
      if (!hasArgs && hit.autoRun) composerText.value = hit.insert.trimEnd();
      return "run";
    }
    composerText.value = hit.insert;
    taRef.current?.focus();
    return "handled";
  };

  const sLen = detail?.queue.steering.length || 0;
  const fLen = detail?.queue.followUp.length || 0;

  return (
    <footer class="ps-dock">
      {slashMatches.length > 0 && (
        <div class="orbit-glass-popover ps-slash-menu" role="listbox" aria-label="Commands">
          {slashMatches.map((m, idx) => {
            const showGroup =
              new Set(slashMatches.map((x) => x.group)).size > 1 &&
              (idx === 0 || slashMatches[idx - 1].group !== m.group);
            return (
              <div key={m.cmd}>
                {showGroup && <div class="ps-slash-group">{m.group === "handoff" ? "Handoff" : "pi"}</div>}
                <button
                  type="button"
                  role="option"
                  aria-selected={idx === safeSlashIdx}
                  class={`ps-slash-item${idx === safeSlashIdx ? " is-selected" : ""}`}
                  onMouseEnter={() => setSlashIdx(idx)}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    composerText.value = m.insert;
                    taRef.current?.focus();
                  }}
                >
                  <span class="ps-slash-cmd">{m.cmd}</span>
                  <span class="ps-slash-desc">{m.desc}</span>
                </button>
              </div>
            );
          })}
        </div>
      )}

      <UsagePopover />
      <ModelPopover />

      {sLen + fLen > 0 && (
        <div class="ps-queue-bar">
          <span>
            Queued: Steer {sLen} · Follow-up {fLen}
          </span>
          <button type="button" class="ps-link-btn" onClick={() => void clearQueuedMessages()}>
            Clear
          </button>
        </div>
      )}

      {detail?.lastError && (
        <div class="ps-stats-error" title={detail.lastError}>
          {detail.lastError}
        </div>
      )}

      {(railSpans.length > 0 || running) && (
        <div class="ps-top-rail">
          {railSpans.length > 0 ? (
            <button
              type="button"
              class={`ps-usage-pill${usagePopoverOpen.value ? " is-open" : ""}`}
              title={usageTooltip}
              onClick={(e) => {
                e.stopPropagation();
                modelPopoverOpen.value = false;
                usagePopoverOpen.value = !usagePopoverOpen.value;
              }}
            >
              {railSpans.map((seg, i) =>
                seg.cls ? (
                  <span key={i} class={seg.cls}>
                    {seg.text}
                  </span>
                ) : (
                  seg.text
                ),
              )}
            </button>
          ) : (
            <span />
          )}

          {running && (
            <SegmentedTabs<"steer" | "followUp">
              ariaLabel="Send mode while running"
              value={runningSendMode.value}
              onChange={(v) => {
                runningSendMode.value = v;
              }}
              options={[
                { value: "steer", label: "Steer" },
                { value: "followUp", label: "Queue" },
              ]}
            />
          )}
        </div>
      )}

      <div
        class={`ps-composer-card${dragOver ? " is-dragover" : ""}`}
        onDragOver={(e) => {
          if (e.dataTransfer?.types.includes("Files")) {
            e.preventDefault();
            setDragOver(true);
          }
        }}
        onDragLeave={() => setDragOver(false)}
        onDrop={(e) => {
          setDragOver(false);
          if (e.dataTransfer?.files && e.dataTransfer.files.length > 0) {
            const hasImg = Array.from(e.dataTransfer.files).some((f) => f.type.startsWith("image/"));
            if (hasImg) {
              e.preventDefault();
              void addImageFiles(e.dataTransfer.files);
            }
          }
        }}
      >
        {images.length > 0 && (
          <div class="ps-attachments">
            {images.map((img, idx) => (
              <div key={idx} class="ps-attach-chip">
                <img src={`data:${img.mimeType};base64,${img.data}`} alt={`Attachment ${idx + 1}`} />
                <button
                  type="button"
                  class="ps-attach-rm"
                  aria-label="Remove attachment"
                  onClick={() => {
                    pendingImages.value = pendingImages.value.filter((_, i) => i !== idx);
                  }}
                >
                  <CloseIcon size={10} />
                </button>
              </div>
            ))}
          </div>
        )}

        <textarea
          ref={taRef}
          rows={1}
          class="ps-composer-input"
          value={text}
          disabled={disabled}
          placeholder={
            !detail && hist
              ? "Handoff history (/agy, /ctx, /help) or click Resume…"
              : running
                ? runningSendMode.value === "steer"
                  ? "Steer pi mid-run… (/agy, /ctx)"
                  : "Queue follow-up… (/agy, /ctx)"
                : "Message pi… (/agy, /ctx, /help)"
          }
          onInput={(e) => {
            const next = (e.currentTarget as HTMLTextAreaElement).value;
            if (next === "") historyNav.cursor = -1;
            composerText.value = next;
          }}
          onPaste={(e) => {
            const items = e.clipboardData?.items;
            if (!items) return;
            const files: File[] = [];
            for (const it of Array.from(items)) {
              if (it.kind === "file" && it.type.startsWith("image/")) {
                const f = it.getAsFile();
                if (f) files.push(f);
              }
            }
            if (files.length > 0) {
              e.preventDefault();
              void addImageFiles(files);
            }
          }}
          onKeyDown={(e) => {
            if (slashMatches.length > 0) {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                setSlashIdx((i) => (i + 1) % slashMatches.length);
                return;
              }
              if (e.key === "ArrowUp") {
                e.preventDefault();
                setSlashIdx((i) => (i - 1 + slashMatches.length) % slashMatches.length);
                return;
              }
              if (e.key === "Tab") {
                e.preventDefault();
                acceptSlash("tab");
                return;
              }
              if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
                e.preventDefault();
                if (acceptSlash("enter") === "run") void handleSend();
                return;
              }
            } else if (!e.shiftKey && !e.metaKey && !e.ctrlKey && !e.altKey) {
              const ta = e.currentTarget as HTMLTextAreaElement;
              const history = promptHistoryByScope.get(getActiveScopeKey()) || [];
              if (e.key === "ArrowUp" && history.length > 0) {
                const atFirst = ta.selectionStart === ta.selectionEnd && !ta.value.slice(0, ta.selectionStart).includes("\n");
                if (atFirst) {
                  e.preventDefault();
                  if (historyNav.cursor === -1) {
                    historyNav.stash = ta.value;
                    historyNav.cursor = history.length - 1;
                  } else if (historyNav.cursor > 0) {
                    historyNav.cursor -= 1;
                  }
                  composerText.value = history[historyNav.cursor] || "";
                  return;
                }
              }
              if (e.key === "ArrowDown" && historyNav.cursor >= 0) {
                const atLast = ta.selectionStart === ta.selectionEnd && !ta.value.slice(ta.selectionEnd).includes("\n");
                if (atLast) {
                  e.preventDefault();
                  if (historyNav.cursor < history.length - 1) {
                    historyNav.cursor += 1;
                    composerText.value = history[historyNav.cursor] || "";
                  } else {
                    historyNav.cursor = -1;
                    composerText.value = historyNav.stash;
                  }
                  return;
                }
              }
            }

            if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
              e.preventDefault();
              void handleSend();
            }
          }}
        />

        <div class="ps-toolbar">
          <div class="ps-chips">
            <Button
              variant="ghost"
              iconOnly
              size="sm"
              style={{ borderRadius: "50%" }}
              disabled={!canAttach}
              title={
                !detail
                  ? "Start or resume a session to attach images"
                  : !currentModelSupportsImages()
                    ? "Current model does not support image input"
                    : `Attach images (${images.length}/4)`
              }
              aria-label="Attach images"
              onClick={() => fileRef.current?.click()}
            >
              <PlusIcon size={14} />
            </Button>
            <input
              ref={fileRef}
              type="file"
              accept="image/png,image/jpeg,image/webp,image/gif"
              multiple
              style={{ display: "none" }}
              onChange={(e) => {
                const inp = e.currentTarget as HTMLInputElement;
                if (inp.files && inp.files.length > 0) {
                  void addImageFiles(inp.files);
                  inp.value = "";
                }
              }}
            />

            <button
              type="button"
              class={`ps-model-trigger${modelPopoverOpen.value ? " is-open" : ""}`}
              disabled={!detail || closed}
              aria-haspopup="dialog"
              aria-expanded={modelPopoverOpen.value}
              title={pickerThink ? `${pickerName} · ${pickerThink}` : pickerName}
              onClick={(e) => {
                e.stopPropagation();
                usagePopoverOpen.value = false;
                modelPopoverOpen.value = !modelPopoverOpen.value;
              }}
            >
              <span class="ps-model-name">{pickerName}</span>
              {pickerThink && <span class="ps-model-think">{pickerThink}</span>}
              <CaretDownIcon size={11} />
            </button>
          </div>

          <div class="ps-actions">
            {ctx && (
              <button
                type="button"
                class={`ps-ctx-ring${ctx.pctExact >= 90 ? " danger" : ctx.pctExact >= 70 ? " warn" : ""}${usagePopoverOpen.value ? " is-open" : ""}`}
                title={usageTooltip}
                aria-label={`Context ${formatCtxPct(ctx.pctExact)}`}
                onClick={(e) => {
                  e.stopPropagation();
                  modelPopoverOpen.value = false;
                  usagePopoverOpen.value = !usagePopoverOpen.value;
                }}
              >
                <svg width="16" height="16" viewBox="0 0 18 18" style={{ transform: "rotate(-90deg)" }} aria-hidden="true">
                  <circle
                    cx="9"
                    cy="9"
                    r="6.5"
                    fill="none"
                    stroke="color-mix(in srgb, var(--orbit-fg) 18%, transparent)"
                    stroke-width="2.1"
                  />
                  <circle
                    cx="9"
                    cy="9"
                    r="6.5"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="2.1"
                    stroke-linecap="round"
                    stroke-dasharray={CTX_RING_CIRCUMFERENCE.toFixed(2)}
                    stroke-dashoffset={(CTX_RING_CIRCUMFERENCE * (1 - (ctx.pctExact > 0 ? Math.max(4, ctx.pctExact) : 0) / 100)).toFixed(2)}
                    style={{ transition: "stroke-dashoffset 220ms ease" }}
                  />
                </svg>
              </button>
            )}

            {running && (
              <button
                type="button"
                class="ps-round-btn ps-stop-btn"
                title="Abort run"
                aria-label="Abort run"
                onClick={() => void abortActiveRun()}
              >
                <StopIcon size={11} />
              </button>
            )}

            {(!running || !empty) && (
              <button
                type="button"
                class={`ps-round-btn ps-send-btn${empty ? " is-empty" : ""}`}
                disabled={disabled}
                title={
                  !detail && hist
                    ? "Run handoff command (Enter)"
                    : running
                      ? runningSendMode.value === "steer"
                        ? "Steer mid-run (Enter)"
                        : "Queue follow-up (Enter)"
                      : "Send (Enter)"
                }
                aria-label="Send"
                onClick={() => void handleSend()}
              >
                <ArrowUpIcon size={14} />
              </button>
            )}
          </div>
        </div>
      </div>
    </footer>
  );
}
