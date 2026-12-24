import { signal } from "@preact/signals";
import {
  createMcpAppClient,
  type BridgeTransport,
  type HostContext,
  type HostTheme,
  type McpAppClient,
} from "./core";

export function createParentPostMessageTransport(): BridgeTransport {
  let listener: ((event: MessageEvent) => void) | null = null;
  return {
    start(onMessage) {
      listener = (event) => {
        if (event.source !== window.parent) return;
        onMessage(event.data);
      };
      window.addEventListener("message", listener);
    },
    send(message) {
      window.parent.postMessage(message, "*");
    },
    close() {
      if (listener) {
        window.removeEventListener("message", listener);
        listener = null;
      }
    },
  };
}

export function createOrbitBridge(opts: {
  name: string;
  version: string;
  defaultTimeoutMs?: number;
}): McpAppClient {
  return createMcpAppClient({
    name: opts.name,
    version: opts.version,
    transport: createParentPostMessageTransport(),
    defaultTimeoutMs: opts.defaultTimeoutMs,
  });
}

export async function callToolJson<T = Record<string, unknown>>(
  client: McpAppClient,
  name: string,
  args: Record<string, unknown> = {},
  timeoutMs?: number,
): Promise<T> {
  const res = await client.callServerTool(name, args, timeoutMs);
  const sc = (
    res?.structuredContent && typeof res.structuredContent === "object"
      ? res.structuredContent
      : {}
  ) as Record<string, unknown>;
  if (res?.isError) {
    const errText =
      typeof sc.error === "string"
        ? sc.error
        : res.content
            ?.map((c) => (c.type === "text" ? c.text || "" : ""))
            .filter(Boolean)
            .join(" ") || `${name} failed`;
    throw new Error(errText);
  }
  return sc as T;
}

export function createRefreshAction(
  run: () => Promise<boolean | void>,
  opts: { minSpinMs?: number; doneMs?: number; snapTurn?: boolean } = {},
) {
  const minSpinMs = opts.minSpinMs ?? 520;
  const doneMs = opts.doneMs ?? 1000;
  const snapTurn = opts.snapTurn ?? true;
  const refreshing = signal<boolean>(false);
  const done = signal<boolean>(false);
  let doneTimer: number | null = null;

  const trigger = async (): Promise<boolean> => {
    if (refreshing.value) return false;
    refreshing.value = true;
    done.value = false;
    if (doneTimer !== null) {
      window.clearTimeout(doneTimer);
      doneTimer = null;
    }
    const startedAt = typeof performance !== "undefined" ? performance.now() : Date.now();
    let ok = false;
    try {
      const res = await run();
      ok = res !== false;
    } catch {
      ok = false;
    } finally {
      const now = typeof performance !== "undefined" ? performance.now() : Date.now();
      const elapsed = now - startedAt;
      const rem =
        elapsed < minSpinMs
          ? minSpinMs - elapsed
          : snapTurn
            ? (minSpinMs - (elapsed % minSpinMs)) % minSpinMs
            : 0;
      if (rem > 12) {
        await new Promise((r) => window.setTimeout(r, rem));
      }
      refreshing.value = false;
      if (ok) {
        done.value = true;
        doneTimer = window.setTimeout(() => {
          done.value = false;
          doneTimer = null;
        }, doneMs);
      }
    }
    return ok;
  };

  return { refreshing, done, trigger };
}

export function applyDocumentTheme(theme: HostTheme): void {
  const root = document.documentElement;
  root.setAttribute("data-theme", theme);
  root.style.colorScheme = theme;
}

export function applyHostStyleVariables(variables: Record<string, string | undefined>): void {
  const root = document.documentElement;
  for (const [key, value] of Object.entries(variables)) {
    if (value !== undefined) root.style.setProperty(key, value);
  }
}

export function applyHostFonts(fontCss: string): void {
  if (document.getElementById("__orbit-host-fonts")) return;
  const style = document.createElement("style");
  style.id = "__orbit-host-fonts";
  style.textContent = fontCss;
  document.head.appendChild(style);
}

export function applyHostContext(ctx?: HostContext): void {
  if (!ctx) return;
  if (ctx.theme === "light" || ctx.theme === "dark") {
    applyDocumentTheme(ctx.theme);
  }
  if (ctx.styles?.variables) {
    applyHostStyleVariables(ctx.styles.variables);
  }
  if (ctx.styles?.css?.fonts) {
    applyHostFonts(ctx.styles.css.fonts);
  }
}

