import { signal } from "@preact/signals";

export const MCP_APP_PROTOCOL_VERSION = "2026-01-26";
export type HostTheme = "light" | "dark";

export interface HostCapabilities {
  serverTools?: unknown;
  message?: unknown;
  updateModelContext?: unknown;
  openLinks?: unknown;
  [key: string]: unknown;
}

export interface HostContext {
  theme?: HostTheme;
  styles?: {
    variables?: Record<string, string | undefined>;
    css?: { fonts?: string };
  };
  [key: string]: unknown;
}

export interface ToolResultPayload {
  content?: Array<{ type: string; text?: string }>;
  structuredContent?: Record<string, unknown>;
  isError?: boolean;
}

export interface SendMessageParams {
  role: "user" | "assistant";
  content: Array<{ type: "text"; text: string; _meta?: Record<string, unknown> }>;
  _meta?: Record<string, unknown>;
}

export interface McpAppClient {
  ontoolinput: ((params: Record<string, unknown>) => void) | null;
  ontoolresult: ((params: ToolResultPayload) => void) | null;
  ontoolcancelled: ((params: Record<string, unknown>) => void) | null;
  onhostcontextchanged: ((ctx: HostContext) => void) | null;
  getHostCapabilities(): HostCapabilities | undefined;
  getHostContext(): HostContext | undefined;
  request<T = unknown>(method: string, params?: Record<string, unknown>, timeoutMs?: number): Promise<T>;
  callServerTool(name: string, args: Record<string, unknown>, timeoutMs?: number): Promise<ToolResultPayload>;
  sendMessage(params: SendMessageParams): Promise<{ isError?: boolean; _meta?: Record<string, unknown> }>;
  updateModelContext(params: { content: Array<{ type: "text"; text: string; _meta?: Record<string, unknown> }> }): Promise<Record<string, unknown>>;
  openLink(params: { url: string }): Promise<{ isError?: boolean }>;
  connect(timeoutMs?: number): Promise<void>;
  close(): void;
}

function isRpcObject(data: unknown): data is Record<string, unknown> {
  return Boolean(data) && typeof data === "object" && !Array.isArray(data);
}

