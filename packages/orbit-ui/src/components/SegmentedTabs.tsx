import type { ComponentChildren } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";

export interface TabOption<T extends string = string> {
  value: T;
  label: ComponentChildren;
  disabled?: boolean;
  title?: string;
}

export interface SegmentedTabsProps<T extends string = string> {
  options: ReadonlyArray<TabOption<T>>;
  value: T;
  onChange: (value: T) => void;
  ariaLabel?: string;
  class?: string;
}

export function SegmentedTabs<T extends string = string>({
  options,
  value,
  onChange,
  ariaLabel = "Sections",
  class: className,
}: SegmentedTabsProps<T>) {
  const containerRef = useRef<HTMLDivElement>(null);
  const btnRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const hasMeasuredRef = useRef(false);
  const [animated, setAnimated] = useState(false);
  const [thumb, setThumb] = useState<{ x: number; w: number; ready: boolean }>({
    x: 0,
    w: 0,
    ready: false,
  });

  const measure = () => {
    const activeIdx = options.findIndex((o) => o.value === value);
    const activeEl = activeIdx >= 0 ? btnRefs.current[activeIdx] : null;
    if (!activeEl) {
      setThumb((prev) => ({ ...prev, ready: false }));
      return;
    }
    setThumb({
      x: activeEl.offsetLeft,
      w: activeEl.offsetWidth,
      ready: true,
    });
    if (!hasMeasuredRef.current) {
      hasMeasuredRef.current = true;
      window.requestAnimationFrame(() => setAnimated(true));
    }
  };

  useLayoutEffect(() => {
    measure();
  }, [value, options.length]);

  useEffect(() => {
    const el = containerRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [value, options.length]);

  const cls = ["orbit-tabs", className ?? ""].filter(Boolean).join(" ");

  return (
    <div ref={containerRef} class={cls} role="tablist" aria-label={ariaLabel}>
      <span
        class="orbit-tabs-thumb"
        aria-hidden="true"
        style={{
          width: `${thumb.w}px`,
          transform: `translateX(${thumb.x}px)`,
          opacity: thumb.ready ? 1 : 0,
          transition: animated ? undefined : "none",
        }}
      />
      {options.map((opt, idx) => {
        const selected = opt.value === value;
        return (
          <button
            key={opt.value}
            ref={(node) => {
              btnRefs.current[idx] = node;
            }}
            type="button"
            role="tab"
            aria-selected={selected}
            disabled={opt.disabled}
            title={opt.title}
            class="orbit-tab"
            onClick={() => {
              if (!opt.disabled) onChange(opt.value);
            }}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}
