// Zero-dependency, zero-DOM JSON-RPC 2.0 client for MCP App hosts over postMessage.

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
  platform?: string;
  displayMode?: string;
  locale?: string;
  timeZone?: string;
  containerDimensions?: { maxHeight?: number; maxWidth?: number };
  [key: string]: unknown;
}

export interface ToolResultPayload {
  content?: Array<{ type: string; text?: string }>;
  structuredContent?: Record<string, unknown>;
  isError?: boolean;
  _meta?: Record<string, unknown>;
}

export interface SendMessageParams {
  role: "user" | "assistant";
  content: Array<{ type: "text"; text: string; _meta?: Record<string, unknown> }>;
  _meta?: Record<string, unknown>;
}

export interface SendMessageResult {
  isError?: boolean;
  _meta?: Record<string, unknown>;
}

export interface UpdateModelContextParams {
  content: Array<{ type: "text"; text: string; _meta?: Record<string, unknown> }>;
  structuredContent?: Record<string, unknown>;
}

export interface OpenLinkResult {
  isError?: boolean;
}

export interface BridgeTransport {
  start: (onMessage: (data: unknown) => void) => void;
  send: (message: Record<string, unknown>) => void;
  close: () => void;
}

export interface McpAppClient {
  ontoolinput: ((params: Record<string, unknown>) => void) | null;
  ontoolresult: ((params: ToolResultPayload) => void) | null;
  ontoolcancelled: ((params: Record<string, unknown>) => void) | null;
  onhostcontextchanged: ((ctx: HostContext) => void) | null;
  getHostCapabilities(): HostCapabilities | undefined;
  getHostContext(): HostContext | undefined;
  notification(method: string, params?: Record<string, unknown>): void;
  request<T = unknown>(
    method: string,
    params?: Record<string, unknown>,
    timeoutMs?: number,
  ): Promise<T>;
  callServerTool(
    name: string,
    args: Record<string, unknown>,
    timeoutMs?: number,
  ): Promise<ToolResultPayload>;
  sendMessage(params: SendMessageParams): Promise<SendMessageResult>;
  updateModelContext(params: UpdateModelContextParams): Promise<Record<string, unknown>>;
  openLink(params: { url: string }): Promise<OpenLinkResult>;
  connect(timeoutMs?: number): Promise<void>;
  close(): void;
}

interface PendingRpc {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
  timer: ReturnType<typeof setTimeout>;
}

function isRpcObject(data: unknown): data is Record<string, unknown> {
  return Boolean(data) && typeof data === "object" && !Array.isArray(data);
}

export function createMcpAppClient(opts: {
  name: string;
  version: string;
  transport: BridgeTransport;
  defaultTimeoutMs?: number;
}): McpAppClient {
  const defaultTimeoutMs = opts.defaultTimeoutMs ?? 60_000;
  let nextId = 1;
  let connected = false;
  let initialized = false;
  let hostCapabilities: HostCapabilities | undefined;
  let hostContext: HostContext | undefined;
  const pending = new Map<number, PendingRpc>();

  const client: McpAppClient = {
    ontoolinput: null,
    ontoolresult: null,
    ontoolcancelled: null,
    onhostcontextchanged: null,

    getHostCapabilities() {
      return hostCapabilities;
    },

    getHostContext() {
      return hostContext;
    },

    notification(method, params) {
      const msg: Record<string, unknown> = { jsonrpc: "2.0", method };
      if (params !== undefined) msg.params = params;
      opts.transport.send(msg);
    },

    request<T = unknown>(method: string, params?: Record<string, unknown>, timeoutMs = defaultTimeoutMs) {
      const id = nextId++;
      const msg: Record<string, unknown> = { jsonrpc: "2.0", id, method };
      if (params !== undefined) msg.params = params;
      return new Promise<T>((resolve, reject) => {
        const timer = setTimeout(() => {
          pending.delete(id);
          reject(new Error(`Host RPC timed out (${method})`));
        }, timeoutMs);
        pending.set(id, {
          resolve: (v) => resolve(v as T),
          reject,
          timer,
        });
        try {
          opts.transport.send(msg);
        } catch (err) {
          pending.delete(id);
          clearTimeout(timer);
          reject(err instanceof Error ? err : new Error(String(err)));
        }
      });
    },

    callServerTool(name, args, timeoutMs = defaultTimeoutMs) {
      assertInitialized("callServerTool");
      return client.request<ToolResultPayload>("tools/call", { name, arguments: args }, timeoutMs);
    },

    sendMessage(params) {
      assertInitialized("sendMessage");
      return client.request<SendMessageResult>("ui/message", params as unknown as Record<string, unknown>);
    },

    updateModelContext(params) {
      assertInitialized("updateModelContext");
      return client.request<Record<string, unknown>>(
        "ui/update-model-context",
        params as unknown as Record<string, unknown>,
      );
    },

    openLink(params) {
      assertInitialized("openLink");
      return client.request<OpenLinkResult>("ui/open-link", params);
    },

    async connect(timeoutMs = defaultTimeoutMs) {
      if (connected) throw new Error("Bridge client is already connected.");
      connected = true;
      initialized = false;
      opts.transport.start(handleIncoming);
      try {
        const result = await client.request<{
          hostCapabilities?: HostCapabilities;
          hostContext?: HostContext;
        }>(
          "ui/initialize",
          {
            appCapabilities: {},
            appInfo: { name: opts.name, version: opts.version },
            protocolVersion: MCP_APP_PROTOCOL_VERSION,
          },
          timeoutMs,
        );
        if (!isRpcObject(result)) {
          throw new Error("Host returned invalid ui/initialize result.");
        }
        hostCapabilities = result.hostCapabilities;
        hostContext = result.hostContext;
        client.notification("ui/notifications/initialized");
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
      opts.transport.close();
      for (const entry of pending.values()) {
        clearTimeout(entry.timer);
        entry.reject(new Error("Bridge closed"));
      }
      pending.clear();
    },
  };

  function assertInitialized(op: string): void {
    if (!initialized) throw new Error(`Cannot call ${op} before bridge connect() completes.`);
  }

  function handleIncoming(data: unknown): void {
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
        const message = typeof data.error.message === "string" ? data.error.message : "Host RPC error";
        const code = typeof data.error.code === "number" ? data.error.code : undefined;
        entry.reject(new Error(code !== undefined ? `${message} (${code})` : message));
      } else {
        entry.resolve(data.result);
      }
      return;
    }

    if (method && hasId) {
      if (method === "ping" || method === "ui/resource-teardown") {
        opts.transport.send({ jsonrpc: "2.0", id: data.id, result: {} });
      } else {
        opts.transport.send({
          jsonrpc: "2.0",
          id: data.id,
          error: { code: -32601, message: `Method not found: ${method}` },
        });
      }
      return;
    }

    if (!method) return;
    const params = isRpcObject(data.params) ? data.params : {};
    switch (method) {
      case "ui/notifications/tool-input":
        client.ontoolinput?.(params);
        break;
      case "ui/notifications/tool-result":
        client.ontoolresult?.(params as ToolResultPayload);
        break;
      case "ui/notifications/tool-cancelled":
        client.ontoolcancelled?.(params);
        break;
      case "ui/notifications/host-context-changed": {
        const patch = params as HostContext;
        hostContext = { ...(hostContext || {}), ...patch };
        client.onhostcontextchanged?.(patch);
        break;
      }
    }
  }

  return client;
}
