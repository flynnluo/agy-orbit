import type { AgentSlug } from "./types";

function CheckIcon({ size = 14, class: className }: { size?: number; class?: string }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" class={className} aria-hidden="true">
      <path d="M3.2 8.4l3 3 6.6-6.8" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  );
}

function RefreshIcon({ size = 14, class: className }: { size?: number; class?: string }) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="none" class={className} aria-hidden="true">
      <path d="M13.5 8a5.5 5.5 0 1 1-1.35-3.6M13.5 2.5v3h-3" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  );
}

export function SharedSvgDefs() {
  return (
    <svg class="ap-svg-defs" aria-hidden="true">
      <defs>
        <radialGradient id="ap-agy-red" cx="0.52" cy="0.14" r="0.56">
          <stop offset="0%" stop-color="#EA4335" stop-opacity="0.95" />
          <stop offset="55%" stop-color="#EA4335" stop-opacity="0.523" />
          <stop offset="100%" stop-color="#EA4335" stop-opacity="0" />
        </radialGradient>
        <radialGradient id="ap-agy-yellow" cx="0.24" cy="0.56" r="0.46">
          <stop offset="0%" stop-color="#FBBC05" stop-opacity="0.92" />
          <stop offset="55%" stop-color="#FBBC05" stop-opacity="0.506" />
          <stop offset="100%" stop-color="#FBBC05" stop-opacity="0" />
        </radialGradient>
        <radialGradient id="ap-agy-green" cx="0.16" cy="0.86" r="0.46">
          <stop offset="0%" stop-color="#34A853" stop-opacity="0.95" />
          <stop offset="55%" stop-color="#34A853" stop-opacity="0.523" />
          <stop offset="100%" stop-color="#34A853" stop-opacity="0" />
        </radialGradient>
        <radialGradient id="ap-agy-blue" cx="0.84" cy="0.82" r="0.52">
          <stop offset="0%" stop-color="#60A5FA" stop-opacity="0.75" />
          <stop offset="55%" stop-color="#60A5FA" stop-opacity="0.413" />
          <stop offset="100%" stop-color="#60A5FA" stop-opacity="0" />
        </radialGradient>
        <linearGradient id="ap-area-g" x1="0%" y1="0%" x2="0%" y2="100%">
          <stop offset="0%" stop-color="var(--agy-accent)" stop-opacity="0.22" />
          <stop offset="100%" stop-color="var(--agy-accent)" stop-opacity="0.01" />
        </linearGradient>
      </defs>
    </svg>
  );
}

export function BrandPulseIcon({ size = 18 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 64 64" fill="none" aria-hidden="true">
      <defs>
        <linearGradient id="ap-brand-grad" x1="8" y1="32" x2="56" y2="32" gradientUnits="userSpaceOnUse">
          <stop offset="0%" stop-color="#3B82F6" />
          <stop offset="100%" stop-color="#22D3EE" />
        </linearGradient>
      </defs>
      <path
        d="M 8 33 H 18 L 24.5 18 L 33 46 L 41 25 L 46 33 H 56"
        stroke="url(#ap-brand-grad)"
        stroke-width="6.5"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </svg>
  );
}

