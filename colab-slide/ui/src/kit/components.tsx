import { signal } from "@preact/signals";
import { render, type ComponentChildren, type JSX } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { motionMs } from "./motion";

export type LedTone =
  | "streaming"
  | "tooling"
  | "thinking"
  | "idle"
  | "aborted"
  | "error"
  | "hibernated";

export function StatusLed({
  tone,
  size = "sm",
  title,
  class: className,
}: {
  tone: LedTone;
  size?: "sm" | "md";
  title?: string;
  class?: string;
}) {
  return (
    <span
      class={["cs-led", `cs-led-${size}`, `is-${tone}`, className ?? ""].filter(Boolean).join(" ")}
      title={title}
      aria-hidden="true"
    />
  );
}

export function Collapse({
  open,
  unmountOnClose = false,
  class: className,
  children,
}: {
  open: boolean;
  unmountOnClose?: boolean;
  class?: string;
  children?: ComponentChildren;
}) {
  const innerRef = useRef<HTMLDivElement>(null);
  const [rendered, setRendered] = useState(open);

  useEffect(() => {
    if (open) {
      setRendered(true);
      return;
    }
    if (!unmountOnClose) return;
    const wait = motionMs("--dur-close", 115);
    const t = window.setTimeout(() => setRendered(false), wait === 0 ? 0 : wait + 40);
    return () => window.clearTimeout(t);
  }, [open, unmountOnClose]);

  useEffect(() => {
    const el = innerRef.current as (HTMLDivElement & { inert?: boolean }) | null;
    if (el) el.inert = !open;
  }, [open]);

  return (
    <div
      class={["cs-collapse", open ? "is-open" : "", className ?? ""].filter(Boolean).join(" ")}
      aria-hidden={!open || undefined}
      onTransitionEnd={(e) => {
        if (unmountOnClose && !open && e.target === e.currentTarget && e.propertyName === "grid-template-rows") {
          setRendered(false);
        }
      }}
    >
      <div ref={innerRef} class="cs-collapse-inner">
        {!unmountOnClose || rendered ? children : null}
      </div>
    </div>
  );
}

export function InlineConfirm({
  label = "Confirm",
  disabled = false,
  onConfirm,
  onCancel,
  cancelLabel = "Cancel",
}: {
  label?: string;
  disabled?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
  cancelLabel?: string;
}) {
  return (
    <span class="cs-del-confirm">
      <button
        type="button"
        class="cs-del-cancel"
        disabled={disabled}
        onClick={(e) => {
          e.stopPropagation();
          onCancel();
        }}
        title={cancelLabel}
        aria-label={cancelLabel}
      >
        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" aria-hidden="true">
          <path d="M18 6L6 18M6 6l12 12" />
        </svg>
      </button>
      <button
        type="button"
        class="cs-del-pill"
        disabled={disabled}
        onClick={(e) => {
          e.stopPropagation();
          onConfirm();
        }}
      >
        {label}
      </button>
    </span>
  );
}

export interface ButtonProps extends Omit<JSX.HTMLAttributes<HTMLButtonElement>, "size"> {
  variant?: "ghost" | "subtle" | "primary" | "danger";
  size?: "xs" | "sm" | "md";
  tone?: "danger" | "warn";
  active?: boolean;
  iconOnly?: boolean;
  disabled?: boolean;
  type?: "button" | "submit" | "reset";
  children?: ComponentChildren;
}

export function Button({
  variant = "subtle",
  size = "md",
  tone,
  active = false,
  iconOnly = false,
  class: className,
  type = "button",
  children,
  ...rest
}: ButtonProps) {
  const cls = [
    "cs-btn",
    `cs-btn--${variant}`,
    size === "sm" ? "cs-btn--sm" : size === "xs" ? "cs-btn--xs" : "",
    tone ? `is-${tone}` : "",
    active ? "is-active" : "",
    iconOnly ? "cs-btn--icon" : "",
    className ?? "",
  ]
    .filter(Boolean)
    .join(" ");
  return (
    <button type={type} class={cls} {...rest}>
      {children}
    </button>
  );
}

export function Skeleton({
  width = "100%",
  height = "12px",
  radius,
  class: className,
}: {
  width?: string;
  height?: string;
  radius?: string;
  class?: string;
}) {
  return (
    <div
      class={["cs-skeleton", className ?? ""].filter(Boolean).join(" ")}
      aria-hidden="true"
      style={{ width, height, borderRadius: radius }}
    />
  );
}

