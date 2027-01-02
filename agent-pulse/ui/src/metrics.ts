import { pushToast } from "./kit";
import type { SubagentFilter } from "./types";

export type MetricTone = "none" | "good" | "mid" | "warn" | "bad";

export const SUB_OPTIONS: ReadonlyArray<{ value: SubagentFilter; label: string }> = [
  { value: "all", label: "All" },
  { value: "main", label: "Main" },
  { value: "subagent", label: "Sub" },
];

/**
 * Strict 4-tier Cache Hit Rate grading aligned to 00-tokens.css:
 * >=90% success, 75-89.9% neutral, 50-74.9% warning, <50% danger.
 * Small cold-start inputs (<1,000 tokens) are exempted from danger and soften to warning.
 */
export function cacheTone(hitPct: number, inTot: number): MetricTone {
  if (inTot <= 0 || !Number.isFinite(hitPct)) return "none";
  if (hitPct >= 90) return "good";
  if (hitPct >= 75) return "mid";
  if (hitPct >= 50) return "warn";
  return inTot < 1000 ? "warn" : "bad";
}

export function ttftTone(ms: number | null): MetricTone {
  if (ms === null) return "none";
  if (ms < 3_000) return "good";
  if (ms >= 10_000) return "warn";
  return "mid";
}

export function toneClass(tone: MetricTone, estimated = false): string {
  if (tone === "good") return estimated ? " ap-tone-good is-est" : " ap-tone-good";
  if (tone === "warn") return estimated ? " ap-tone-warn is-est" : " ap-tone-warn";
  if (tone === "bad") return estimated ? " ap-tone-bad is-est" : " ap-tone-bad";
  return "";
}

export function cacheBarColor(tone: MetricTone): string {
  if (tone === "good") return "var(--text-success)";
  if (tone === "warn") return "var(--text-warning)";
  if (tone === "bad") return "var(--text-danger)";
  return "color-mix(in srgb, var(--text-primary) 52%, var(--bg-primary))";
}

function fallbackCopy(text: string): boolean {
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    ta.remove();
    return ok;
  } catch {
    return false;
  }
}

export function copyTextWithToast(text: string, okMsg = "Copied", durationMs = 1400): Promise<boolean> {
  const handle = (ok: boolean) => {
    pushToast(ok ? okMsg : "Copy failed", ok ? "ok" : "err", ok ? durationMs : 2200);
    return ok;
  };
  if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
    return navigator.clipboard.writeText(text).then(
      () => handle(true),
      () => handle(fallbackCopy(text)),
    );
  }
  return Promise.resolve(handle(fallbackCopy(text)));
}
