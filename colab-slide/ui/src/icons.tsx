import type { ComponentChildren } from "preact";
export { CheckIcon, RefreshIcon } from "./kit";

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

export function FlatCheckbox({
  checked,
  onChange,
  children,
  title,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  children?: ComponentChildren;
  title?: string;
}) {
  return (
    <label class="cs-check" title={title}>
      <input
        type="checkbox"
        class="cs-check-in"
        checked={checked}
        onChange={(e) => onChange((e.target as HTMLInputElement).checked)}
      />
      <span class="cs-check-box" aria-hidden="true">
        {checked && (
          <svg width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" class="cs-check-mark">
            <path d="M3.2 8.5 6.4 11.7 12.8 4.8" />
          </svg>
        )}
      </span>
      {children != null && <span class="cs-check-lbl">{children}</span>}
    </label>
  );
}

/* Unified 16x16 icon grid (stroke-width 1.5, 3 rendered tiers: 10 / 12 / 14px) */

export function FolderIcon({ size = 14 }: { size?: number }) {
  return (
    <svg class="file-svg dir" width={size} height={size} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="M2 4.25A1.25 1.25 0 0 1 3.25 3h2.8l1.35 1.5h5.35A1.25 1.25 0 0 1 14 5.75v6A1.25 1.25 0 0 1 12.75 13h-9.5A1.25 1.25 0 0 1 2 11.75v-7.5Z"
        stroke="currentColor"
        stroke-width="1.5"
        stroke-linejoin="round"
        fill="color-mix(in srgb, currentColor 14%, transparent)"
      />
    </svg>
  );
}

export function NotebookIcon({ size = 14 }: { size?: number }) {
  return (
    <svg class="file-svg nb" width={size} height={size} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <rect
        x="2.5"
        y="2"
        width="11"
        height="12"
        rx="1.5"
        stroke="currentColor"
        stroke-width="1.5"
        fill="color-mix(in srgb, currentColor 12%, transparent)"
      />
      <path d="M5.25 5.5h5.5M5.25 8h3.75M5.25 10.5h5.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
    </svg>
  );
}

export function FileIcon({ size = 14 }: { size?: number }) {
  return (
    <svg class="file-svg file" width={size} height={size} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="M3.75 2.25h5.1L12.5 5.9v7.6a.75.75 0 0 1-.75.75h-8A.75.75 0 0 1 3 13.5V3a.75.75 0 0 1 .75-.75Z"
        stroke="currentColor"
        stroke-width="1.5"
        stroke-linejoin="round"
      />
      <path d="M8.75 2.5V6h3.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  );
}

export function SlidersIcon({ size = 14 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M2.5 4h6.5M12 4h1.5M2.5 8h2.5M8 8h5.5M2.5 12h7.5M13 12h0.5" />
      <circle cx="10.5" cy="4" r="1.4" />
      <circle cx="6.5" cy="8" r="1.4" />
      <circle cx="11.5" cy="12" r="1.4" />
    </svg>
  );
}

export function ActivityIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M1.5 8h2.4l1.55-4.3 2.35 8.6 1.65-4.3h2.3l.9-1.5.85 1.5h1" />
    </svg>
  );
}

export function PlayIcon({ size = 10 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
      <path d="M4.2 2.8a.75.75 0 0 1 1.15-.64l8.3 4.95a.75.75 0 0 1 0 1.28l-8.3 4.95A.75.75 0 0 1 4.2 12.7V2.8Z" />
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

export function PlusIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true">
      <path d="M8 3.25v9.5M3.25 8h9.5" />
    </svg>
  );
}

export function SaveIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M3.25 2.5h7.6L13.5 5.15v7.6a.75.75 0 0 1-.75.75h-9.5a.75.75 0 0 1-.75-.75v-9.5a.75.75 0 0 1 .75-.75Z" />
      <path d="M5.5 2.5v3.25h4.5V2.5M5 13.5V9.25h6v4.25" />
    </svg>
  );
}

export function ArrowUpIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M8 12.5v-9M4.25 7.25 8 3.5l3.75 3.75" />
    </svg>
  );
}

export function ArrowDownIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M8 3.5v9M4.25 8.75 8 12.5l3.75-3.75" />
    </svg>
  );
}

export function DownloadIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M8 2.75v7.5M4.75 7.25 8 10.5l3.25-3.25M2.75 11.75V13a.75.75 0 0 0 .75.75h9a.75.75 0 0 0 .75-.75v-1.25" />
    </svg>
  );
}

export function UploadIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M8 10.5v-7.5M4.75 6 8 2.75 11.25 6M2.75 11.75V13a.75.75 0 0 0 .75.75h9a.75.75 0 0 0 .75-.75v-1.25" />
    </svg>
  );
}

export function CloseIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true">
      <path d="M4.25 4.25l7.5 7.5M11.75 4.25l-7.5 7.5" />
    </svg>
  );
}

export function ChevronIcon({ size = 12, dir = "right" }: { size?: number; dir?: "right" | "down" }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
      style={{ transform: dir === "down" ? "rotate(90deg)" : "rotate(0deg)", transition: "transform var(--agy-dur-fast) var(--agy-ease-standard)" }}
      aria-hidden="true"
    >
      <path d="M6 3.75 10.5 8 6 12.25" />
    </svg>
  );
}

export function RotateIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M3 6.5A5.2 5.2 0 1 1 3.7 11" />
      <path d="M3 3.25v3.25h3.25" />
    </svg>
  );
}

export function TerminalIcon({ size = 14 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M2.75 4.5 6.25 8l-3.5 3.5M8.25 11.5h5" />
    </svg>
  );
}

export function EditIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M10.9 2.6a1.4 1.4 0 0 1 2 2L5.5 12l-3 .75.75-3 7.65-7.15Z" />
    </svg>
  );
}

export function ExternalIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M6.5 3.25H3.75a1 1 0 0 0-1 1v8a1 1 0 0 0 1 1h8a1 1 0 0 0 1-1V9.5M9.5 2.75h3.75V6.5M13.25 2.75 7.5 8.5" />
    </svg>
  );
}

export function CopyIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
      <path d="M10.5 5.5V3.75A1.25 1.25 0 0 0 9.25 2.5h-5.5A1.25 1.25 0 0 0 2.5 3.75v5.5a1.25 1.25 0 0 0 1.25 1.25H5.5" />
    </svg>
  );
}

export function TrashIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <path d="M3 4.5h10M6 4.5V3.25a.75.75 0 0 1 .75-.75h2.5a.75.75 0 0 1 .75.75V4.5M4.5 4.5l.6 8.25a1 1 0 0 0 1 .92h3.8a1 1 0 0 0 1-.92l.6-8.25" />
    </svg>
  );
}

export function GripIcon({ size = 12 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
      <circle cx="5.5" cy="3.5" r="1.2" />
      <circle cx="10.5" cy="3.5" r="1.2" />
      <circle cx="5.5" cy="8" r="1.2" />
      <circle cx="10.5" cy="8" r="1.2" />
      <circle cx="5.5" cy="12.5" r="1.2" />
      <circle cx="10.5" cy="12.5" r="1.2" />
    </svg>
  );
}
