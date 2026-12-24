import { Button, openExternalLink, openFileInAuxPane } from "@agy-orbit/ui";
import { useEffect, useLayoutEffect, useRef } from "preact/hooks";
import { ArrowDownIcon, ChevronIcon, PiMark, ToolIcon } from "../icons";
import {
  copyTextToClipboard,
  extractToolFilePath,
  formatDuration,
  getToolVerb,
  highlightDiffText,
  looksLikeDiff,
  renderSafeMarkdown,
  resolvePosixPath,
  shortModelLabel,
  splitAgyContext,
  splitStableMarkdownPrefix,
  summarizeToolArgs,
} from "../render-utils";
import {
  autoScrollPinned,
  bridge,
  composerElRef,
  composerText,
  currentDetail,
  expandedContexts,
  expandedThinking,
  expandedToolGroups,
  expandedTools,
  highlightedItemId,
  modelsCatalog,
  openHistoricalPreview,
  openOverlay,
  refreshLists,
  showFlash,
  thinkingDurationsMs,
  timelineElRef,
  toggleSetSignal,
  viewingHistorical,
} from "../state";
import type { AssistantBlock, ChatItem } from "../types";

function StreamingMarkdown({ text, streaming }: { text: string; streaming: boolean }) {
  const stableRef = useRef<HTMLDivElement>(null);
  const tailRef = useRef<HTMLDivElement>(null);
  const cacheRef = useRef<{ stableRaw: string; wasStreaming: boolean }>({
    stableRaw: "",
    wasStreaming: false,
  });

  useLayoutEffect(() => {
    const stableEl = stableRef.current;
    const tailEl = tailRef.current;
    if (!stableEl || !tailEl) return;

    if (!streaming) {
      stableEl.innerHTML = renderSafeMarkdown(text);
      tailEl.innerHTML = "";
      cacheRef.current = { stableRaw: text, wasStreaming: false };
      return;
    }

    const { stable, tail } = splitStableMarkdownPrefix(text);
    const cache = cacheRef.current;
    if (!cache.wasStreaming || !stable.startsWith(cache.stableRaw)) {
      stableEl.innerHTML = stable ? renderSafeMarkdown(stable) : "";
      cache.stableRaw = stable;
      cache.wasStreaming = true;
    } else if (stable.length > cache.stableRaw.length) {
      const added = renderSafeMarkdown(stable.slice(cache.stableRaw.length));
      if (added) stableEl.insertAdjacentHTML("beforeend", added);
      cache.stableRaw = stable;
    }
    tailEl.innerHTML = tail ? renderSafeMarkdown(tail) : "";
  }, [text, streaming]);

  return (
    <div class="md-text">
      <div ref={stableRef} />
      <div ref={tailRef} />
    </div>
  );
}

function ThinkingBlock({
  itemId,
  block,
  streaming,
}: {
  itemId: string;
  block: AssistantBlock;
  streaming: boolean;
}) {
  const key = `${itemId}:${block.contentIndex}`;
  const isOpen = expandedThinking.value.has(key);
  const text = block.thinking || "";
  const durMs = thinkingDurationsMs.get(key);
  const bodyRef = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    if (isOpen && bodyRef.current) {
      bodyRef.current.innerHTML = renderSafeMarkdown(text);
    }
  }, [isOpen, text]);

  return (
    <div>
      <button
        type="button"
        class={`ps-think-toggle${isOpen ? " is-open" : ""}`}
        onClick={() => toggleSetSignal(expandedThinking, key)}
      >
        <span class="ps-chev">
          <ChevronIcon size={12} />
        </span>
        {streaming && durMs === undefined ? (
          <>
            <span>Thinking…</span>
            {text.length > 0 && <span class="ps-think-count">{text.length}c</span>}
          </>
        ) : durMs !== undefined && durMs >= 200 ? (
          <span>Thought for {formatDuration(durMs)}</span>
        ) : (
          <>
            <span>Thought</span>
            <span class="ps-think-count">{text.length}c</span>
          </>
        )}
      </button>
      {isOpen && <div ref={bodyRef} class="ps-think-body md-text" />}
    </div>
  );
}

