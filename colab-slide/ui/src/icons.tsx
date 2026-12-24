export { CheckIcon, RefreshIcon } from "./kit";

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

export function GearIcon({ size = 13 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <circle cx="12" cy="12" r="3.2" />
      <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.77 1.02 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z" />
    </svg>
  );
}

export function ActivityIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M1.25 8h2.5l1.55-4.5 2.4 9 1.65-4.5h2.4l.9-1.5.85 1.5h1.25" />
    </svg>
  );
}

export function PlayIcon({ size = 11 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
      <path d="M4.2 2.9a.75.75 0 0 1 1.13-.65l8.2 4.85a.75.75 0 0 1 0 1.3l-8.2 4.85A.75.75 0 0 1 4.2 12.6V2.9Z" />
    </svg>
  );
}

export function PlusIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" aria-hidden="true">
      <path d="M8 3.2v9.6M3.2 8h9.6" />
    </svg>
  );
}

export function SaveIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M3 2.5h7.8L13.5 5.2V13a.75.75 0 0 1-.75.75h-9.5A.75.75 0 0 1 2.5 13V3.25A.75.75 0 0 1 3.25 2.5Z" />
      <path d="M5.5 2.5v3.25h4.5V2.5M5 13.75V9.5h6v4.25" />
    </svg>
  );
}

export function ArrowUpIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M8 12.5V3.5M4.2 7.2 8 3.4l3.8 3.8" />
    </svg>
  );
}

export function ArrowDownIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M8 3.5v9M4.2 8.8 8 12.6l3.8-3.8" />
    </svg>
  );
}

export function CloseIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.55" stroke-linecap="round" aria-hidden="true">
      <path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6" />
    </svg>
  );
}

export function ChevronIcon({ size = 11, dir = "right" }: { size?: number; dir?: "right" | "down" }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      stroke-width="1.65"
      stroke-linecap="round"
      stroke-linejoin="round"
      style={{ transform: dir === "down" ? "rotate(90deg)" : "rotate(0deg)", transition: "transform var(--agy-dur-fast) var(--agy-ease-standard)" }}
      aria-hidden="true"
    >
      <path d="M6 3.8 10.5 8 6 12.2" />
    </svg>
  );
}

export function RotateIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M3 6.5A5.2 5.2 0 1 1 3.7 11" />
      <path d="M3 3.2v3.3h3.3" />
    </svg>
  );
}

export function StopSquareIcon({ size = 10 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
      <rect x="3" y="3" width="10" height="10" rx="2.2" />
    </svg>
  );
}

export function TerminalIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M2.8 4.5 6.4 8l-3.6 3.5M8.2 11.5h5" />
    </svg>
  );
}

export function EditIcon({ size = 11 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M10.9 2.6a1.4 1.4 0 0 1 2 2L5.5 12l-3 .75.75-3 7.65-7.15Z" />
    </svg>
  );
}

export function ExternalIcon({ size = 11 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 14 14" fill="none" aria-hidden="true">
      <path d="M5.5 3H3a1 1 0 0 0-1 1v7a1 1 0 0 0 1 1h7a1 1 0 0 0 1-1V8.5M8 2h4v4M12 2L6.5 7.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" />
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