export function AgentIcon({ slug, size = 14 }: { slug: AgentSlug; size?: number }) {
  if (slug === "pi") {
    return (
      <svg width={size} height={size} viewBox="120 120 560 560" fill="none" aria-hidden="true">
        <path fill="#F09082" d="M165.29 165.29H517.36V400H400V282.65H165.29Z" />
        <path fill="#4D9ABF" d="M165.29 282.65H282.65V400H400V517.36H282.65V634.72H165.29Z" />
        <path fill="#F1BE58" d="M517.36 400H634.72V634.72H517.36Z" />
      </svg>
    );
  }
  if (slug === "agy") {
    const d =
      "M12 2.2C14.8 7.8 18.8 15 21.1 20.5c-1.8-.9-3.6-2-5.4-2.8-1.2-.5-2.4-2.1-3.7-2.1s-2.5 1.6-3.7 2.1c-1.8.8-3.6 1.9-5.4 2.8C5.2 15 9.2 7.8 12 2.2z";
    return (
      <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path d={d} fill="#4285F4" />
        <path d={d} fill="url(#ap-agy-red)" />
        <path d={d} fill="url(#ap-agy-yellow)" />
        <path d={d} fill="url(#ap-agy-green)" />
        <path d={d} fill="url(#ap-agy-blue)" />
      </svg>
    );
  }
  if (slug === "codex") {
    return (
      <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true">
        <path
          d="M12 2.5l8 4.6v9.8l-8 4.6-8-4.6V7.1l8-4.6z"
          stroke="#a78bfa"
          stroke-width="2.1"
          stroke-linejoin="round"
        />
        <path
          d="M8.8 10l2.6 2-2.6 2M12.6 14h2.8"
          stroke="#c4b5fd"
          stroke-width="1.9"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    );
  }
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <rect x="4" y="4" width="16" height="16" rx="1.5" stroke="currentColor" stroke-width="2.6" />
      <rect x="9.2" y="9.2" width="5.6" height="5.6" fill="currentColor" opacity="0.45" />
    </svg>
  );
}

export type UiIconKind =
  | "refresh"
  | "download"
  | "check"
  | "sliders"
  | "cols"
  | "chevron"
  | "close"
  | "grip"
  | "lock"
  | "copy"
  | "filter"
  | "sortAsc"
  | "sortDesc";

export function UiIcon({
  kind,
  size = 14,
  class: className,
}: {
  kind: UiIconKind;
  size?: number;
  class?: string;
}) {
  if (kind === "refresh") return <RefreshIcon size={size} class={className} />;
  if (kind === "check") return <CheckIcon size={size} class={className} />;
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width="2"
      stroke-linecap="round"
      stroke-linejoin="round"
      class={className}
      aria-hidden="true"
    >
      {kind === "download" && (
        <>
          <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
          <polyline points="7 10 12 15 17 10" />
          <line x1="12" y1="15" x2="12" y2="3" />
        </>
      )}
      {kind === "sliders" && (
        <>
          <path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12M20 18h0" />
          <circle cx="16" cy="6" r="2" />
          <circle cx="10" cy="12" r="2" />
          <circle cx="18" cy="18" r="2" />
        </>
      )}
      {kind === "cols" && (
        <>
          <rect x="3" y="4" width="18" height="16" rx="2" />
          <path d="M9 4v16M15 4v16" />
        </>
      )}
      {kind === "chevron" && <polyline points="9 6 15 12 9 18" />}
      {kind === "close" && <path d="M18 6L6 18M6 6l12 12" />}
      {kind === "grip" && (
        <g fill="currentColor" stroke="none">
          <circle cx="9" cy="6" r="1.5" />
          <circle cx="15" cy="6" r="1.5" />
          <circle cx="9" cy="12" r="1.5" />
          <circle cx="15" cy="12" r="1.5" />
          <circle cx="9" cy="18" r="1.5" />
          <circle cx="15" cy="18" r="1.5" />
        </g>
      )}
      {kind === "lock" && (
        <>
          <rect x="5" y="11" width="14" height="10" rx="2" />
          <path d="M8 11V7a4 4 0 0 1 8 0v4" />
        </>
      )}
      {kind === "copy" && (
        <>
          <rect x="9" y="9" width="11" height="11" rx="2" />
          <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
        </>
      )}
      {kind === "filter" && <polygon points="22 3 2 3 10 12.46 10 19 14 21 14 12.46 22 3" />}
      {kind === "sortAsc" && <path d="M12 19V5M6 11l6-6 6 6" />}
      {kind === "sortDesc" && <path d="M12 5v14M6 13l6 6 6-6" />}
    </svg>
  );
}
