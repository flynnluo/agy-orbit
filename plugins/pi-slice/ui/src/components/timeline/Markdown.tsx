import { useLayoutEffect, useRef } from "preact/hooks";
import { ChevronIcon } from "../../icons";
import {
  formatDuration,
  renderPiMarkdown,
  splitStableMarkdownPrefix,
} from "../../render-utils";
import {
  expandedThinking,
  thinkingDurationsMs,
  toggleSetSignal,
} from "../../state";
import type { AssistantBlock } from "../../types";

export function StreamingMarkdown({ text, streaming }: { text: string; streaming: boolean }) {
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
      stableEl.innerHTML = renderPiMarkdown(text);
      tailEl.innerHTML = "";
      cacheRef.current = { stableRaw: text, wasStreaming: false };
      return;
    }

    const { stable, tail } = splitStableMarkdownPrefix(text);
    const cache = cacheRef.current;
    if (!cache.wasStreaming || !stable.startsWith(cache.stableRaw)) {
      stableEl.innerHTML = stable ? renderPiMarkdown(stable) : "";
      cache.stableRaw = stable;
      cache.wasStreaming = true;
    } else if (stable.length > cache.stableRaw.length) {
      const added = renderPiMarkdown(stable.slice(cache.stableRaw.length));
      if (added) stableEl.insertAdjacentHTML("beforeend", added);
      cache.stableRaw = stable;
    }
    tailEl.innerHTML = tail ? renderPiMarkdown(tail) : "";
  }, [text, streaming]);

  return (
    <div class="md-text">
      <div ref={stableRef} />
      <div ref={tailRef} />
    </div>
  );
}

export function ThinkingBlock({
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
      bodyRef.current.innerHTML = renderPiMarkdown(text);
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