export function applyFallbackTheme(): void {
  const root = document.documentElement;
  if (root.getAttribute("data-theme") === "light" || root.getAttribute("data-theme") === "dark") {
    return;
  }
  const prefersDark =
    typeof window !== "undefined" &&
    (window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true);
  applyDocumentTheme(prefersDark ? "dark" : "light");
}

export function waitForPaintFrames(count = 2): Promise<void> {
  if (typeof window === "undefined" || typeof window.requestAnimationFrame !== "function") {
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    let remaining = Math.max(1, count);
    const step = () => {
      remaining -= 1;
      if (remaining <= 0) resolve();
      else window.requestAnimationFrame(step);
    };
    window.requestAnimationFrame(step);
  });
}

let bootRevealStarted = false;
export function revealOrbitBoot(): void {
  if (bootRevealStarted) return;
  const root = document.documentElement;
  if (root.getAttribute("data-boot") === "ready") {
    bootRevealStarted = true;
    return;
  }
  bootRevealStarted = true;
  void waitForPaintFrames(1).then(() => {
    root.setAttribute("data-boot", "ready");
  });
}

export interface InitialResultGate {
  notify(): void;
  wait(): Promise<boolean>;
}

export function createInitialResultGate(graceMs = 120): InitialResultGate {
  let arrived = false;
  let timer: number | null = null;
  let resolveWait: ((ok: boolean) => void) | null = null;

  return {
    notify() {
      arrived = true;
      if (timer !== null) {
        window.clearTimeout(timer);
        timer = null;
      }
      if (resolveWait) {
        const done = resolveWait;
        resolveWait = null;
        done(true);
      }
    },
    wait() {
      if (arrived) return Promise.resolve(true);
      return new Promise<boolean>((resolve) => {
        resolveWait = resolve;
        timer = window.setTimeout(() => {
          timer = null;
          if (resolveWait) {
            const done = resolveWait;
            resolveWait = null;
            done(arrived);
          }
        }, graceMs);
      });
    },
  };
}

export interface BootOrbitAppOptions {
  fallbackDelayMs?: number;
  onConnected?: (ctx?: HostContext) => void;
  onError?: (err: unknown) => void;
  onFallback?: () => void;
}

export async function bootOrbitApp(
  client: McpAppClient,
  opts: BootOrbitAppOptions = {},
): Promise<boolean> {
  const fallbackDelayMs = opts.fallbackDelayMs ?? 2_500;
  let settled = false;
  const fallbackTimer = window.setTimeout(() => {
    if (settled) return;
    applyFallbackTheme();
    opts.onFallback?.();
  }, fallbackDelayMs);

  try {
    await client.connect();
    settled = true;
    window.clearTimeout(fallbackTimer);
    const ctx = client.getHostContext();
    applyHostContext(ctx);
    opts.onConnected?.(ctx);
    return true;
  } catch (err) {
    settled = true;
    window.clearTimeout(fallbackTimer);
    applyFallbackTheme();
    opts.onError?.(err);
    return false;
  }
}

export function connectHostTheming(client: McpAppClient): void {
  const prev = client.onhostcontextchanged;
  client.onhostcontextchanged = (ctx) => {
    applyHostContext(ctx);
    prev?.(ctx);
  };
}

function toSafeFileUri(absPath: string): string {
  const normalized = absPath.replace(/\\/g, "/");
  const prefixed = normalized.startsWith("/") ? normalized : `/${normalized}`;
  const encoded = prefixed
    .split("/")
    .map((seg) => encodeURIComponent(seg))
    .join("/");
  return `file://${encoded}`;
}

export async function openFileInAuxPane(client: McpAppClient, absPath: string): Promise<boolean> {
  try {
    const uri = toSafeFileUri(absPath);
    const res = await client.request<{ isError?: boolean }>(
      "com.google.antigravity/toggle-aux-pane",
      { tabType: "fileView", uri },
    );
    return !res?.isError;
  } catch {
    return false;
  }
}

export async function openExternalLink(client: McpAppClient, url: string): Promise<void> {
  try {
    const res = await client.openLink({ url });
    if (res?.isError) window.open(url, "_blank", "noopener,noreferrer");
  } catch {
    window.open(url, "_blank", "noopener,noreferrer");
  }
}
