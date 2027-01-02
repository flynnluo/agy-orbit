import { signal } from "@preact/signals";
import { render, type ComponentChildren, type JSX } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";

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
      class={["ap-led", `ap-led-${size}`, `is-${tone}`, className ?? ""].filter(Boolean).join(" ")}
      title={title}
      aria-hidden="true"
    />
  );
}

export function Collapse({
  open,
  class: className,
  children,
}: {
  open: boolean;
  class?: string;
  children?: ComponentChildren;
}) {
  return (
    <div class={["ap-collapse", open ? "is-open" : "", className ?? ""].filter(Boolean).join(" ")}>
      <div class="ap-collapse-inner">{children}</div>
    </div>
  );
}

export interface ButtonProps extends Omit<JSX.HTMLAttributes<HTMLButtonElement>, "size"> {
  variant?: "ghost" | "subtle" | "primary";
  size?: "sm" | "md";
  iconOnly?: boolean;
  disabled?: boolean;
  type?: "button" | "submit" | "reset";
  children?: ComponentChildren;
}

export function Button({
  variant = "subtle",
  size = "md",
  iconOnly = false,
  class: className,
  type = "button",
  children,
  ...rest
}: ButtonProps) {
  const cls = [
    "ap-btn",
    `ap-btn--${variant}`,
    size === "sm" ? "ap-btn--sm" : "",
    iconOnly ? "ap-btn--icon" : "",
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
      class={["ap-skeleton", className ?? ""].filter(Boolean).join(" ")}
      aria-hidden="true"
      style={{ width, height, borderRadius: radius }}
    />
  );
}

