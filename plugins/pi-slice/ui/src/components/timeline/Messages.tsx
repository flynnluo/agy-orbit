import { ChevronIcon } from "../../icons";
import {
  copyTextToClipboard,
  shortModelLabel,
  splitAgyContext,
} from "../../render-utils";
import {
  composerElRef,
  composerText,
  currentDetail,
  expandedContexts,
  highlightedItemId,
  modelsCatalog,
  showFlash,
  toggleSetSignal,
} from "../../state";
import type { ChatItem } from "../../types";
import { StreamingMarkdown, ThinkingBlock } from "./Markdown";

export function UserMessage({ item }: { item: ChatItem }) {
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

export function AssistantMessage({ item }: { item: ChatItem }) {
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

