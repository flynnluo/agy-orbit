import { formatRelativeAge, stripAnsi } from "./kit";
import {
  HIGH_MEM_ONLY,
  formatCandidateLabel,
  type AcceleratorCandidate,
  type CcuSample,
  type MonitorSettings,
  type OverviewPayload,
  type QueueTask,
  type SessionInfo,
} from "./types";

export type Tone = "ok" | "warn" | "err" | "info" | "muted";
export type HwFilter = "all" | "gpu" | "tpu" | "cpu";

export const ACTIVE_QUEUE_STATUSES = new Set(["queued", "running", "paused_412"]);
const WARN_HTTP_STATUSES = new Set([500, 502, 503, 504]);

export const GPU_ORDER = ["G4", "H100", "A100", "L4", "T4"];
export const TPU_ORDER = ["V6E1", "V5E1"];

export const HW_DETAILS: Record<string, { detail: string; shortSpec: string }> = {
  G4: { detail: "96 GB · RTX PRO 6000 Blackwell", shortSpec: "96 GB · RTX Pro" },
  H100: { detail: "80 GB HBM3 · Hopper", shortSpec: "80 GB · Hopper" },
  A100: { detail: "40 / 80 GB HBM · Ampere", shortSpec: "40/80 GB" },
  L4: { detail: "22.5 GB GDDR6 · Ada", shortSpec: "22.5 GB · Ada" },
  T4: { detail: "15 GB GDDR6 · Turing", shortSpec: "15 GB · Turing" },
  V6E1: { detail: "32 GB HBM · Trillium", shortSpec: "32 GB HBM" },
  V5E1: { detail: "16 GB HBM · TPU v5e", shortSpec: "16 GB HBM" },
  CPU: { detail: "No accelerator · Host VM", shortSpec: "Std / High-RAM" },
};

export interface CatalogEntry {
  kind: "gpu" | "tpu" | "cpu";
  value: string;
  label: string;
  detail: string;
  shortSpec: string;
  shape: string;
  eligible: boolean;
}

export function buildCatalogEntries(ov: OverviewPayload | null): CatalogEntry[] {
  const eligGpus = ov?.usage.eligibleGpus;
  const eligTpus = ov?.usage.eligibleTpus;
  const entries: CatalogEntry[] = [];
  const shapeLabel = (k: string) => (HIGH_MEM_ONLY.has(k.toUpperCase()) ? "Single shape" : "Std / High-RAM");

  for (const g of Array.from(new Set([...GPU_ORDER, ...(eligGpus || []).map((x) => x.toUpperCase())]))) {
    const info = HW_DETAILS[g] || { detail: "From Colab API", shortSpec: "Colab API" };
    entries.push({ kind: "gpu", value: g, label: g, detail: info.detail, shortSpec: info.shortSpec, shape: shapeLabel(g), eligible: !eligGpus || eligGpus.includes(g) });
  }
  for (const t of Array.from(new Set([...TPU_ORDER, ...(eligTpus || []).map((x) => x.toUpperCase())]))) {
    const info = HW_DETAILS[t] || { detail: "TPU · Colab API", shortSpec: "TPU" };
    entries.push({ kind: "tpu", value: t.toLowerCase(), label: t.toLowerCase(), detail: info.detail, shortSpec: info.shortSpec, shape: shapeLabel(t), eligible: !eligTpus || eligTpus.includes(t) });
  }
  entries.push({ kind: "cpu", value: "CPU", label: "CPU", detail: HW_DETAILS.CPU.detail, shortSpec: HW_DETAILS.CPU.shortSpec, shape: shapeLabel("CPU"), eligible: true });
  return entries;
}

export function candidateKey(c: AcceleratorCandidate): string {
  if (c.tpu) return `tpu:${c.tpu.toLowerCase()}`;
  if (c.gpu) return `gpu:${c.gpu.toUpperCase()}`;
  return "cpu:CPU";
}

export function candidateKind(c: AcceleratorCandidate): "gpu" | "tpu" | "cpu" {
  return c.tpu ? "tpu" : c.gpu ? "gpu" : "cpu";
}

export function displayCandidateLabel(c: AcceleratorCandidate): string {
  const raw = formatCandidateLabel(c);
  if (c.tpu) return raw.replace(/^V(\d)E(\d)/i, "v$1e$2");
  return raw;
}

export function sessionCatalogKey(s: SessionInfo): string {
  if (s.variant === "TPU") return `tpu:${s.hardwareLabel.toLowerCase()}`;
  if (s.variant === "GPU" || (s.accelerator && s.accelerator !== "NONE")) return `gpu:${s.hardwareLabel.toUpperCase()}`;
  return "cpu:CPU";
}

