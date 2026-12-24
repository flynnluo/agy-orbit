import { extractLatestAssistantText, parseHandoffArgs, splitAgyContext } from "./render-utils";
import type { ChatItem } from "./types";

export interface SlashCommandDef {
  cmd: string;
  insert: string;
  desc: string;
  group: "handoff" | "pi";
  autoRun?: boolean;
}

export const SLASH_COMMANDS: SlashCommandDef[] = [
  { cmd: "/agy [all] [note]", insert: "/agy ", desc: "Send reply (or transcript) to AGY", group: "handoff" },
  { cmd: "/ctx [all|clear] [note]", insert: "/ctx ", desc: "Attach to next AGY message", group: "handoff" },
  { cmd: "/agy-new [all] [note]", insert: "/agy-new ", desc: "Start a new AGY conversation", group: "handoff" },
  { cmd: "/help", insert: "/help", desc: "Show commands", group: "handoff", autoRun: true },
  { cmd: "/compact [instructions]", insert: "/compact ", desc: "Compact session context", group: "pi", autoRun: true },
  { cmd: "/new", insert: "/new", desc: "Reset to a fresh session", group: "pi", autoRun: true },
  { cmd: "/name [title]", insert: "/name ", desc: "Rename current session", group: "pi", autoRun: true },
  { cmd: "/model [spec]", insert: "/model ", desc: "Open picker or switch model", group: "pi", autoRun: true },
  { cmd: "/thinking [level]", insert: "/thinking ", desc: "Show or set thinking level", group: "pi", autoRun: true },
  { cmd: "/session", insert: "/session", desc: "Show session usage & details", group: "pi", autoRun: true },
  { cmd: "/resume", insert: "/resume", desc: "Browse & resume sessions", group: "pi", autoRun: true },
  { cmd: "/copy", insert: "/copy", desc: "Copy latest assistant reply", group: "pi", autoRun: true },
  { cmd: "!<cmd>", insert: "!", desc: "Run shell command (added to ctx)", group: "pi" },
  { cmd: "!!<cmd>", insert: "!!", desc: "Run shell command (no ctx)", group: "pi" },
];

const TUI_ONLY_COMMANDS = new Set([
  "login",
  "logout",
  "settings",
  "hotkeys",
  "quit",
  "fork",
  "export",
  "tree",
  "reload",
  "scoped-models",
  "changelog",
]);

export const MAX_HANDOFF_CHARS = 16_000;

export interface HandoffSource {
  title: string;
  sessionId?: string;
  model?: string;
  thinkingLevel?: string;
  items: ChatItem[];
}

export function buildHandoffText(
  src: HandoffSource | null,
  mode: "latest" | "all",
  note: string,
  forContext: boolean,
  summarizeToolArgs: (args: unknown) => string,
  shortModelLabelFn: (full?: string) => string,
): string {
  if (!src) throw new Error("No active or previewed pi session to hand off.");
  let body = "";
  if (mode === "all") {
    const recent = src.items.slice(-12);
    const lines: string[] = [];
    for (const it of recent) {
      if (it.kind === "user") {
        const { body: cleanBody } = splitAgyContext(it.text || "");
        if (cleanBody) lines.push(`User: ${cleanBody}`);
      } else if (it.kind === "assistant") {
        const txt = (it.blocks || [])
          .filter((b) => b.type === "text" && b.text?.trim())
          .map((b) => b.text)
          .join("\n")
          .trim();
        if (txt) lines.push(`pi: ${txt}`);
      } else if (it.kind === "tool" && it.tool) {
        const mark = it.tool.status === "error" ? "✗" : "✓";
        const preview = summarizeToolArgs(it.tool.args);
        lines.push(`${mark} ${it.tool.toolName}${preview ? ` ${preview}` : ""}`);
      }
    }
    body = lines.join("\n\n").trim();
  } else {
    body = extractLatestAssistantText(src.items);
  }
  if (!body) {
    throw new Error(mode === "all" ? "No messages available in this session." : "No assistant reply found yet.");
  }
  if (body.length > MAX_HANDOFF_CHARS) {
    const cut = body.length - MAX_HANDOFF_CHARS;
    body = `... [truncated ${cut} earlier chars]\n\n${body.slice(cut)}`;
  }
  const footerBits = [
    mode === "all" || forContext ? src.title : undefined,
    src.model ? shortModelLabelFn(src.model) : undefined,
  ].filter(Boolean);
  const footer = `— pi${footerBits.length > 0 ? ` · ${footerBits.join(" · ")}` : ""}`;
  const sections: string[] = [];
  if (note) sections.push(note);
  sections.push(body);
  sections.push(footer);
  return sections.join("\n\n");
}

export type ParsedSlashCommand =
  | { kind: "help" }
  | { kind: "agy" | "agy-new"; mode: "latest" | "all"; note: string }
  | { kind: "ctx"; mode: "latest" | "all"; clear: boolean; note: string }
  | { kind: "compact"; instructions: string }
  | { kind: "new" }
  | { kind: "name"; title: string }
  | { kind: "model"; spec: string }
  | { kind: "thinking"; level: string }
  | { kind: "session" }
  | { kind: "resume" }
  | { kind: "copy" }
  | { kind: "bash"; command: string; excludeFromContext: boolean }
  | { kind: "tui_only"; cmd: string }
  | { kind: "passthrough" };

export function parseSlashCommand(raw: string): ParsedSlashCommand | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (trimmed.startsWith("!!")) {
    return { kind: "bash", command: trimmed.slice(2).trim(), excludeFromContext: true };
  }
  if (trimmed.startsWith("!")) {
    return { kind: "bash", command: trimmed.slice(1).trim(), excludeFromContext: false };
  }
  if (!trimmed.startsWith("/")) return null;
  const match = trimmed.match(/^\/([a-zA-Z0-9-]+)(?:\s+([\s\S]*))?$/);
  if (!match) return null;
  const cmd = match[1].toLowerCase();
  const rest = (match[2] || "").trim();
  if (cmd === "help") return { kind: "help" };
  if (cmd === "agy" || cmd === "send") {
    const { mode, note } = parseHandoffArgs(rest);
    return { kind: "agy", mode, note };
  }
  if (cmd === "agy-new") {
    const { mode, note } = parseHandoffArgs(rest);
    return { kind: "agy-new", mode, note };
  }
  if (cmd === "ctx" || cmd === "attach") {
    const { mode, clear, note } = parseHandoffArgs(rest);
    return { kind: "ctx", mode, clear, note };
  }
  if (cmd === "compact") return { kind: "compact", instructions: rest };
  if (cmd === "new") return { kind: "new" };
  if (cmd === "name") return { kind: "name", title: rest };
  if (cmd === "model") return { kind: "model", spec: rest };
  if (cmd === "thinking") return { kind: "thinking", level: rest };
  if (cmd === "session") return { kind: "session" };
  if (cmd === "resume") return { kind: "resume" };
  if (cmd === "copy") return { kind: "copy" };
  if (TUI_ONLY_COMMANDS.has(cmd)) return { kind: "tui_only", cmd };
  return { kind: "passthrough" };
}
