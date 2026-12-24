import { Button, openExternalLink } from "@agy-orbit/ui";
import { useEffect, useRef } from "preact/hooks";
import { ArrowDownIcon, PiMark } from "../../icons";
import { copyTextToClipboard, shortModelLabel } from "../../render-utils";
import {
  autoScrollPinned,
  bridge,
  currentDetail,
  modelsCatalog,
  openHistoricalPreview,
  openOverlay,
  refreshLists,
  timelineElRef,
  viewingHistorical,
} from "../../state";
import type { ChatItem } from "../../types";
import { AssistantMessage, UserMessage } from "./Messages";
import { ToolCard, ToolGroupCard } from "./ToolCards";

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
