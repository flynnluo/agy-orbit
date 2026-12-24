/**
 * Shared formatting, HTML escaping, URL sanitization, ANSI stripping, and clipboard helpers.
 */

export function escapeHtml(raw: unknown): string {
  return String(raw ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export function sanitizeLinkUrl(rawUrl: string, allowHash = false): string | null {
  const unescaped = rawUrl.replace(/&amp;/g, "&").trim();
  const re = allowHash ? /^(https?:\/\/|mailto:|#)/i : /^(https?:\/\/|mailto:)/i;
  return re.test(unescaped) ? unescaped : null;
}

export function stripAnsi(s: string): string {
  return s.replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, "");
}

export function formatDurationMs(ms: number | null | undefined, empty = "—"): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms)) return empty;
  return ms >= 1000 ? `${(ms / 1000).toFixed(1)}s` : `${Math.round(ms)}ms`;
}

export function formatClockTime(tsMs: number): string {
  const d = new Date(tsMs);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}:${String(d.getSeconds()).padStart(2, "0")}`;
}

export function formatRelativeAge(
  tsMs: number | null | undefined,
  opts?: { now?: number; prefix?: string; empty?: string; justNowSec?: number; compactHours?: boolean },
): string {
  if (!tsMs) return opts?.empty ?? "—";
  const now = opts?.now ?? Date.now();
  const sec = Math.max(0, Math.floor((now - tsMs) / 1000));
  const prefix = opts?.prefix ?? "";
  if (sec < (opts?.justNowSec ?? 5)) return prefix ? `${prefix}just now` : "just now";
  if (sec < 60) return `${prefix}${sec}s ago`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${prefix}${min}m ago`;
  const hrs = Math.floor(min / 60);
  if (opts?.compactHours === false) return `${prefix}${hrs}h ${min % 60}m ago`;
  return `${prefix}${hrs}h ago`;
}

export async function copyTextToClipboard(text: string): Promise<boolean> {
  if (!text) return false;
  if (navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fall through to execCommand fallback.
    }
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
    return ok;
  } catch {
    return false;
  }
}