function ToolCard({ item }: { item: ChatItem }) {
  const tool = item.tool!;
  const isOpen = expandedTools.value.has(tool.toolCallId);
  const rawFp = extractToolFilePath(tool.args);
  const baseCwd = currentDetail.value?.cwd || viewingHistorical.value?.cwd || "";
  const absPath = rawFp ? (rawFp.startsWith("/") ? rawFp : baseCwd ? resolvePosixPath(baseCwd, rawFp) : "") : "";
  const parts = rawFp ? rawFp.split("/").filter(Boolean) : [];
  const fileDisplay = rawFp ? (parts.length >= 2 ? `${parts[parts.length - 2]}/${parts[parts.length - 1]}` : rawFp) : "";
  const isDiff = tool.outputText ? looksLikeDiff(tool.outputText) : false;

  const argsStr =
    tool.args !== undefined
      ? typeof tool.args === "string"
        ? tool.args
        : (() => {
            try {
              return JSON.stringify(tool.args, null, 2);
            } catch {
              return String(tool.args);
            }
          })()
      : null;

  const diffRef = useRef<HTMLPreElement>(null);
  useLayoutEffect(() => {
    if (isOpen && isDiff && diffRef.current) {
      diffRef.current.innerHTML = highlightDiffText(tool.outputText);
    }
  }, [isOpen, isDiff, tool.outputText]);

  return (
    <div
      class={`ps-tool-card${tool.status === "error" ? " is-error" : ""}${isOpen ? " is-open" : ""}`}
      data-item-id={item.id}
    >
      <button
        type="button"
        class="ps-tool-head"
        onClick={() => toggleSetSignal(expandedTools, tool.toolCallId)}
      >
        <span class="ps-tool-icon">
          <ToolIcon toolName={tool.toolName} size={12} />
        </span>
        <span class="ps-tool-name">{getToolVerb(tool.toolName, tool.status)}</span>
        {absPath ? (
          <span
            class="ps-tool-file"
            role="link"
            tabIndex={0}
            title={`Open ${absPath}`}
            onClick={(e) => {
              e.stopPropagation();
              void openFileInAuxPane(bridge, absPath);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                e.stopPropagation();
                void openFileInAuxPane(bridge, absPath);
              }
            }}
          >
            {fileDisplay}
          </span>
        ) : (
          <span class="ps-tool-preview">{summarizeToolArgs(tool.args)}</span>
        )}
        <span class="ps-tool-dur">{tool.status === "running" ? "…" : formatDuration(tool.durationMs)}</span>
        <span class={`ps-tool-dot ${tool.status}`} />
        <span class="ps-tool-chev">
          <ChevronIcon size={12} />
        </span>
      </button>

      {isOpen && (
        <div class="ps-tool-body">
          {argsStr !== null && (
            <>
              <div class="ps-tool-sec-lbl">
                <span>Arguments</span>
                {absPath && (
                  <button
                    type="button"
                    class="ps-link-btn"
                    onClick={(e) => {
                      e.stopPropagation();
                      void openFileInAuxPane(bridge, absPath);
                    }}
                  >
                    Open file
                  </button>
                )}
              </div>
              <pre class="ps-tool-pre">{argsStr}</pre>
            </>
          )}
          {tool.outputText && (
            <>
              <div class="ps-tool-sec-lbl">{tool.truncated ? "Output (truncated)" : "Output"}</div>
              {isDiff ? (
                <pre ref={diffRef} class="ps-tool-pre is-diff" />
              ) : (
                <pre class="ps-tool-pre">{tool.outputText}</pre>
              )}
            </>
          )}
        </div>
      )}
    </div>
  );
}

