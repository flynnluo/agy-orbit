import type { ComponentChildren } from "preact";

export interface TopBarProps {
  title: ComponentChildren;
  titleAddon?: ComponentChildren;
  subtitle?: ComponentChildren;
  leading?: ComponentChildren;
  trailing?: ComponentChildren;
  class?: string;
}

export function TopBar({
  title,
  titleAddon,
  subtitle,
  leading,
  trailing,
  class: className,
}: TopBarProps) {
  const cls = ["orbit-topbar orbit-glass-bar", className ?? ""].filter(Boolean).join(" ");
  return (
    <header class={cls}>
      <div class="orbit-row orbit-grow" style={{ minWidth: 0 }}>
        {leading}
        <div style={{ minWidth: 0, display: "flex", alignItems: "center", gap: "5px" }}>
          <span class="orbit-topbar-title">{title}</span>
          {titleAddon}
          {subtitle && <span class="orbit-topbar-sub">{subtitle}</span>}
        </div>
      </div>
      {trailing && <div class="orbit-row">{trailing}</div>}
    </header>
  );
}
