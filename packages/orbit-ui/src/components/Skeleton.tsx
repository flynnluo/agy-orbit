export interface SkeletonProps {
  width?: string;
  height?: string;
  radius?: string;
  class?: string;
}

export function Skeleton({ width = "100%", height = "12px", radius, class: className }: SkeletonProps) {
  const cls = ["orbit-skeleton", className ?? ""].filter(Boolean).join(" ");
  return (
    <div
      class={cls}
      aria-hidden="true"
      style={{
        width,
        height,
        borderRadius: radius,
      }}
    />
  );
}