const POP_EXIT_MS = 115;
export function Popover({
  open,
  onOpenChange,
  trigger,
  align = "start",
  class: className,
  anchorClass,
  children,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  trigger: ComponentChildren;
  align?: "start" | "end";
  class?: string;
  anchorClass?: string;
  children: ComponentChildren;
}) {
  const anchorRef = useRef<HTMLDivElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const hostRef = useRef<HTMLDivElement | null>(null);
  const posRef = useRef<{ top: number; left: number; origin: string; maxH: number } | null>(null);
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
    }, POP_EXIT_MS);
    return () => window.clearTimeout(t);
  }, [open, rendered]);

  const applyPos = (
    p: HTMLDivElement,
    pos: { top: number; left: number; origin: string; maxH: number },
  ) => {
    p.style.top = `${pos.top}px`;
    p.style.left = `${pos.left}px`;
    p.style.maxHeight = `${pos.maxH}px`;
    p.style.transformOrigin = pos.origin;
  };

  const place = () => {
    const a = anchorRef.current;
    const p = panelRef.current;
    if (!a || !p) return;
    const ar = a.getBoundingClientRect();
    const pw = p.offsetWidth;
    const pad = 8;
    const belowAvail = Math.max(0, window.innerHeight - ar.bottom - pad - 6);
    const aboveAvail = Math.max(0, ar.top - pad - 6);
    const prevMaxH = p.style.maxHeight;
    p.style.maxHeight = `${window.innerHeight - pad * 2}px`;
    const naturalH = p.scrollHeight || p.offsetHeight;
    p.style.maxHeight = prevMaxH;
    const flip = belowAvail < naturalH && aboveAvail > belowAvail;
    const maxH = Math.max(
      140,
      Math.min(window.innerHeight - pad * 2, flip ? aboveAvail : belowAvail),
    );
    const ph = Math.min(naturalH, maxH);
    const top = Math.round(
      flip
        ? Math.min(
            Math.max(pad, ar.top - ph - 6),
            Math.max(pad, window.innerHeight - ph - pad),
          )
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
      maxH: Math.round(maxH),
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
        class={["ap-popover", closing ? "ap-popover--closing" : "", className ?? ""]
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
      if (ev.key === "Escape") {
        ev.stopPropagation();
        onOpenChange(false);
        const focusTarget = anchorRef.current?.querySelector<HTMLElement>("button, [tabindex]");
        window.requestAnimationFrame(() => focusTarget?.focus());
      }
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
    <div ref={anchorRef} class={["ap-popover-anchor", anchorClass ?? ""].filter(Boolean).join(" ")}>
      {trigger}
    </div>
  );
}

export interface SelectOption<T extends string = string> {
  value: T;
  label: string;
  meta?: string;
  icon?: ComponentChildren;
}

export function CustomSelect<T extends string = string>({
  options,
  value,
  onChange,
  ariaLabel = "Select option",
  align = "start",
  class: className,
  displayLabel,
  searchable = false,
  searchPlaceholder = "Search…",
}: {
  options: ReadonlyArray<SelectOption<T>>;
  value: T;
  onChange: (v: T) => void;
  ariaLabel?: string;
  align?: "start" | "end";
  class?: string;
  displayLabel?: string;
  searchable?: boolean;
  searchPlaceholder?: string;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const current = options.find((o) => o.value === value);
  const showSearch = searchable && options.length >= 6;
  const trimmedQ = query.trim().toLowerCase();
  const filtered =
    showSearch && trimmedQ
      ? options.filter((o) => o.value === "" || o.label.toLowerCase().includes(trimmedQ))
      : options;

  useEffect(() => {
    if (!open && query) setQuery("");
  }, [open, query]);

  return (
    <Popover
      open={open}
      onOpenChange={setOpen}
      align={align}
      anchorClass={className}
      class="ap-select-menu"
      trigger={
        <button
          type="button"
          class="ap-select-trigger"
          aria-label={ariaLabel}
          aria-haspopup="listbox"
          aria-expanded={open}
          onClick={() => setOpen((v) => !v)}
        >
          <span class="ap-select-trigger-main">
            {!displayLabel && current?.icon}
            <span class="ap-select-trigger-label">{displayLabel ?? current?.label ?? value}</span>
          </span>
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
      {showSearch && (
        <div class="ap-select-search-wrap">
          <input
            type="text"
            class="ap-select-search"
            value={query}
            placeholder={searchPlaceholder}
            aria-label={searchPlaceholder}
            autoFocus
            onInput={(e) => setQuery((e.currentTarget as HTMLInputElement).value)}
          />
        </div>
      )}
      <div role="listbox" aria-label={ariaLabel} style={{ display: "flex", flexDirection: "column", gap: "2px" }}>
        {filtered.length === 0 ? (
          <div class="ap-select-empty">No matches</div>
        ) : (
          filtered.map((opt) => {
            const sel = opt.value === value;
            return (
              <button
                key={opt.value}
                type="button"
                role="option"
                aria-selected={sel}
                class="ap-select-option"
                onClick={() => {
                  onChange(opt.value);
                  setOpen(false);
                }}
              >
                <span class="ap-select-main">
                  {opt.icon}
                  <span class="ap-select-label">{opt.label}</span>
                </span>
                <span class="ap-select-end">
                  {opt.meta && <span class="ap-select-meta">{opt.meta}</span>}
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
                </span>
              </button>
            );
          })
        )}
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
    <div ref={ref} class={["ap-tabs", className ?? ""].filter(Boolean).join(" ")} role="tablist" aria-label={ariaLabel}>
      <span
        class="ap-tabs-thumb"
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
          class="ap-tab"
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

type ToastTone = "info" | "ok" | "warn" | "err";
const toasts = signal<Array<{ id: number; message: string; tone: ToastTone; closing?: boolean }>>([]);
let nextToast = 1;

export function pushToast(message: string, tone: ToastTone = "info", durationMs = 2400): void {
  const id = nextToast++;
  toasts.value = [{ id, message, tone }];
  if (durationMs > 0) window.setTimeout(() => dismissToast(id), durationMs);
}

function dismissToast(id: number): void {
  const cur = toasts.value;
  if (!cur.some((t) => t.id === id && !t.closing)) return;
  toasts.value = cur.map((t) => (t.id === id ? { ...t, closing: true } : t));
  window.setTimeout(() => {
    toasts.value = toasts.value.filter((t) => t.id !== id);
  }, 150);
}

export function ToastStack() {
  const items = toasts.value;
  if (items.length === 0) return null;
  const item = items[items.length - 1];
  return (
    <div
      key={item.id}
      class={`ap-toast ap-toast--${item.tone}${item.closing ? " ap-toast--closing" : ""}`}
      role="status"
      aria-live="polite"
      onClick={() => dismissToast(item.id)}
    >
      <span class="ap-toast-dot" aria-hidden="true" />
      <span class="ap-toast-text">{item.message}</span>
    </div>
  );
}