function ToolGroupCard({ group }: { group: ChatItem[] }) {
  const groupKey = `tg-${group[0].tool!.toolCallId}`;
  const isOpen = expandedToolGroups.value.has(groupKey);
  const counts = new Map<string, number>();
  let totalMs = 0;
  for (const it of group) {
    const t = it.tool!;
    counts.set(t.toolName, (counts.get(t.toolName) || 0) + 1);
    if (typeof t.durationMs === "number") totalMs += t.durationMs;
  }
  const uniqueNames = Array.from(counts.keys());
  const label =
    uniqueNames.length === 1
      ? `${group.length} ${uniqueNames[0]} calls`
      : `${group.length} tool calls (${uniqueNames.slice(0, 3).join(", ")}${uniqueNames.length > 3 ? "…" : ""})`;

  return (
    <div class={isOpen ? "is-open" : undefined}>
      <button
        type="button"
        class="ps-tool-group-head"
        onClick={() => toggleSetSignal(expandedToolGroups, groupKey)}
      >
        <span class="ps-tool-icon">
          <ToolIcon toolName={uniqueNames.length === 1 ? uniqueNames[0] : "tool"} size={12} />
        </span>
        <span style={{ flex: "1 1 auto", minWidth: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
          {label}
        </span>
        <span class="ps-tool-dur">{totalMs > 0 ? formatDuration(totalMs) : ""}</span>
        <span class="ps-tool-dot" />
        <span class="ps-tool-chev">
          <ChevronIcon size={12} />
        </span>
      </button>
      {isOpen && (
        <div class="ps-tool-group-body">
          {group.map((it) => (
            <ToolCard key={it.id} item={it} />
          ))}
        </div>
      )}
    </div>
  );
}

function UserMessage({ item }: { item: ChatItem }) {
  const { context, body } = splitAgyContext(item.text || "");
  const cleanText = body || (context ? "" : item.text || "");
  const ctxKey = `ctx-${item.id}`;
  const isCtxOpen = expandedContexts.value.has(ctxKey);
  const canRetry = Boolean(currentDetail.value && currentDetail.value.status !== "closed");
  const highlighted = highlightedItemId.value === item.id;

  return (
    <div class={`ps-msg ps-msg-user${highlighted ? " is-highlighted" : ""}`} data-item-id={item.id}>
      <div class="ps-msg-meta">
        <span class={`ps-origin${item.origin === "agent" ? " agent" : ""}`}>
          {item.origin === "agent" ? "AGY" : item.origin === "sidebar" ? "You" : "History"}
        </span>
        {cleanText && (
          <div class="ps-msg-actions inline">
            <button
              type="button"
              class="ps-msg-action"
              onClick={async () => {
                if (await copyTextToClipboard(cleanText)) showFlash("Copied");
              }}
            >
              Copy
            </button>
            {canRetry && (
              <button
                type="button"
                class="ps-msg-action"
                title="Load back into composer to edit or resend"
                onClick={() => {
                  composerText.value = cleanText;
                  composerElRef.current?.focus();
                }}
              >
                Retry
              </button>
            )}
          </div>
        )}
      </div>

      {context && (
        <div>
          <button
            type="button"
            class={`ps-ctx-toggle${isCtxOpen ? " is-open" : ""}`}
            onClick={() => toggleSetSignal(expandedContexts, ctxKey)}
          >
            <span class="ps-chev">
              <ChevronIcon size={10} />
            </span>
            <span>Context · {context.length}c</span>
          </button>
          {isCtxOpen && <div class="ps-ctx-body">{context}</div>}
        </div>
      )}

      {item.images && item.images.length > 0 && (
        <div class="ps-msg-images">
          {item.images.map((img, i) => (
            <img
              key={i}
              class="ps-msg-thumb"
              src={`data:${img.mimeType};base64,${img.data}`}
              alt="Attached image"
            />
          ))}
        </div>
      )}

      {cleanText && <div class="ps-msg-bubble">{cleanText}</div>}
    </div>
  );
}

function AssistantMessage({ item }: { item: ChatItem }) {
  const blocks = item.blocks || [];
  const hasText = blocks.some((b) => b.type === "text" && b.text?.trim());
  const catalog = modelsCatalog.value;

  return (
    <div class="ps-msg" data-item-id={item.id}>
      {blocks.map((bl) => {
        if (bl.type === "thinking") {
          if (!(bl.thinking || "") && !item.streaming) return null;
          return <ThinkingBlock key={`${item.id}:${bl.contentIndex}`} itemId={item.id} block={bl} streaming={Boolean(item.streaming)} />;
        }
        if (bl.type === "text") {
          return <StreamingMarkdown key={`${item.id}:${bl.contentIndex}`} text={bl.text || ""} streaming={Boolean(item.streaming)} />;
        }
        return null;
      })}

      {item.streaming && (
        <div class="ps-msg-meta">
          <span>
            {shortModelLabel(item.model, catalog)}
            {item.thinkingLevel ? ` · ${item.thinkingLevel}` : ""}
          </span>
          <span class="ps-stream-dot" />
        </div>
      )}

      {item.errorMessage && <div class="ps-notice error">{item.errorMessage}</div>}

      {!item.streaming && hasText && (
        <div class="ps-msg-actions">
          <button
            type="button"
            class="ps-msg-action"
            onClick={async () => {
              const txt = blocks
                .filter((b) => b.type === "text" && b.text?.trim())
                .map((b) => b.text)
                .join("\n\n");
              if (await copyTextToClipboard(txt)) showFlash("Copied");
            }}
          >
            Copy
          </button>
        </div>
      )}
    </div>
  );
}

export function Timeline() {
  const detail = currentDetail.value;
  const hist = !detail ? viewingHistorical.value : null;
  const items = detail?.items ?? hist?.items ?? [];
  const scrollRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    timelineElRef.current = scrollRef.current;
    return () => {
      if (timelineElRef.current === scrollRef.current) timelineElRef.current = null;
    };
  }, []);

  useEffect(() => {
    const el = scrollRef.current;
    if (el && autoScrollPinned.value) {
      el.scrollTop = el.scrollHeight;
    }
  }, [items, detail?.sessionKey, hist?.filePath]);

  const handleClick = (e: MouseEvent) => {
    const target = e.target as HTMLElement | null;
    const extLink = target?.closest<HTMLAnchorElement>("a.md-link");
    if (extLink) {
      const href = extLink.getAttribute("href") || "";
      if (/^(https?:\/\/|mailto:)/i.test(href)) {
        e.preventDefault();
        void openExternalLink(bridge, href);
      }
      return;
    }
    const copyBtn = target?.closest<HTMLButtonElement>(".code-copy-btn");
    if (!copyBtn) return;
    const codeText = copyBtn.closest(".code-block")?.querySelector("pre code")?.textContent || "";
    void copyTextToClipboard(codeText).then((ok) => {
      if (!ok) return;
      copyBtn.textContent = "Copied";
      copyBtn.classList.add("copied");
      window.setTimeout(() => {
        copyBtn.textContent = "Copy";
        copyBtn.classList.remove("copied");
      }, 1500);
    });
  };

  const visibleItems = items.filter((item) => {
    if (item.kind !== "assistant") return true;
    return (
      item.streaming ||
      Boolean(item.errorMessage) ||
      (item.blocks || []).some(
        (b) => (b.type === "text" && b.text?.trim()) || (b.type === "thinking" && b.thinking?.trim()),
      )
    );
  });

  const nodes: preact.JSX.Element[] = [];
  const droppedCount = detail?.droppedItemsCount || 0;
  if (droppedCount > 0 && detail) {
    nodes.push(
      <div key="trunc-notice" class="ps-trunc-bar">
        <span>
          Earlier {droppedCount} message{droppedCount === 1 ? "" : "s"} omitted from live view.
        </span>
        {detail.sessionFile && (
          <button
            type="button"
            class="ps-link-btn"
            onClick={() =>
              void openHistoricalPreview({
                filePath: detail.sessionFile!,
                title: detail.title,
                cwd: detail.cwd,
              })
            }
          >
            View history
          </button>
        )}
      </div>,
    );
  }

  for (let i = 0; i < visibleItems.length; i += 1) {
    const item = visibleItems[i];
    if (item.kind === "tool" && item.tool && item.tool.status === "done") {
      const group: ChatItem[] = [item];
      let j = i + 1;
      while (j < visibleItems.length) {
        const next = visibleItems[j];
        if (next.kind === "tool" && next.tool && next.tool.status === "done") {
          group.push(next);
          j += 1;
        } else break;
      }
      if (group.length >= 3) {
        nodes.push(<ToolGroupCard key={`tg-${group[0].tool!.toolCallId}`} group={group} />);
        i = j - 1;
        continue;
      }
    }
    if (item.kind === "user") nodes.push(<UserMessage key={item.id} item={item} />);
    else if (item.kind === "assistant") nodes.push(<AssistantMessage key={item.id} item={item} />);
    else if (item.kind === "tool" && item.tool) nodes.push(<ToolCard key={item.id} item={item} />);
    else {
      const text = item.text || (item.kind === "compaction" ? "Compaction" : item.kind === "error" ? "Error" : "");
      const cls =
        item.kind === "compaction"
          ? "ps-notice compaction"
          : item.kind === "error"
            ? "ps-notice error"
            : "ps-notice";
      nodes.push(
        <div key={item.id} class={cls}>
          {text}
        </div>,
      );
    }
  }

  return (
    <div class="ps-timeline-wrap">
      <div
        ref={scrollRef}
        class="ps-timeline"
        onScroll={(e) => {
          const el = e.currentTarget as HTMLDivElement;
          const gap = el.scrollHeight - el.scrollTop - el.clientHeight;
          autoScrollPinned.value = gap < 80;
        }}
        onClick={handleClick}
      >
        {items.length === 0 ? (
          <div class="ps-empty">
            <div class="ps-empty-mark">
              <PiMark size={26} />
            </div>
            {detail ? (
              <>
                <div class="ps-empty-title">Session ready</div>
                <div class="ps-empty-sub">
                  Message <code>{shortModelLabel(detail.model, modelsCatalog.value)}</code> below to begin.
                </div>
              </>
            ) : (
              <>
                <div class="ps-empty-title">Pi Slice</div>
                <div class="ps-empty-sub">
                  Run <code>/pi</code> or start a session below to monitor and steer local <code>pi</code> runs.
                </div>
                <div style={{ display: "flex", gap: "6px", marginTop: "6px" }}>
                  <Button
                    variant="primary"
                    size="sm"
                    onClick={(e) => {
                      e.stopPropagation();
                      openOverlay.value = "new";
                    }}
                  >
                    New session
                  </Button>
                  <Button
                    variant="subtle"
                    size="sm"
                    onClick={(e) => {
                      e.stopPropagation();
                      openOverlay.value = "sessions";
                      void refreshLists();
                    }}
                  >
                    History
                  </Button>
                </div>
              </>
            )}
          </div>
        ) : (
          nodes
        )}
      </div>

      {!autoScrollPinned.value && items.length > 0 && (
        <button
          type="button"
          class="orbit-glass-popover ps-scroll-bottom"
          title="Jump to latest"
          aria-label="Jump to latest"
          onClick={() => {
            autoScrollPinned.value = true;
            scrollRef.current?.scrollTo({ top: scrollRef.current.scrollHeight, behavior: "smooth" });
          }}
        >
          <ArrowDownIcon size={13} />
        </button>
      )}
    </div>
  );
}
