export interface IconProps {
  size?: number;
  class?: string;
}

export function RefreshIcon({ size = 13, class: className }: IconProps) {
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
      class={className}
      aria-hidden="true"
    >
      <path d="M13 8a5 5 0 1 1-1.46-3.54L13 5.9" />
      <path d="M13 3.2v2.7h-2.7" />
    </svg>
  );
}

export function CheckIcon({ size = 13, class: className }: IconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      stroke-width="1.75"
      stroke-linecap="round"
      stroke-linejoin="round"
      class={className}
      aria-hidden="true"
    >
      <path d="M3.3 8.4 6.5 11.6 12.7 4.9" />
    </svg>
  );
}
