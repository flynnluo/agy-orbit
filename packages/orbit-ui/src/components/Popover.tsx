import { render, type ComponentChildren } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";

const EXIT_MS = 120;
const GAP = 6;
const PAD = 8;

export interface PopoverProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  trigger: ComponentChildren;
  align?: "start" | "end";
  class?: string;
  children: ComponentChildren;
}

export function Popover({
  open,
  onOpenChange,
  trigger,
  align = "start",
  class: className,
  children,
}: PopoverProps) {
  const anchorRef = useRef<HTMLDivElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);
  const portalHostRef = useRef<HTMLDivElement | null>(null);
  const [rendered, setRendered] = useState(open);
  const [closing, setClosing] = useState(false);

  useEffect(() => {
    if (open) {
      setRendered(true);
      setClosing(false);
      return;
    }
    if (!rendered) return;
    setClosing(true);
    const timer = window.setTimeout(() => {
      setRendered(false);
      setClosing(false);
    }, EXIT_MS);
    return () => window.clearTimeout(timer);
  }, [open, rendered]);

  const positionPanel = () => {
    const anchor = anchorRef.current;
    const panel = panelRef.current;
    if (!anchor || !panel) return;
    const ar = anchor.getBoundingClientRect();
    const pr = panel.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    const belowSpace = vh - ar.bottom - PAD;
    const aboveSpace = ar.top - PAD;
    const flipUp = belowSpace < pr.height + GAP && aboveSpace > belowSpace;

    const top = flipUp
      ? Math.max(PAD, ar.top - pr.height - GAP)
      : Math.min(ar.bottom + GAP, Math.max(PAD, vh - pr.height - PAD));

    const rawLeft = align === "end" ? ar.right - pr.width : ar.left;
    const left = Math.max(PAD, Math.min(rawLeft, Math.max(PAD, vw - pr.width - PAD)));

    panel.style.top = `${Math.round(top)}px`;
    panel.style.left = `${Math.round(left)}px`;
    panel.style.transformOrigin = `${flipUp ? "bottom" : "top"} ${align === "end" ? "right" : "left"}`;
  };

  useLayoutEffect(() => {
    if (!rendered) {
      if (portalHostRef.current) {
        render(null, portalHostRef.current);
        portalHostRef.current.remove();
        portalHostRef.current = null;
      }
      return;
    }

    let host = portalHostRef.current;
    if (!host) {
      host = document.createElement("div");
      document.body.appendChild(host);
      portalHostRef.current = host;
    }

    const panelCls = [
      "orbit-popover orbit-glass-popover",
      closing ? "orbit-popover--closing" : "",
      className ?? "",
    ]
      .filter(Boolean)
      .join(" ");

    render(
      <div
        ref={panelRef}
        class={panelCls}
        role="dialog"
        style={{ position: "fixed", zIndex: 90, visibility: "hidden" }}
      >
        {children}
      </div>,
      host,
    );

    positionPanel();
    if (panelRef.current) {
      panelRef.current.style.visibility = "visible";
    }
  });

  useEffect(() => {
    return () => {
      if (portalHostRef.current) {
        render(null, portalHostRef.current);
        portalHostRef.current.remove();
        portalHostRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (ev: MouseEvent) => {
      const target = ev.target as Node;
      if (anchorRef.current?.contains(target)) return;
      if (panelRef.current?.contains(target)) return;
      onOpenChange(false);
    };
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") onOpenChange(false);
    };
    const onViewportChange = () => positionPanel();
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    window.addEventListener("resize", onViewportChange);
    window.addEventListener("scroll", onViewportChange, true);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("resize", onViewportChange);
      window.removeEventListener("scroll", onViewportChange, true);
    };
  }, [open, onOpenChange, align]);

  return (
    <div ref={anchorRef} class="orbit-popover-anchor">
      {trigger}
    </div>
  );
}