export function isHighMemSession(s: SessionInfo): boolean {
  return s.machineShape === "HIGH_MEM" || /high/i.test(s.shapeLabel || "");
}

export function ccuScaleMax(bal: number | null, hist: CcuSample[], warnThreshold: number): number {
  let peak = Math.max(100, warnThreshold * 2, bal ?? 0);
  for (const s of hist) {
    if (s.balance > peak) peak = s.balance;
  }
  const steps = [100, 150, 200, 300, 500, 750, 1000, 1500, 2000, 5000];
  for (const st of steps) {
    if (peak <= st) return st;
  }
  return Math.ceil(peak / 1000) * 1000;
}

export function fmtEta(hours: number | null | undefined, ok: boolean): string {
  if (!ok) return "Unavailable";
  if (hours == null || !Number.isFinite(hours)) return "No active burn";
  const target = new Date(Date.now() + hours * 3_600_000);
  const now = new Date();
  const hm = `${String(target.getHours()).padStart(2, "0")}:${String(target.getMinutes()).padStart(2, "0")}`;
  if (target.toDateString() === now.toDateString()) return `~${hm} today`;
  return `~${target.getMonth() + 1}/${target.getDate()} ${hm}`;
}

export function isCandidateIneligible(c: AcceleratorCandidate, ov: OverviewPayload | null): boolean {
  if (!ov?.usage.ok) return false;
  if (c.gpu && ov.usage.eligibleGpus?.length) return !ov.usage.eligibleGpus.includes(c.gpu.toUpperCase());
  if (c.tpu && ov.usage.eligibleTpus?.length) return !ov.usage.eligibleTpus.includes(c.tpu.toUpperCase());
  return false;
}

export function isActiveQueue(q: QueueTask): boolean {
  return ACTIVE_QUEUE_STATUSES.has(q.status);
}

export function isWarnCandidate(c: { status: string; httpStatus?: number }): boolean {
  return (
    c.status === "rate_limit_429" ||
    c.status === "limit_412" ||
    (typeof c.httpStatus === "number" && WARN_HTTP_STATUSES.has(c.httpStatus))
  );
}

export function queueCandStatusMeta(status: string, httpStatus?: number): { label: string; tone: Tone } {
  if (status === "allocated") return { label: "LIVE", tone: "ok" };
  if (status === "trying") return { label: "trying", tone: "info" };
  if (status === "limit_412") return { label: "412 limit", tone: "warn" };
  if (status === "rate_limit_429") return { label: "429 wait", tone: "warn" };
  if (status === "transient_failed") {
    return typeof httpStatus === "number" && WARN_HTTP_STATUSES.has(httpStatus)
      ? { label: `HTTP ${httpStatus}`, tone: "warn" }
      : { label: "retry", tone: "muted" };
  }
  if (status === "skipped_400") return { label: "400 skip", tone: "muted" };
  if (status === "skipped_ineligible") return { label: "ineligible", tone: "muted" };
  if (status === "invalid") return { label: "invalid", tone: "err" };
  if (status === "cancelled") return { label: "cancelled", tone: "muted" };
  return { label: "pending", tone: "muted" };
}

export function fmtAttemptShort(
  status: string,
  httpStatus?: number,
  durationMs?: number,
): { label: string; tone: Tone } {
  let base: string;
  let tone: Tone = "muted";
  if (status === "allocated") {
    base = "ok";
    tone = "ok";
  } else if (status === "skipped_400") {
    base = "400";
  } else if (status === "skipped_ineligible") {
    base = "N/A";
  } else if (status === "limit_412") {
    base = "412";
    tone = "warn";
  } else if (status === "rate_limit_429") {
    base = "429";
    tone = "warn";
  } else if (status === "transient_failed") {
    if (typeof httpStatus === "number" && WARN_HTTP_STATUSES.has(httpStatus)) {
      base = String(httpStatus);
      tone = "warn";
    } else {
      base = "retry";
    }
  } else if (status === "invalid") {
    base = "invalid";
    tone = "err";
  } else if (status === "cancelled") {
    base = "cancel";
  } else {
    base = status;
  }
  if (typeof durationMs === "number" && durationMs > 0) {
    const dur = durationMs < 10_000 ? `${(durationMs / 1000).toFixed(1)}s` : `${Math.round(durationMs / 1000)}s`;
    return { label: `${base} · ${dur}`, tone };
  }
  return { label: base, tone };
}

export function fmtRelativeAge(ts?: number, now = Date.now()): string {
  return formatRelativeAge(ts, { now, compactHours: false });
}

export function formatStreamText(s: string): string {
  return stripAnsi(s).replace(/\r$/gm, "");
}

export function fmtSize(bytes?: number): string {
  if (typeof bytes !== "number" || !Number.isFinite(bytes)) return "—";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 ** 3) return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  return `${(bytes / 1024 ** 3).toFixed(2)} GB`;
}

