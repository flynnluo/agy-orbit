import { CustomSelect, Popover, type SelectOption } from "../kit";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { shortSessionId } from "../format";
import { AgentIcon, UiIcon } from "../icons";
import {
  agentFilter,
  expandedLogUid,
  hasActiveFilters,
  modelFilter,
  page,
  resetFilters,
  runQuery,
  sessionFilter,
} from "../state";
import type { AgentSlug, DashboardPayload } from "../types";

const MAX_INLINE_AGENTS = 4;

type AvailableAgent = DashboardPayload["availableAgents"][number];

function AgentTabs({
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
      const inlineIdx = inlineAgents.findIndex((a) => a.slug === value);
      if (inlineIdx >= 0) idx = 1 + inlineIdx;
      else if (activeOverflow !== null) idx = 1 + inlineAgents.length;
    }
    const el = idx >= 0 ? slotRefs.current[idx] : null;
    if (!el) return setThumb((p) => ({ ...p, ready: false }));
    const tr = track.getBoundingClientRect();
    const er = el.getBoundingClientRect();
    const x = Math.round(er.left - tr.left - track.clientLeft);
    const w = Math.round(er.width);
    setThumb({ x, w, ready: true });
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
    <div ref={trackRef} class="orbit-tabs ap-agent-tabs" role="tablist" aria-label="Agent filter">
      <span
        class="orbit-tabs-thumb"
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
        class="orbit-tab"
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
          title={`${a.label} (${a.reqCount})`}
          class="orbit-tab"
          onClick={() => {
            setMoreOpen(false);
            onChange(a.slug);
          }}
        >
          <span class="ap-agent-tab-icon">
            <AgentIcon slug={a.slug} size={13} />
          </span>
        </button>
      ))}

      {hasOverflow && (
        <Popover
          open={moreOpen}
          onOpenChange={setMoreOpen}
          align="start"
          anchorClass="ap-agent-more-anchor"
          class="orbit-select-menu ap-agent-more-menu"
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
              class="orbit-tab ap-agent-more-btn"
              title={
                activeOverflow
                  ? `${activeOverflow.label} (${activeOverflow.reqCount}) · More agents`
                  : `${overflowAgents.length} more agents`
              }
              onClick={() => setMoreOpen((v) => !v)}
            >
              {activeOverflow ? (
                <span class="ap-agent-tab-icon">
                  <AgentIcon slug={activeOverflow.slug} size={13} />
                </span>
              ) : (
                <UiIcon kind="more" size={13} />
              )}
            </button>
          }
        >
          <div role="listbox" aria-label="More agents" style={{ display: "flex", flexDirection: "column", gap: "2px" }}>
            {overflowAgents.map((a) => {
              const sel = a.slug === value;
              return (
                <button
                  key={a.slug}
                  type="button"
                  role="option"
                  aria-selected={sel}
                  class="orbit-select-option"
                  onClick={() => {
                    onChange(a.slug);
                    setMoreOpen(false);
                  }}
                >
                  <span class="ap-agent-more-opt">
                    <AgentIcon slug={a.slug} size={13} />
                    <span>{a.label}</span>
                  </span>
                  <span class="orbit-select-end">
                    <span class="orbit-select-meta">{String(a.reqCount)}</span>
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

export function FilterBar({ payload }: { payload: DashboardPayload }) {
  const activeModels = payload.availableModelCounts
    ? payload.availableModelCounts
    : payload.availableModels.map((name) => ({ name, reqCount: undefined as number | undefined }));

  const modelOptions: Array<SelectOption<string>> = [
    { value: "", label: "All Models" },
    ...activeModels.map((m) => ({
      value: m.name,
      label: m.name,
      meta: m.reqCount !== undefined ? String(m.reqCount) : undefined,
    })),
  ];
  if (modelFilter.value && !activeModels.some((m) => m.name === modelFilter.value)) {
    modelOptions.push({ value: modelFilter.value, label: modelFilter.value, meta: "0" });
  }

  const showChips = Boolean(sessionFilter.value) || hasActiveFilters();

  return (
    <div class="ap-filter-wrap">
      <div class="ap-filter-bar">
        <AgentTabs
          agents={payload.availableAgents}
          value={agentFilter.value}
          onChange={(next) => {
            agentFilter.value = next;
            expandedLogUid.value = null;
            page.value = 1;
            void runQuery();
          }}
        />

        <CustomSelect
          class="ap-model-select"
          ariaLabel="Model filter"
          options={modelOptions}
          value={modelFilter.value}
          onChange={(next) => {
            modelFilter.value = next;
            expandedLogUid.value = null;
            page.value = 1;
            void runQuery();
          }}
        />
      </div>

      {showChips && (
        <div class="ap-filter-chips">
          {sessionFilter.value && (
            <button
              type="button"
              class="ap-chip-clear ap-session-chip"
              title={`Session: ${sessionFilter.value} (click to clear)`}
              onClick={() => {
                sessionFilter.value = "";
                expandedLogUid.value = null;
                page.value = 1;
                void runQuery();
              }}
            >
              <span>Session · {shortSessionId(sessionFilter.value)}</span>
              <UiIcon kind="close" size={10} />
            </button>
          )}

          {hasActiveFilters() && (
            <button
              type="button"
              class="ap-chip-clear"
              title="Reset all filters to default"
              onClick={resetFilters}
            >
              <span>Reset</span>
              <UiIcon kind="close" size={10} />
            </button>
          )}
        </div>
      )}
    </div>
  );
}
