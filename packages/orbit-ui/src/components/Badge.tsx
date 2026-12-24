import type { ComponentChildren } from "preact";

export type BadgeTone = "neutral" | "accent" | "ok" | "warn" | "err";

export interface BadgeProps {
  tone?: BadgeTone;
  live?: boolean;
  title?: string;
  class?: string;
  children?: ComponentChildren;
}

export function LivePulse({ live = true, class: className }: { live?: boolean; class?: string }) {
  const cls = ["orbit-pulse-dot", live ? "orbit-pulse-dot--live" : "", className ?? ""]
    .filter(Boolean)
    .join(" ");
  return <span class={cls} aria-hidden="true" />;
}

export function Badge({ tone = "neutral", live = false, title, class: className, children }: BadgeProps) {
  const classes = [
    "orbit-badge",
    tone !== "neutral" ? `orbit-badge--${tone}` : "",
    className ?? "",
  ]
    .filter(Boolean)
    .join(" ");
  return (
    <span class={classes} title={title}>
      {live && <LivePulse live />}
      {children}
    </span>
  );
}