export function fmtDuration(sec?: number | null): string {
  if (typeof sec !== "number" || !Number.isFinite(sec)) return "—";
  const s = Math.max(0, Math.round(sec));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  if (h > 0) return `${h}h ${m}m`;
  if (m > 0) return `${m}m`;
  return `${s}s`;
}

export function fmtDurationMs(ms?: number | null): string {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) return "";
  if (ms < 1000) return `${Math.round(ms)}ms`;
  if (ms < 10_000) return `${(ms / 1000).toFixed(1)}s`;
  return fmtDuration(ms / 1000);
}

export function fmtClockTime(ts?: number | null): string {
  if (typeof ts !== "number" || !Number.isFinite(ts) || ts <= 0) return "";
  const d = new Date(ts);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}:${String(d.getSeconds()).padStart(2, "0")}`;
}

export function copyText(text: string): Promise<boolean> {
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    return navigator.clipboard.writeText(text).then(() => true, () => false);
  }
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    ta.remove();
    return Promise.resolve(ok);
  } catch {
    return Promise.resolve(false);
  }
}

export function fmtExactUptime(baseSec?: number | null, sampledAt?: number, now = Date.now()): string {
  if (typeof baseSec !== "number" || !Number.isFinite(baseSec)) return "—";
  const elapsed = sampledAt ? Math.max(0, Math.floor((now - sampledAt) / 1000)) : 0;
  const total = Math.max(0, Math.floor(baseSec) + elapsed);
  const days = Math.floor(total / 86400);
  const h = Math.floor((total % 86400) / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const hms = `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  return days > 0 ? `${days}d ${hms}` : hms;
}

export function fmtCountdown(ts?: number, now = Date.now()): string {
  if (!ts) return "";
  const diff = Math.max(0, Math.round((ts - now) / 1000));
  if (diff >= 3600) return `${Math.floor(diff / 3600)}h${Math.floor((diff % 3600) / 60)}m`;
  if (diff >= 60) return `${Math.floor(diff / 60)}m${diff % 60}s`;
  return `${diff}s`;
}

export function clampPct(used: number, total: number): number {
  if (!total || total <= 0) return 0;
  return Math.max(0, Math.min(100, (used / total) * 100));
}

export function pctTone(pct: number): "ok" | "warn" | "err" {
  if (pct >= 88) return "err";
  if (pct >= 72) return "warn";
  return "ok";
}

export function balanceLevel(bal: number | null, st: MonitorSettings): { tone: Tone; tag: string } {
  if (bal === null) return { tone: "muted", tag: "N/A" };
  if (st.lowCcuAutoStopEnabled && bal <= st.lowCcuAutoStopThreshold) return { tone: "err", tag: "STOP" };
  if (bal < st.lowCcuWarnThreshold) return { tone: "warn", tag: "LOW" };
  return { tone: "ok", tag: "OK" };
}

export function runwayLevel(hours: number | null | undefined, ok: boolean): { tone: Tone; tag: string } {
  if (!ok) return { tone: "muted", tag: "N/A" };
  if (hours == null) return { tone: "ok", tag: "IDLE" };
  if (hours < 2) return { tone: "err", tag: "LOW" };
  if (hours < 6) return { tone: "warn", tag: "WATCH" };
  return { tone: "ok", tag: "OK" };
}

export function parentPath(p: string): string {
  const parts = p.split("/").filter(Boolean);
  if (parts.length <= 1) return "content";
  parts.pop();
  return parts.join("/");
}

export function ccuChartBounds(hist: CcuSample[]): {
  minTs: number;
  maxTs: number;
  minBal: number;
  maxBal: number;
  maxRate: number;
} {
  let minTs = Infinity;
  let maxTs = -Infinity;
  let minBal = Infinity;
  let maxBal = -Infinity;
  let maxRate = 0.5;
  for (const s of hist) {
    if (s.timestamp < minTs) minTs = s.timestamp;
    if (s.timestamp > maxTs) maxTs = s.timestamp;
    if (s.balance < minBal) minBal = s.balance;
    if (s.balance > maxBal) maxBal = s.balance;
    if (s.rateHourly > maxRate) maxRate = s.rateHourly;
  }
  if (!Number.isFinite(minTs)) {
    const n = Date.now();
    return { minTs: n - 60_000, maxTs: n, minBal: 0, maxBal: 10, maxRate: 1 };
  }
  const padBal = Math.max(0.5, (maxBal - minBal) * 0.14);
  return {
    minTs,
    maxTs: maxTs > minTs ? maxTs : minTs + 60_000,
    minBal: Math.max(0, minBal - padBal),
    maxBal: maxBal + padBal,
    maxRate: maxRate * 1.15,
  };
}
