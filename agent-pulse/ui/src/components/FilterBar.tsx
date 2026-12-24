import { CustomSelect, SegmentedTabs, type TabOption } from "../kit";
import { RANGE_LABELS } from "../format";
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
  subagentFilter,
} from "../state";
import type { AgentSlug, DashboardPayload, SubagentFilter, TimeRangePreset } from "../types";

const RANGE_OPTIONS: ReadonlyArray<{ value: TimeRangePreset; label: string }> = [
  { value: "today", label: RANGE_LABELS.today },
  { value: "yesterday", label: RANGE_LABELS.yesterday },
  { value: "7d", label: RANGE_LABELS["7d"] },
  { value: "30d", label: RANGE_LABELS["30d"] },
  { value: "all", label: RANGE_LABELS.all },
];

const SUB_OPTIONS: ReadonlyArray<TabOption<SubagentFilter>> = [
  { value: "all", label: "All" },
  { value: "main", label: "Main" },
  { value: "subagent", label: "Sub" },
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

  const modelOptions = [
    { value: "", label: "All Models" },
    ...payload.availableModels.map((m) => ({ value: m, label: m })),
  ];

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

      <SegmentedTabs
        ariaLabel="Subagent filter"
        options={SUB_OPTIONS}
        value={subagentFilter.value}
        onChange={(next) => {
          subagentFilter.value = next;
          expandedLogUid.value = null;
          page.value = 1;
          void runQuery({ savePrefs: { subagentFilter: next } });
        }}
      />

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
