export function Logo({ size = 18 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 64 64" fill="none" aria-hidden="true">
      <path d="M 8 32 A 12 12 0 0 1 32 32" stroke="#E37400" stroke-width="8.5" stroke-linecap="butt" />
      <path d="M 32 32 A 12 12 0 0 0 56 32" stroke="#E37400" stroke-width="8.5" stroke-linecap="butt" />
      <path d="M 8 32 A 12 12 0 0 0 32 32" stroke="#F9AB00" stroke-width="8.5" stroke-linecap="butt" />
      <path d="M 32 32 A 12 12 0 0 1 56 32" stroke="#F9AB00" stroke-width="8.5" stroke-linecap="butt" />
    </svg>
  );
}

export function GaugeBar({
  pct,
  tone,
  markPct,
  markTitle,
}: {
  pct: number;
  tone?: "ok" | "warn" | "err" | "info";
  markPct?: number;
  markTitle?: string;
}) {
  const p = Math.max(0, Math.min(100, pct));
  const lvl = tone || (p >= 88 ? "err" : p >= 72 ? "warn" : "ok");
  return (
    <div class="gauge-track">
      <div class={`gauge-fill ${lvl}`} style={{ width: `${p.toFixed(1)}%` }} />
      {typeof markPct === "number" && markPct > 0 && markPct < 100 && (
        <span class="gauge-mark" style={{ left: `${markPct.toFixed(1)}%` }} title={markTitle} />
      )}
    </div>
  );
}

export function FolderIcon({ size = 14 }: { size?: number }) {
  return (
    <svg class="file-svg dir" width={size} height={size} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="M1.75 4.25A1.25 1.25 0 0 1 3 3h3l1.35 1.5H13a1.25 1.25 0 0 1 1.25 1.25v6A1.25 1.25 0 0 1 13 13H3a1.25 1.25 0 0 1-1.25-1.25v-7.5Z"
        stroke="currentColor"
        stroke-width="1.35"
        fill="color-mix(in srgb, currentColor 16%, transparent)"
      />
    </svg>
  );
}

export function NotebookIcon({ size = 14 }: { size?: number }) {
  return (
    <svg class="file-svg nb" width={size} height={size} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <rect x="2.5" y="2" width="11" height="12" rx="1.6" stroke="currentColor" stroke-width="1.3" fill="color-mix(in srgb, currentColor 12%, transparent)" />
      <path d="M5.2 5.6h5.6M5.2 8h3.8M5.2 10.4h5.6" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" />
    </svg>
  );
}

export function FileIcon({ size = 14 }: { size?: number }) {
  return (
    <svg class="file-svg file" width={size} height={size} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path d="M4 2.25h5.2L12.5 5.6v8.15a.75.75 0 0 1-.75.75H4a.75.75 0 0 1-.75-.75V3A.75.75 0 0 1 4 2.25Z" stroke="currentColor" stroke-width="1.3" />
      <path d="M9 2.5v3.25h3.25" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  );
}

export function RefreshIcon({ size = 13, class: className }: { size?: number; class?: string }) {
  return (
    <svg class={className} width={size} height={size} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path d="M13 8a5 5 0 1 1-1.3-3.35M13 2.5v2.7h-2.7" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  );
}

export function CheckIcon({ size = 13, class: className }: { size?: number; class?: string }) {
  return (
    <svg class={className} width={size} height={size} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path d="M3.2 8.4L6.4 11.6L12.8 4.8" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  );
}