export function createOrbitBridge(opts: { name: string; version: string; defaultTimeoutMs?: number }): McpAppClient {
  const defaultTimeoutMs = opts.defaultTimeoutMs ?? 60_000;
  let nextId = 1;
  let connected = false;
  let initialized = false;
  let hostCapabilities: HostCapabilities | undefined;
  let hostContext: HostContext | undefined;
  let listener: ((event: MessageEvent) => void) | null = null;
  const pending = new Map<number, { resolve: (v: unknown) => void; reject: (e: Error) => void; timer: ReturnType<typeof setTimeout> }>();
  const send = (msg: Record<string, unknown>) => window.parent.postMessage(msg, "*");

  const client: McpAppClient = {
    ontoolinput: null,
    ontoolresult: null,
    ontoolcancelled: null,
    onhostcontextchanged: null,
    getHostCapabilities: () => hostCapabilities,
    getHostContext: () => hostContext,
    request<T = unknown>(method: string, params?: Record<string, unknown>, timeoutMs = defaultTimeoutMs) {
      const id = nextId++;
      const msg: Record<string, unknown> = { jsonrpc: "2.0", id, method };
      if (params !== undefined) msg.params = params;
      return new Promise<T>((resolve, reject) => {
        const timer = setTimeout(() => {
          pending.delete(id);
          reject(new Error(`Host RPC timed out (${method})`));
        }, timeoutMs);
        pending.set(id, { resolve: (v) => resolve(v as T), reject, timer });
        try { send(msg); } catch (err) {
          pending.delete(id);
          clearTimeout(timer);
          reject(err instanceof Error ? err : new Error(String(err)));
        }
      });
    },
    callServerTool(name, args, timeoutMs = defaultTimeoutMs) {
      if (!initialized) throw new Error("Bridge not connected.");
      return client.request<ToolResultPayload>("tools/call", { name, arguments: args }, timeoutMs);
    },
    sendMessage(params) {
      if (!initialized) throw new Error("Bridge not connected.");
      return client.request("ui/message", params as unknown as Record<string, unknown>);
    },
    updateModelContext(params) {
      if (!initialized) throw new Error("Bridge not connected.");
      return client.request("ui/update-model-context", params as unknown as Record<string, unknown>);
    },
    openLink(params) {
      if (!initialized) throw new Error("Bridge not connected.");
      return client.request("ui/open-link", params);
    },
    async connect(timeoutMs = defaultTimeoutMs) {
      if (connected) throw new Error("Bridge already connected.");
      connected = true;
      listener = (event: MessageEvent) => {
        if (event.source !== window.parent) return;
        const data = event.data;
        if (!isRpcObject(data) || data.jsonrpc !== "2.0") return;
        const method = typeof data.method === "string" ? data.method : undefined;
        const hasId = data.id !== undefined && data.id !== null;
        if (!method && hasId) {
          const id = typeof data.id === "number" ? data.id : Number(data.id);
          const entry = pending.get(id);
          if (!entry) return;
          pending.delete(id);
          clearTimeout(entry.timer);
          if (isRpcObject(data.error)) {
            entry.reject(new Error(typeof data.error.message === "string" ? data.error.message : "Host RPC error"));
          } else {
            entry.resolve(data.result);
          }
          return;
        }
        if (method && hasId) {
          if (method === "ping" || method === "ui/resource-teardown") send({ jsonrpc: "2.0", id: data.id, result: {} });
          else send({ jsonrpc: "2.0", id: data.id, error: { code: -32601, message: `Method not found: ${method}` } });
          return;
        }
        if (!method) return;
        const params = isRpcObject(data.params) ? data.params : {};
        if (method === "ui/notifications/tool-input") client.ontoolinput?.(params);
        else if (method === "ui/notifications/tool-result") client.ontoolresult?.(params as ToolResultPayload);
        else if (method === "ui/notifications/tool-cancelled") client.ontoolcancelled?.(params);
        else if (method === "ui/notifications/host-context-changed") {
          const patch = params as HostContext;
          hostContext = { ...(hostContext || {}), ...patch };
          client.onhostcontextchanged?.(patch);
        }
      };
      window.addEventListener("message", listener);
      try {
        const res = await client.request<{ hostCapabilities?: HostCapabilities; hostContext?: HostContext }>(
          "ui/initialize",
          { appCapabilities: {}, appInfo: { name: opts.name, version: opts.version }, protocolVersion: MCP_APP_PROTOCOL_VERSION },
          timeoutMs,
        );
        hostCapabilities = res?.hostCapabilities;
        hostContext = res?.hostContext;
        send({ jsonrpc: "2.0", method: "ui/notifications/initialized" });
        initialized = true;
      } catch (err) {
        client.close();
        throw err;
      }
    },
    close() {
      if (!connected) return;
      connected = false;
      initialized = false;
      if (listener) {
        window.removeEventListener("message", listener);
        listener = null;
      }
      for (const entry of pending.values()) {
        clearTimeout(entry.timer);
        entry.reject(new Error("Bridge closed"));
      }
      pending.clear();
    },
  };
  return client;
}

export async function callToolJson<T = Record<string, unknown>>(client: McpAppClient, name: string, args: Record<string, unknown> = {}, timeoutMs?: number): Promise<T> {
  const res = await client.callServerTool(name, args, timeoutMs);
  const sc = (res?.structuredContent && typeof res.structuredContent === "object" ? res.structuredContent : {}) as Record<string, unknown>;
  if (res?.isError) {
    const errText = typeof sc.error === "string" ? sc.error : res.content?.map((c) => (c.type === "text" ? c.text || "" : "")).filter(Boolean).join(" ") || `${name} failed`;
    throw new Error(errText);
  }
  return sc as T;
}

