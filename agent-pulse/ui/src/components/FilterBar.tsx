import { CustomSelect, Popover, SegmentedTabs, type SelectOption } from "../kit";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { shortSessionId } from "../format";
import { AgentIcon, ModelBrandIcon, UiIcon } from "../icons";
import { SUB_OPTIONS } from "../metrics";
import {
  agentFilter,
  clearBucketSelection,
  expandedLogUid,
  modelFilter,
  page,
  phoneNarrow,
  resetFilters,
  runQuery,
  sessionFilter,
  shouldShowResetFilters,
  subagentFilter,
} from "../state";
import type { AgentSlug, DashboardPayload, SubagentFilter } from "../types";

const MAX_INLINE_AGENTS = 4;

type AvailableAgent = DashboardPayload["availableAgents"][number];

export function AgentInlineStrip({
  agents,
  value,
  onChange,
}: {
  agents: ReadonlyArray<AvailableAgent>;
  value: AgentSlug | "all";
  onChange: (next: AgentSlug | "all") => void;
}) {
  const hasOverflow = agents.length > MAX_INLINE_AGENTS;
  const inlineAgents = hasOverflow ? agents.slice(0, MAX_INLINE_AGENTS - 1) : agents;
  const overflowAgents = hasOverflow ? agents.slice(MAX_INLINE_AGENTS - 1) : [];
  const activeOverflow = overflowAgents.find((a) => a.slug === value) ?? null;
  const [moreOpen, setMoreOpen] = useState(false);

  const trackRef = useRef<HTMLDivElement>(null);
  const slotRefs = useRef<Array<HTMLElement | null>>([]);
  const measured = useRef(false);
  const [anim, setAnim] = useState(false);
  const [thumb, setThumb] = useState({ x: 0, w: 0, ready: false });

  const agentKey = agents.map((a) => a.slug).join(",");

  const measure = () => {
    const track = trackRef.current;
    if (!track) return;
    let idx = -1;
    if (value === "all") {
      idx = 0;
    } else {
      const i = inlineAgents.findIndex((a) => a.slug === value);
      if (i >= 0) idx = 1 + i;
      else if (activeOverflow !== null) idx = 1 + inlineAgents.length;
    }
    const el = idx >= 0 ? slotRefs.current[idx] : null;
    if (!el) {
      setThumb((p) => ({ ...p, ready: false }));
      return;
    }
    const tr = track.getBoundingClientRect();
    const er = el.getBoundingClientRect();
    setThumb({
      x: Math.round(er.left - tr.left - track.clientLeft),
      w: Math.round(er.width),
      ready: true,
    });
    if (!measured.current) {
      measured.current = true;
      window.requestAnimationFrame(() => setAnim(true));
    }
  };

  useLayoutEffect(measure, [value, agentKey]);
  useEffect(() => {
    const el = trackRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [value, agentKey]);

  return (
    <div ref={trackRef} class="ap-tabs ap-agent-tabs" role="tablist" aria-label="Apps">
      <span
        class="ap-tabs-thumb"
        aria-hidden="true"
        style={{
          width: `${thumb.w}px`,
          transform: `translateX(${thumb.x}px)`,
          opacity: thumb.ready ? 1 : 0,
          transition: anim ? undefined : "none",
        }}
      />
      <button
        ref={(n) => {
          slotRefs.current[0] = n;
        }}
        type="button"
        role="tab"
        aria-selected={value === "all"}
        class="ap-tab ap-agent-tab"
        onClick={() => {
          setMoreOpen(false);
          onChange("all");
        }}
      >
        All
      </button>

      {inlineAgents.map((a, i) => (
        <button
          key={a.slug}
          ref={(n) => {
            slotRefs.current[1 + i] = n;
          }}
          type="button"
          role="tab"
          aria-selected={value === a.slug}
          title={`${a.label} · ${a.reqCount.toLocaleString()} requests`}
          class="ap-tab ap-agent-tab ap-agent-tab--icon"
          onClick={() => {
            setMoreOpen(false);
            onChange(a.slug);
          }}
        >
          <AgentIcon slug={a.slug} size={14} />
        </button>
      ))}

      {hasOverflow && (
        <Popover
          open={moreOpen}
          onOpenChange={setMoreOpen}
          align="start"
          class="ap-select-menu"
          trigger={
            <button
              ref={(n) => {
                slotRefs.current[1 + inlineAgents.length] = n;
              }}
              type="button"
              role="tab"
              aria-selected={activeOverflow !== null}
              aria-haspopup="listbox"
              aria-expanded={moreOpen}
              class="ap-tab ap-agent-tab ap-agent-tab--icon"
              title={
                activeOverflow
                  ? `${activeOverflow.label} · ${activeOverflow.reqCount}`
                  : `${overflowAgents.length} more apps`
              }
              onClick={() => setMoreOpen((v) => !v)}
            >
              {activeOverflow ? (
                <AgentIcon slug={activeOverflow.slug} size={14} />
              ) : (
                <UiIcon kind="more" size={13} />
              )}
            </button>
          }
        >
          <div role="listbox" aria-label="More apps" style={{ display: "flex", flexDirection: "column", gap: "2px" }}>
            {overflowAgents.map((a) => {
              const sel = a.slug === value;
              return (
                <button
                  key={a.slug}
                  type="button"
                  role="option"
                  aria-selected={sel}
                  class="ap-select-option"
                  onClick={() => {
                    onChange(a.slug);
                    setMoreOpen(false);
                  }}
                >
                  <span class="ap-agent-more-opt">
                    <AgentIcon slug={a.slug} size={14} />
                    <span>{a.label}</span>
                  </span>
                  <span class="ap-select-end">
                    <span class="ap-select-meta">{String(a.reqCount)}</span>
                    {sel && <UiIcon kind="check" size={12} />}
                  </span>
                </button>
              );
            })}
          </div>
        </Popover>
      )}
    </div>
  );
}

export function ModelSelect({ payload, align = "end" }: { payload: DashboardPayload; align?: "start" | "end" }) {
  const activeModels = payload.availableModelCounts
    ? payload.availableModelCounts
    : payload.availableModels.map((name) => ({ name, reqCount: undefined as number | undefined }));

  const modelOptions: Array<SelectOption<string>> = [
    { value: "", label: "All Models" },
    ...activeModels.map((m) => ({
      value: m.name,
      label: m.name,
      icon: <ModelBrandIcon model={m.name} size={13} />,
      meta: m.reqCount !== undefined ? String(m.reqCount) : undefined,
    })),
  ];
  if (modelFilter.value && !activeModels.some((m) => m.name === modelFilter.value)) {
    modelOptions.push({
      value: modelFilter.value,
      label: modelFilter.value,
      icon: <ModelBrandIcon model={modelFilter.value} size={13} />,
      meta: "0",
    });
  }

  return (
    <CustomSelect
      class="ap-model-select"
      ariaLabel="Model"
      align={align}
      searchable
      searchPlaceholder="Filter models…"
      options={modelOptions}
      value={modelFilter.value}
      onChange={(next) => {
        modelFilter.value = next;
        expandedLogUid.value = null;
        page.value = 1;
        void runQuery();
      }}
    />
  );
}

export function ResetFiltersButton() {
  if (!shouldShowResetFilters()) return null;
  return (
    <button
      type="button"
      class="ap-reset-link"
      title="Reset all filters"
      aria-label="Reset all filters"
      onClick={() => {
        clearBucketSelection();
        resetFilters();
      }}
    >
      <UiIcon kind="refresh" size={11} />
      <span>Reset</span>
    </button>
  );
}

export function ActiveFilterChips({ bucketLabel }: { bucketLabel?: string | null }) {
  const showBucket = Boolean(bucketLabel);
  const showSession = Boolean(sessionFilter.value);
  if (!showBucket && !showSession) return null;
  return (
    <div class="ap-filter-chips">
      {showBucket && (
        <button
          type="button"
          class="ap-chip"
          title="Clear time range filter"
          onClick={() => {
            clearBucketSelection();
            expandedLogUid.value = null;
            page.value = 1;
            void runQuery();
          }}
        >
          <span class="ap-chip-dot" aria-hidden="true" />
          <span class="ap-num">{bucketLabel}</span>
          <UiIcon kind="close" size={10} />
        </button>
      )}

      {showSession && (
        <button
          type="button"
          class="ap-chip"
          title={`Session: ${sessionFilter.value} (click to clear)`}
          onClick={() => {
            sessionFilter.value = "";
            expandedLogUid.value = null;
            page.value = 1;
            void runQuery();
          }}
        >
          <span class="ap-chip-dot" aria-hidden="true" />
          <span class="ap-mono">Session {shortSessionId(sessionFilter.value)}</span>
          <UiIcon kind="close" size={10} />
        </button>
      )}
    </div>
  );
}

/** Narrow-pane balanced global scope bar: Apps left, Scope right (relocates to subbar on <520px). */
export function FilterBar({ payload }: { payload: DashboardPayload }) {
  const isPhone = phoneNarrow.value;
  return (
    <div class="ap-scope-row">
      <AgentInlineStrip
        agents={payload.availableAgents}
        value={agentFilter.value}
        onChange={(next) => {
          agentFilter.value = next;
          expandedLogUid.value = null;
          page.value = 1;
          void runQuery();
        }}
      />
      {!isPhone && (
        <SegmentedTabs<SubagentFilter>
          ariaLabel="Scope"
          class="ap-mini-tabs"
          value={subagentFilter.value}
          onChange={(next) => {
            subagentFilter.value = next;
            expandedLogUid.value = null;
            page.value = 1;
            void runQuery({ savePrefs: { subagentFilter: next } });
          }}
          options={SUB_OPTIONS}
        />
      )}
    </div>
  );
}