export function Popover({
  open,
  onOpenChange,
  trigger,
  align = "start",
  class: className,
  children,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  trigger: ComponentChildren;
  align?: "start" | "end";
  class?: string;
  children: ComponentChildren;
}) {
  const anchorRef = useRef<HTMLDivElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const hostRef = useRef<HTMLDivElement | null>(null);
  const posRef = useRef<{ top: number; left: number; origin: string } | null>(null);
  const [rendered, setRendered] = useState(open);
  const [closing, setClosing] = useState(false);

  useEffect(() => {
    if (open) {
      posRef.current = null;
      setRendered(true);
      setClosing(false);
      return;
    }
    if (!rendered) return;
    setClosing(true);
    const t = window.setTimeout(() => {
      setRendered(false);
      setClosing(false);
      posRef.current = null;
    }, motionMs("--dur-close", 115));
    return () => window.clearTimeout(t);
  }, [open, rendered]);

  const applyPos = (p: HTMLDivElement, pos: { top: number; left: number; origin: string }) => {
    p.style.top = `${pos.top}px`;
    p.style.left = `${pos.left}px`;
    p.style.transformOrigin = pos.origin;
  };

  const place = () => {
    const a = anchorRef.current;
    const p = panelRef.current;
    if (!a || !p) return;
    const ar = a.getBoundingClientRect();
    const pw = p.offsetWidth;
    const ph = p.offsetHeight;
    const pad = 8;
    const flip =
      window.innerHeight - ar.bottom - pad < ph + 6 &&
      ar.top - pad > window.innerHeight - ar.bottom - pad;
    const top = Math.round(
      flip
        ? Math.max(pad, ar.top - ph - 6)
        : Math.min(ar.bottom + 6, Math.max(pad, window.innerHeight - ph - pad)),
    );
    const left = Math.round(
      Math.max(
        pad,
        Math.min(
          align === "end" ? ar.right - pw : ar.left,
          Math.max(pad, window.innerWidth - pw - pad),
        ),
      ),
    );
    const pos = {
      top,
      left,
      origin: `${flip ? "bottom" : "top"} ${align === "end" ? "right" : "left"}`,
    };
    posRef.current = pos;
    applyPos(p, pos);
  };

  useLayoutEffect(() => {
    if (!rendered) {
      if (hostRef.current) {
        render(null, hostRef.current);
        hostRef.current.remove();
        hostRef.current = null;
      }
      return;
    }
    let host = hostRef.current;
    if (!host) {
      host = document.createElement("div");
      document.body.appendChild(host);
      hostRef.current = host;
    }
    const known = posRef.current;
    render(
      <div
        ref={panelRef}
        class={["cs-popover", closing ? "cs-popover--closing" : "", className ?? ""]
          .filter(Boolean)
          .join(" ")}
        role="dialog"
        style={
          known
            ? {
                top: `${known.top}px`,
                left: `${known.left}px`,
                transformOrigin: known.origin,
                visibility: "visible",
              }
            : { visibility: "hidden" }
        }
      >
        {children}
      </div>,
      host,
    );
    if (!closing && !known) {
      place();
    } else if (panelRef.current && posRef.current) {
      applyPos(panelRef.current, posRef.current);
    }
    if (panelRef.current) panelRef.current.style.visibility = "visible";
  });

  useEffect(() => {
    if (!open || !panelRef.current || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => place());
    ro.observe(panelRef.current);
    return () => ro.disconnect();
  }, [open, rendered, align]);

  useEffect(
    () => () => {
      if (hostRef.current) {
        render(null, hostRef.current);
        hostRef.current.remove();
        hostRef.current = null;
      }
    },
    [],
  );

  useEffect(() => {
    if (!open) return;
    const onDown = (ev: MouseEvent) => {
      const t = ev.target as Node;
      if (anchorRef.current?.contains(t) || panelRef.current?.contains(t)) return;
      onOpenChange(false);
    };
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") onOpenChange(false);
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [open, onOpenChange, align]);

  return (
    <div ref={anchorRef} class="cs-popover-anchor">
      {trigger}
    </div>
  );
}

export interface SelectOption<T extends string = string> {
  value: T;
  label: string;
}

export function CustomSelect<T extends string = string>({
  options,
  value,
  onChange,
  ariaLabel = "Select option",
  align = "start",
}: {
  options: ReadonlyArray<SelectOption<T>>;
  value: T;
  onChange: (v: T) => void;
  ariaLabel?: string;
  align?: "start" | "end";
}) {
  const [open, setOpen] = useState(false);
  const current = options.find((o) => o.value === value);
  return (
    <Popover
      open={open}
      onOpenChange={setOpen}
      align={align}
      class="cs-select-menu"
      trigger={
        <button
          type="button"
          class="cs-select-trigger"
          aria-label={ariaLabel}
          aria-haspopup="listbox"
          aria-expanded={open}
          onClick={() => setOpen((v) => !v)}
        >
          <span>{current?.label ?? value}</span>
          <svg
            width="13"
            height="13"
            viewBox="0 0 24 24"
            fill="none"
            style={{
              opacity: 0.65,
              flexShrink: 0,
              transform: open ? "rotate(180deg)" : "rotate(0deg)",
              transition: "transform var(--dur-fast) var(--ease-spring)",
            }}
            aria-hidden="true"
          >
            <path
              d="M6 9l6 6 6-6"
              stroke="currentColor"
              stroke-width="1.75"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
        </button>
      }
    >
      <div role="listbox" aria-label={ariaLabel} style={{ display: "flex", flexDirection: "column", gap: "2px" }}>
        {options.map((opt) => {
          const sel = opt.value === value;
          return (
            <button
              key={opt.value}
              type="button"
              role="option"
              aria-selected={sel}
              class="cs-select-option"
              onClick={() => {
                onChange(opt.value);
                setOpen(false);
              }}
            >
              <span>{opt.label}</span>
              {sel && (
                <svg width="13" height="13" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                  <path
                    d="M4 12.5 9.5 18 20 6.5"
                    stroke="currentColor"
                    stroke-width="1.75"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </svg>
              )}
            </button>
          );
        })}
      </div>
    </Popover>
  );
}

export interface TabOption<T extends string = string> {
  value: T;
  label: ComponentChildren;
  disabled?: boolean;
  title?: string;
}

export function SegmentedTabs<T extends string = string>({
  options,
  value,
  onChange,
  ariaLabel = "Sections",
  class: className,
}: {
  options: ReadonlyArray<TabOption<T>>;
  value: T;
  onChange: (v: T) => void;
  ariaLabel?: string;
  class?: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const btns = useRef<Array<HTMLButtonElement | null>>([]);
  const measured = useRef(false);
  const [anim, setAnim] = useState(false);
  const [thumb, setThumb] = useState({ x: 0, w: 0, ready: false });

  const measure = () => {
    const idx = options.findIndex((o) => o.value === value);
    const el = idx >= 0 ? btns.current[idx] : null;
    if (!el) return setThumb((p) => ({ ...p, ready: false }));
    setThumb({ x: el.offsetLeft, w: el.offsetWidth, ready: true });
    if (!measured.current) {
      measured.current = true;
      window.requestAnimationFrame(() => setAnim(true));
    }
  };

  useLayoutEffect(measure, [value, options.length]);
  useEffect(() => {
    const el = ref.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [value, options.length]);

  return (
    <div ref={ref} class={["cs-tabs", className ?? ""].filter(Boolean).join(" ")} role="tablist" aria-label={ariaLabel}>
      <span
        class="cs-tabs-thumb"
        aria-hidden="true"
        style={{
          width: `${thumb.w}px`,
          transform: `translateX(${thumb.x}px)`,
          opacity: thumb.ready ? 1 : 0,
          transition: anim ? undefined : "none",
        }}
      />
      {options.map((opt, idx) => (
        <button
          key={opt.value}
          ref={(n) => {
            btns.current[idx] = n;
          }}
          type="button"
          role="tab"
          aria-selected={opt.value === value}
          disabled={opt.disabled}
          title={opt.title}
          class="cs-tab"
          onClick={() => {
            if (!opt.disabled) onChange(opt.value);
          }}
        >
          {opt.label}
        </button>
      ))}
    </div>
  );
}

export type ToastTone = "info" | "ok" | "warn" | "err";
const toasts = signal<Array<{ id: number; message: string; tone: ToastTone; closing?: boolean }>>([]);
let nextToast = 1;

export function pushToast(message: string, tone: ToastTone = "info", durationMs = 2600): void {
  const id = nextToast++;
  toasts.value = [{ id, message, tone }];
  if (durationMs > 0) window.setTimeout(() => dismissToast(id), durationMs);
}

function dismissToast(id: number): void {
  const cur = toasts.value;
  if (!cur.some((t) => t.id === id && !t.closing)) return;
  toasts.value = cur.map((t) => (t.id === id ? { ...t, closing: true } : t));
  const wait = motionMs("--dur-close", 115);
  window.setTimeout(() => {
    toasts.value = toasts.value.filter((t) => t.id !== id);
  }, wait === 0 ? 0 : wait + 25);
}

export function ToastStack() {
  const items = toasts.value;
  if (items.length === 0) return null;
  const item = items[items.length - 1];
  return (
    <div
      key={item.id}
      class={`cs-toast cs-toast--${item.tone}${item.closing ? " cs-toast--closing" : ""}`}
      role="status"
      aria-live="polite"
      onClick={() => dismissToast(item.id)}
    >
      <span class="cs-toast-dot" aria-hidden="true" />
      <span class="cs-toast-text">{item.message}</span>
    </div>
  );
}

export function RefreshIcon({ size = 15, class: className }: { size?: number; class?: string }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" class={className} aria-hidden="true">
      <path d="M21 12a9 9 0 1 1-2.64-6.36" />
      <polyline points="21 3 21 9 15 9" />
    </svg>
  );
}

export function CheckIcon({ size = 15, class: className }: { size?: number; class?: string }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" class={className} aria-hidden="true">
      <polyline points="4 12.5 9.5 18 20 6.5" />
    </svg>
  );
}
