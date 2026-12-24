import {
  callToolJson,
  createOrbitBridge,
  openExternalLink,
  type SendMessageParams,
} from "@agy-orbit/ui";
import { APP_NAME, APP_VERSION } from "./types";

export const bridge = createOrbitBridge({
  name: APP_NAME,
  version: APP_VERSION,
  defaultTimeoutMs: 120_000,
});

export async function callServerTool<T = Record<string, unknown>>(
  name: string,
  args: Record<string, unknown> = {},
  timeoutMs = 120_000,
): Promise<T> {
  return callToolJson<T>(bridge, name, args, timeoutMs);
}

export async function sendMessage(
  text: string,
  target: "current" | "new" = "current",
): Promise<void> {
  const params: SendMessageParams = {
    role: "user",
    content: [{ type: "text", text }],
  };
  if (target === "new") {
    params._meta = { "com.google.antigravity/message": { target: "new" } };
  }
  await bridge.sendMessage(params);
}

export async function updateModelContext(
  text: string | null,
  label?: string,
): Promise<void> {
  if (text === null) {
    await bridge.updateModelContext({ content: [] });
    return;
  }
  const block: { type: "text"; text: string; _meta?: Record<string, unknown> } = {
    type: "text",
    text,
  };
  if (label) block._meta = { "com.google.antigravity/ui": { label } };
  await bridge.updateModelContext({ content: [block] });
}

export async function openLink(url: string): Promise<void> {
  await openExternalLink(bridge, url);
}
