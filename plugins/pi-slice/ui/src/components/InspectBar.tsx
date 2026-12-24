import { openFileInAuxPane } from "@agy-orbit/ui";
import { formatClockTime, splitAgyContext } from "../render-utils";
import {
  bridge,
  clearPendingDelete,
  currentDetail,
  jumpToTimelineItem,
  openInspectPanel,
  openOverlay,
} from "../state";
import type { ChatItem, InterventionRecord } from "../types";

export function InspectBar() {
  const detail = currentDetail.value;
  if (!detail) return null;
  const files = detail.touchedFiles || [];
  const interventions = detail.interventions || [];
  const agyPrompts = detail.items.filter((it) => it.kind === "user" && it.origin === "agent");
  const agyCount = agyPrompts.length + interventions.length;
  if (files.length === 0 && agyCount === 0) return null;

  const activePanel =
    openInspectPanel.value === "files" && files.length === 0
      ? null
      : openInspectPanel.value === "agy" && agyCount === 0
        ? null
        : openInspectPanel.value;

  const toggle = (panel: "files" | "agy") => {
    const next = activePanel === panel ? null : panel;
    if (next) {
      clearPendingDelete();
      openOverlay.value = null;
    }
    openInspectPanel.value = next;
  };

  type AgyEntry =
    | { kind: "prompt"; timestamp: number; item: ChatItem }
    | { kind: "intervention"; timestamp: number; iv: InterventionRecord };

  const agyEntries: AgyEntry[] =
    activePanel === "agy"
      ? [
          ...agyPrompts.map((item) => ({ kind: "prompt" as const, timestamp: item.timestamp, item })),
          ...interventions.map((iv) => ({ kind: "intervention" as const, timestamp: iv.timestamp, iv })),
        ].sort((a, b) => b.timestamp - a.timestamp)
      : [];

  return (
    <div class="ps-inspect-anchor">
      <div class="ps-inspect-bar">
        {files.length > 0 && (
          <button
            type="button"
            class={`ps-inspect-pill${activePanel === "files" ? " is-active" : ""}`}
            aria-expanded={activePanel === "files"}
            onClick={(e) => {
              e.stopPropagation();
              toggle("files");
            }}
          >
            <span>Files</span>
            <span class="orbit-muted">{files.length}</span>
          </button>
        )}
        {agyCount > 0 && (
          <button
            type="button"
            class={`ps-inspect-pill${activePanel === "agy" ? " is-active" : ""}`}
            aria-expanded={activePanel === "agy"}
            title={
              interventions.length > 0
                ? `AGY prompts (${agyPrompts.length}) & sidebar interventions (${interventions.length})`
                : `AGY prompts (${agyPrompts.length})`
            }
            onClick={(e) => {
              e.stopPropagation();
              toggle("agy");
            }}
          >
            {interventions.length > 0 && <span class="ps-inspect-dot" aria-hidden="true" />}
            <span>AGY</span>
            <span class="orbit-muted">{agyCount}</span>
          </button>
        )}
      </div>

      {activePanel && (
        <div
          class="orbit-glass-popover ps-inspect-drawer"
          role="region"
          aria-label="Session inspector"
          onClick={(e) => e.stopPropagation()}
        >
          <div class="ps-inspect-head">
            <strong style={{ color: "var(--orbit-fg-2)" }}>
              {activePanel === "files"
                ? `Touched files · ${files.length}`
                : interventions.length > 0
                  ? `AGY & interventions · ${agyCount}`
                  : `AGY history · ${agyPrompts.length}`}
            </strong>
            <span>{activePanel === "files" ? "Click to open" : "Click prompt to jump"}</span>
          </div>

          {activePanel === "files"
            ? files.map((f) => {
                const parts = f.path.split("/");
                const base = parts[parts.length - 1] || f.path;
                const parent = parts.length >= 2 ? parts[parts.length - 2] : "";
                return (
                  <button
                    key={f.path}
                    type="button"
                    class="ps-inspect-row"
                    title={f.path}
                    onClick={() => void openFileInAuxPane(bridge, f.path)}
                  >
                    <span class="ps-inspect-path">{parent ? `${parent}/${base}` : base}</span>
                    <span class={`ps-tag ${f.action}`}>{f.count > 1 ? `${f.action} ×${f.count}` : f.action}</span>
                  </button>
                );
              })
            : agyEntries.map((entry, idx) => {
                if (entry.kind === "prompt") {
                  const { context, body } = splitAgyContext(entry.item.text || "");
                  const preview = (body || context || "(empty prompt)").replace(/\s+/g, " ").trim().slice(0, 120);
                  return (
                    <button
                      key={`p-${entry.item.id}`}
                      type="button"
                      class="ps-inspect-row"
                      title={preview}
                      onClick={() => {
                        openInspectPanel.value = null;
                        jumpToTimelineItem(entry.item.id);
                      }}
                    >
                      <span class="ps-inspect-path">{preview}</span>
                      <span class="ps-inspect-tags">
                        {context && <span class="ps-tag">ctx</span>}
                        <span class="ps-tag agy">AGY</span>
                        <span class="ps-tag">{formatClockTime(entry.timestamp)}</span>
                      </span>
                    </button>
                  );
                }
                return (
                  <div key={`iv-${idx}-${entry.timestamp}`} class="ps-inspect-row is-static">
                    <span class="ps-inspect-path" title={`${entry.iv.type}: ${entry.iv.detail}`}>
                      {entry.iv.detail}
                    </span>
                    <span class="ps-inspect-tags">
                      <span class="ps-tag intervention">{entry.iv.type}</span>
                      <span class="ps-tag">{formatClockTime(entry.timestamp)}</span>
                    </span>
                  </div>
                );
              })}
        </div>
      )}
    </div>
  );
}
