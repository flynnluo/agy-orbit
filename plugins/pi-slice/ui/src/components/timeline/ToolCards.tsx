import { openFileInAuxPane } from "@agy-orbit/ui";
import { useLayoutEffect, useRef } from "preact/hooks";
import { ChevronIcon, ToolIcon } from "../../icons";
import {
  extractToolFilePath,
  formatDuration,
  getToolVerb,
  highlightDiffText,
  looksLikeDiff,
  resolvePosixPath,
  summarizeToolArgs,
} from "../../render-utils";
import {
  bridge,
  currentDetail,
  expandedToolGroups,
  expandedTools,
  toggleSetSignal,
  viewingHistorical,
} from "../../state";
import type { ChatItem } from "../../types";

export function ToolCard({ item }: { item: ChatItem }) {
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

export function ToolGroupCard({ group }: { group: ChatItem[] }) {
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

