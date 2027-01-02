import type { ChartMode } from "../state";
import type { DashboardPayload, SeriesBucket } from "../types";

export interface PlotPoint {
  x: number;
  y: number;
}

export interface MonotoneRunsResult {
  runs: string[];
  areas: string[];
  singles: PlotPoint[];
}

export function niceCeil(val: number, mode: ChartMode): number {
  if (mode === "cache") return 100;
  if (val <= 0) {
    if (mode === "cost") return 1;
    if (mode === "requests") return 10;
    return 1000;
  }
  const pow = Math.pow(10, Math.floor(Math.log10(val)));
  const frac = val / pow;
  const step =
    frac <= 1 ? 1
    : frac <= 1.5 ? 1.5
    : frac <= 2 ? 2
    : frac <= 2.5 ? 2.5
    : frac <= 3 ? 3
    : frac <= 4 ? 4
    : frac <= 5 ? 5
    : frac <= 6 ? 6
    : frac <= 8 ? 8
    : 10;
  return step * pow;
}

function buildRunPath(pts: PlotPoint[], baselineY: number): { line: string; area: string } {
  const n = pts.length;
  if (n < 2) return { line: "", area: "" };
  const dx: number[] = [];
  const dy: number[] = [];
  const m: number[] = [];
  for (let i = 0; i < n - 1; i += 1) {
    dx.push(pts[i + 1].x - pts[i].x || 1);
    dy.push(pts[i + 1].y - pts[i].y);
    m.push(dy[i] / dx[i]);
  }
  const tang: number[] = new Array(n).fill(0);
  tang[0] = m[0];
  tang[n - 1] = m[n - 2];
  for (let i = 1; i < n - 1; i += 1) {
    tang[i] = m[i - 1] * m[i] <= 0 ? 0 : (m[i - 1] + m[i]) / 2;
  }
  for (let i = 0; i < n - 1; i += 1) {
    if (m[i] === 0) {
      tang[i] = 0;
      tang[i + 1] = 0;
    } else {
      const a = tang[i] / m[i];
      const b = tang[i + 1] / m[i];
      const sum = a * a + b * b;
      if (sum > 9) {
        const t = 3 / Math.sqrt(sum);
        tang[i] = t * a * m[i];
        tang[i + 1] = t * b * m[i];
      }
    }
  }
  const clampY = (y: number) => Math.max(0, Math.min(baselineY, y));
  let line = `M${pts[0].x.toFixed(2)},${pts[0].y.toFixed(2)}`;
  for (let i = 0; i < n - 1; i += 1) {
    const hStep = dx[i] / 3;
    const c1x = pts[i].x + hStep;
    const c1y = clampY(pts[i].y + tang[i] * hStep);
    const c2x = pts[i + 1].x - hStep;
    const c2y = clampY(pts[i + 1].y - tang[i + 1] * hStep);
    line += ` C${c1x.toFixed(2)},${c1y.toFixed(2)} ${c2x.toFixed(2)},${c2y.toFixed(2)} ${pts[i + 1].x.toFixed(2)},${pts[i + 1].y.toFixed(2)}`;
  }
  const first = pts[0];
  const last = pts[n - 1];
  const area = `${line} L${last.x.toFixed(2)},${baselineY.toFixed(2)} L${first.x.toFixed(2)},${baselineY.toFixed(2)} Z`;
  return { line, area };
}

/** Splits series across null gaps so inactive cache hours leave honest breaks instead of 0% cliffs. */
export function computeMonotoneRuns(
  pts: ReadonlyArray<PlotPoint | null>,
  baselineY: number,
): MonotoneRunsResult {
  const runs: string[] = [];
  const areas: string[] = [];
  const singles: PlotPoint[] = [];
  let cur: PlotPoint[] = [];

  const flush = () => {
    if (cur.length === 1) {
      singles.push(cur[0]);
    } else if (cur.length >= 2) {
      const p = buildRunPath(cur, baselineY);
      runs.push(p.line);
      areas.push(p.area);
    }
    cur = [];
  };

  for (const pt of pts) {
    if (pt === null) flush();
    else cur.push(pt);
  }
  flush();

  return { runs, areas, singles };
}

export function valueForMode(b: SeriesBucket, mode: ChartMode): number | null {
  if (mode === "cost") return b.costMicroUsd / 1_000_000;
  if (mode === "requests") return b.reqCount;
  if (mode === "cache") {
    const totIn = b.freshIn + b.cacheHit + b.cacheWrite;
    return totIn > 0 ? (b.cacheHit / totIn) * 100 : null;
  }
  return b.freshIn + b.cacheHit + b.cacheWrite + b.outTotal;
}

export function bucketBounds(
  payload: DashboardPayload,
  b: SeriesBucket,
): { start: number; end: number } | null {
  const tzMs = payload.tzOffsetMin * 60_000;
  if (payload.bucketMode === "hourly") {
    const match = /^(\d{4})-(\d{2})-(\d{2})\s+(\d{2})$/.exec(b.bucketKey);
    if (match) {
      const s =
        Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]), Number(match[4])) - tzMs;
      return { start: s, end: s + 3_600_000 - 1 };
    }
    if (payload.endMs - payload.startMs <= 90_000_000) {
      const hour = Number.parseInt(b.bucketKey, 10);
      if (!Number.isFinite(hour)) return null;
      const s = payload.startMs + hour * 3_600_000;
      return { start: s, end: s + 3_600_000 - 1 };
    }
  }
  if (payload.bucketMode === "daily") {
    const [yy, mm, dd] = b.bucketKey.split("-").map(Number);
    if (!yy || !mm || !dd) return null;
    const s = Date.UTC(yy, mm - 1, dd) - tzMs;
    return { start: s, end: s + 86_400_000 - 1 };
  }
  return null;
}

export function fmtSharePct(share: number): string {
  if (share <= 0) return "0%";
  if (share < 0.5) return "<1%";
  return `${Math.round(share)}%`;
}
