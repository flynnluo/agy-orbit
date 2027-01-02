import { TrendChart } from "../charts/TrendChart";
import { wideSplit } from "../state";
import type { DashboardPayload } from "../types";
import { BreakdownCard } from "./BreakdownCard";

export function OverviewCard({ payload }: { payload: DashboardPayload }) {
  const isWide = wideSplit.value;
  return (
    <div class={`ap-overview-grid${isWide ? " is-wide" : ""}`}>
      <TrendChart payload={payload} />
      {isWide && <BreakdownCard payload={payload} />}
    </div>
  );
}
