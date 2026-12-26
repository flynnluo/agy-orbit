import { CustomSelect, SegmentedTabs, type SelectOption, type TabOption } from "../kit";
import { RANGE_LABELS, shortSessionId } from "../format";
import { AgentIcon, UiIcon } from "../icons";
import {
  agentFilter,
  expandedLogUid,
  hasActiveFilters,
  logEndMs,
  logStartMs,
  modelFilter,
  page,
  range,
  resetFilters,
  runQuery,
  selectedBucketKey,
  sessionFilter,
} from "../state";
import type { AgentSlug, DashboardPayload, TimeRangePreset } from "../types";

const RANGE_OPTIONS: ReadonlyArray<{ value: TimeRangePreset; label: string }> = [
  { value: "today", label: RANGE_LABELS.today },
  { value: "yesterday", label: RANGE_LABELS.yesterday },
  { value: "7d", label: RANGE_LABELS["7d"] },
  { value: "30d", label: RANGE_LABELS["30d"] },
  { value: "all", label: RANGE_LABELS.all },
];

export function FilterBar({ payload }: { payload: DashboardPayload }) {
  const agentOptions: Array<TabOption<AgentSlug | "all">> = [
    { value: "all", label: "All" },
    ...payload.availableAgents.map((a) => ({
      value: a.slug,
      label: (
        <span class="ap-agent-tab-icon" title={`${a.label} (${a.reqCount})`}>
          <AgentIcon slug={a.slug} size={13} />
        </span>
      ),
    })),
  ];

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

  return (
    <div class="ap-filter-bar">
      <CustomSelect
        ariaLabel="Time range"
        options={RANGE_OPTIONS}
        value={range.value}
        onChange={(next) => {
          range.value = next;
          selectedBucketKey.value = null;
          logStartMs.value = null;
          logEndMs.value = null;
          expandedLogUid.value = null;
          page.value = 1;
          void runQuery({ savePrefs: { range: next } });
        }}
      />

      <SegmentedTabs
        ariaLabel="Agent filter"
        options={agentOptions}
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
  );
}
