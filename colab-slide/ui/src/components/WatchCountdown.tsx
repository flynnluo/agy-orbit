import { fmtCountdown } from "../format";
import { nowTickSig } from "../state";

/** Isolated 1 Hz subscriber so the parent panel does not re-render every second during a Web watch. */
export function WatchCountdown({ expiresAt }: { expiresAt: number }) {
  return <> · {fmtCountdown(expiresAt, nowTickSig.value)}</>;
}