export function createRefreshAction(run: () => Promise<boolean | void>, opts: { minSpinMs?: number; doneMs?: number; snapTurn?: boolean } = {}) {
  const minSpinMs = opts.minSpinMs ?? 480;
  const doneMs = opts.doneMs ?? 900;
  const refreshing = signal(false);
  const done = signal(false);
  let doneTimer: number | null = null;
  const trigger = async (): Promise<boolean> => {
    if (refreshing.value) return false;
    refreshing.value = true;
    done.value = false;
    if (doneTimer !== null) {
      window.clearTimeout(doneTimer);
      doneTimer = null;
    }
    const t0 = performance.now();
    let ok = false;
    try { ok = (await run()) !== false; } catch { ok = false; } finally {
      const rem = minSpinMs - (performance.now() - t0);
      if (rem > 12) await new Promise((r) => window.setTimeout(r, rem));
      refreshing.value = false;
      if (ok) {
        done.value = true;
        doneTimer = window.setTimeout(() => { done.value = false; doneTimer = null; }, doneMs);
      }
    }
    return ok;
  };
  return { refreshing, done, trigger };
}

export function applyHostContext(ctx?: HostContext): void {
  if (!ctx) return;
  const root = document.documentElement;
  if (ctx.theme === "light" || ctx.theme === "dark") {
    root.setAttribute("data-theme", ctx.theme);
    root.style.colorScheme = ctx.theme;
  }
  if (ctx.styles?.variables) {
    for (const [k, v] of Object.entries(ctx.styles.variables)) {
      if (v !== undefined) root.style.setProperty(k, v);
    }
  }
  if (ctx.styles?.css?.fonts && !document.getElementById("__agy-host-fonts")) {
    const style = document.createElement("style");
    style.id = "__agy-host-fonts";
    style.textContent = ctx.styles.css.fonts;
    document.head.appendChild(style);
  }
}

export function applyFallbackTheme(): void {
  const root = document.documentElement;
  if (root.getAttribute("data-theme") === "light" || root.getAttribute("data-theme") === "dark") return;
  const dark = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
  root.setAttribute("data-theme", dark ? "dark" : "light");
  root.style.colorScheme = dark ? "dark" : "light";
}

export function revealOrbitBoot(): void {
  const root = document.documentElement;
  if (root.getAttribute("data-boot") === "ready") return;
  window.requestAnimationFrame(() => root.setAttribute("data-boot", "ready"));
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
      if (timer !== null) { window.clearTimeout(timer); timer = null; }
      if (resolveWait) { const d = resolveWait; resolveWait = null; d(true); }
    },
    wait() {
      if (arrived) return Promise.resolve(true);
      return new Promise<boolean>((resolve) => {
        resolveWait = resolve;
        timer = window.setTimeout(() => {
          timer = null;
          if (resolveWait) { const d = resolveWait; resolveWait = null; d(arrived); }
        }, graceMs);
      });
    },
  };
}

export async function bootOrbitApp(
  client: McpAppClient,
  opts: { fallbackDelayMs?: number; onConnected?: (ctx?: HostContext) => void; onError?: (err: unknown) => void; onFallback?: () => void } = {},
): Promise<boolean> {
  let settled = false;
  const timer = window.setTimeout(() => {
    if (settled) return;
    applyFallbackTheme();
    opts.onFallback?.();
  }, opts.fallbackDelayMs ?? 2_500);
  try {
    await client.connect();
    settled = true;
    window.clearTimeout(timer);
    const ctx = client.getHostContext();
    applyHostContext(ctx);
    opts.onConnected?.(ctx);
    return true;
  } catch (err) {
    settled = true;
    window.clearTimeout(timer);
    applyFallbackTheme();
    opts.onError?.(err);
    return false;
  }
}

export function connectHostTheming(client: McpAppClient): void {
  const prev = client.onhostcontextchanged;
  client.onhostcontextchanged = (ctx) => { applyHostContext(ctx); prev?.(ctx); };
}

export async function openFileInAuxPane(client: McpAppClient, absPath: string): Promise<boolean> {
  try {
    const normalized = absPath.replace(/\\/g, "/");
    const prefixed = normalized.startsWith("/") ? normalized : `/${normalized}`;
    const uri = `file://${prefixed.split("/").map((s) => encodeURIComponent(s)).join("/")}`;
    const res = await client.request<{ isError?: boolean }>("com.google.antigravity/toggle-aux-pane", { tabType: "fileView", uri });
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
