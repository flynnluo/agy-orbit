import { signal } from "@preact/signals";

export type ToastTone = "info" | "ok" | "warn" | "err";

export interface ToastItem {
  id: number;
  message: string;
  tone: ToastTone;
  closing?: boolean;
}

const EXIT_MS = 120;
const toasts = signal<ToastItem[]>([]);
let nextToastId = 1;

export function pushToast(message: string, tone: ToastTone = "info", durationMs = 2600): number {
  const id = nextToastId++;
  toasts.value = [...toasts.value, { id, message, tone }];
  if (durationMs > 0) {
    window.setTimeout(() => dismissToast(id), durationMs);
  }
  return id;
}

export function dismissToast(id: number): void {
  const current = toasts.value;
  if (!current.some((t) => t.id === id && !t.closing)) return;
  toasts.value = current.map((t) => (t.id === id ? { ...t, closing: true } : t));
  window.setTimeout(() => {
    toasts.value = toasts.value.filter((t) => t.id !== id);
  }, EXIT_MS);
}

export function ToastStack() {
  const items = toasts.value;
  if (items.length === 0) return null;

  return (
    <div class="orbit-toast-stack" role="status" aria-live="polite">
      {items.map((item) => (
        <div
          key={item.id}
          class={`orbit-toast orbit-glass-popover orbit-toast--${item.tone}${item.closing ? " orbit-toast--closing" : ""}`}
          onClick={() => dismissToast(item.id)}
        >
          <span class="orbit-toast-dot" aria-hidden="true" />
          <span>{item.message}</span>
        </div>
      ))}
    </div>
  );
}
