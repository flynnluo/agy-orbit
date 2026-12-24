import {
  copyTextToClipboard,
  escapeHtml,
  formatClockTime,
  formatDurationMs,
  linkifyPlainText,
  renderInlineMarkdown,
  renderSafeMarkdown as orbitRenderSafeMarkdown,
} from "@agy-orbit/ui";
import type { ChatItem, ModelInfo } from "./types";

export { copyTextToClipboard, escapeHtml, formatClockTime, linkifyPlainText, renderInlineMarkdown };

export type HighlightLang =
  | "js"
  | "py"
  | "sh"
  | "json"
  | "diff"
  | "yaml"
  | "markup"
  | "css"
  | "sql"
  | "go"
  | "rust"
  | "plain";

export function normalizeHighlightLang(lang: string): HighlightLang {
  const l = lang.toLowerCase();
  if (["js", "jsx", "ts", "tsx", "mjs", "cjs", "javascript", "typescript"].includes(l)) return "js";
  if (["py", "python"].includes(l)) return "py";
  if (["sh", "bash", "zsh", "shell"].includes(l)) return "sh";
  if (l === "json" || l === "jsonc") return "json";
  if (l === "diff" || l === "patch") return "diff";
  if (["yaml", "yml", "toml", "ini"].includes(l)) return "yaml";
  if (["html", "htm", "xml", "svg"].includes(l)) return "markup";
  if (["css", "scss", "less"].includes(l)) return "css";
  if (l === "sql") return "sql";
  if (l === "go" || l === "golang") return "go";
  if (l === "rs" || l === "rust") return "rust";
  return "plain";
}

export function looksLikeDiff(raw: string): boolean {
  if (!raw) return false;
  let hasHunk = false;
  let addCount = 0;
  let delCount = 0;
  let lineCount = 0;
  let start = 0;
  while (start <= raw.length) {
    const nl = raw.indexOf("\n", start);
    const end = nl === -1 ? raw.length : nl;
    const line = raw.slice(start, end);
    lineCount += 1;
    if (
      line.startsWith("diff --git ") ||
      line.startsWith("@@ ") ||
      line.startsWith("--- ") ||
      line.startsWith("+++ ")
    ) {
      hasHunk = true;
    } else if (line.startsWith("+") && !line.startsWith("+++")) {
      addCount += 1;
    } else if (line.startsWith("-") && !line.startsWith("---")) {
      delCount += 1;
    }
    if (hasHunk && (addCount > 0 || delCount > 0)) return true;
    if (nl === -1) break;
    start = nl + 1;
  }
  return addCount >= 2 && delCount >= 2 && lineCount <= 400;
}

export function highlightDiffText(rawCode: string): string {
  return rawCode
    .replace(/\r\n?/g, "\n")
    .split("\n")
    .map((line) => {
      const esc = escapeHtml(line);
      if (line.startsWith("diff --git ") || line.startsWith("index ") || line.startsWith("--- ") || line.startsWith("+++ ")) {
        return `<span class="diff-line diff-meta">${esc}</span>`;
      }
      if (line.startsWith("@@")) return `<span class="diff-line diff-hunk">${esc}</span>`;
      if (line.startsWith("+")) return `<span class="diff-line diff-add">${esc}</span>`;
      if (line.startsWith("-")) return `<span class="diff-line diff-del">${esc}</span>`;
      return `<span class="diff-line">${esc}</span>`;
    })
    .join("\n");
}

function tokenizeCode(
  rawCode: string,
  re: RegExp,
  classForGroup: (m: RegExpExecArray) => string | null,
): string {
  const chunks: string[] = [];
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(rawCode)) !== null) {
    if (m.index > last) chunks.push(escapeHtml(rawCode.slice(last, m.index)));
    const full = escapeHtml(m[0]);
    const cls = classForGroup(m);
    chunks.push(cls ? `<span class="${cls}">${full}</span>` : full);
    last = re.lastIndex;
  }
  if (last < rawCode.length) chunks.push(escapeHtml(rawCode.slice(last)));
  return chunks.join("");
}

const LANG_SPECS: Record<
  Exclude<HighlightLang, "plain" | "diff" | "json">,
  { re: RegExp; classes: readonly string[] }
> = {
  yaml: {
    re: /(#[^\n]*)|^(\s*[A-Za-z0-9_.-]+)(?=\s*[:=])|("(?:\\.|[^"\\])*"|'[^']*')|\b(true|false|null|yes|no)\b|(-?\b\d+(?:\.\d+)?\b)/gm,
    classes: ["tok-com", "tok-fn", "tok-str", "tok-kw", "tok-num"],
  },
  markup: {
    re: /(<!--[\s\S]*?-->)|(<\/?[A-Za-z][A-Za-z0-9:-]*)|("(?:\\.|[^"\\])*"|'[^']*')/g,
    classes: ["tok-com", "tok-kw", "tok-str"],
  },
  css: {
    re: /(\/\*[\s\S]*?\*\/)|("(?:\\.|[^"\\])*"|'[^']*')|(--[A-Za-z0-9_-]+)|(-?\b\d+(?:\.\d+)?(?:px|rem|em|%|vh|vw|ms|s|deg)?\b)/g,
    classes: ["tok-com", "tok-str", "tok-fn", "tok-num"],
  },
  sql: {
    re: /(--[^\n]*|\/\*[\s\S]*?\*\/)|('(?:''|[^'])*')|\b(SELECT|FROM|WHERE|JOIN|LEFT|RIGHT|INNER|OUTER|ON|GROUP|BY|ORDER|LIMIT|OFFSET|INSERT|INTO|VALUES|UPDATE|SET|DELETE|CREATE|TABLE|INDEX|ALTER|DROP|AS|AND|OR|NOT|NULL|IS|IN|EXISTS|DISTINCT|COUNT|SUM|AVG|MIN|MAX|CASE|WHEN|THEN|ELSE|END|UNION|ALL|WITH)\b|(-?\b\d+(?:\.\d+)?\b)/gi,
    classes: ["tok-com", "tok-str", "tok-kw", "tok-num"],
  },
  py: {
    re: /(#[^\n]*)|("""[\s\S]*?"""|'''[\s\S]*?'''|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')|\b(def|class|import|from|as|return|if|elif|else|for|while|in|not|and|or|is|None|True|False|try|except|finally|with|async|await|yield|lambda|pass|break|continue|raise)\b|(-?\b\d+(?:\.\d+)?\b)|\b([A-Za-z_]\w*)(?=\s*\()/g,
    classes: ["tok-com", "tok-str", "tok-kw", "tok-num", "tok-fn"],
  },
  sh: {
    re: /(#[^\n]*)|("(?:\\.|[^"\\])*"|'[^']*')|(\B--?[A-Za-z0-9_-]+)|(\b(?:if|then|else|elif|fi|for|in|do|done|while|case|esac|export|local|return|exit|set|cd|echo|curl|grep|rg|find|ls|cat|git|node|npm|python3?|bash|sh|zsh|rm|cp|mv|mkdir|chmod|sed|awk)\b)|(-?\b\d+(?:\.\d+)?\b)/g,
    classes: ["tok-com", "tok-str", "tok-flag", "tok-cmd", "tok-num"],
  },
  go: {
    re: /(\/\/[^\n]*|\/\*[\s\S]*?\*\/)|(`[^`]*`|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')|\b(package|import|func|return|if|else|for|range|switch|case|default|break|continue|type|struct|interface|map|chan|go|defer|select|var|const|nil|true|false|err)\b|(-?\b\d+(?:\.\d+)?\b)|\b([A-Za-z_]\w*)(?=\s*\()/g,
    classes: ["tok-com", "tok-str", "tok-kw", "tok-num", "tok-fn"],
  },
  rust: {
    re: /(\/\/[^\n]*|\/\*[\s\S]*?\*\/)|("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')|\b(fn|let|mut|const|pub|use|mod|struct|enum|impl|trait|for|while|loop|if|else|match|return|async|await|where|move|ref|self|Self|super|crate|Some|None|Ok|Err|true|false|as|in)\b|(-?\b\d+(?:\.\d+)?\b)|\b([A-Za-z_]\w*)(?=\s*!?\s*\()/g,
    classes: ["tok-com", "tok-str", "tok-kw", "tok-num", "tok-fn"],
  },
  js: {
    re: /(\/\/[^\n]*|\/\*[\s\S]*?\*\/)|(`(?:\\.|[^`\\])*`|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')|\b(const|let|var|function|return|if|else|for|of|in|while|switch|case|break|continue|try|catch|finally|throw|new|class|extends|import|export|from|as|async|await|type|interface|enum|implements|true|false|null|undefined|void|typeof)\b|(-?\b\d+(?:\.\d+)?\b)|\b([A-Za-z_$][\w$]*)(?=\s*\()/g,
    classes: ["tok-com", "tok-str", "tok-kw", "tok-num", "tok-fn"],
  },
};

export function highlightCodeBlock(rawCode: string, lang: string): string {
  const kind = normalizeHighlightLang(lang);
  if (kind === "plain") return escapeHtml(rawCode);
  if (kind === "diff") return highlightDiffText(rawCode);
  if (kind === "json") {
    const re =
      /("(?:\\.|[^"\\])*")(?=\s*:)|("(?:\\.|[^"\\])*")|\b(true|false|null)\b|(-?\b\d+(?:\.\d+)?(?:[eE][+-]?\d+)?\b)/g;
    return tokenizeCode(rawCode, re, (m) => {
      if (m[1]) return "tok-fn";
      if (m[2]) return "tok-str";
      if (m[3]) return "tok-kw";
      if (m[4]) return "tok-num";
      return null;
    });
  }
  const spec = LANG_SPECS[kind];
  spec.re.lastIndex = 0;
  return tokenizeCode(rawCode, spec.re, (m) => {
    for (let i = 0; i < spec.classes.length; i += 1) {
      if (m[i + 1]) return spec.classes[i];
    }
    return null;
  });
}

export function getToolVerb(toolName: string, status: "running" | "done" | "error"): string {
  const n = toolName.toLowerCase();
  if (n.startsWith("bash (no-ctx)")) return status === "running" ? "Running (no-ctx)" : "Ran (no-ctx)";
  if (n.includes("bash") || n.includes("shell") || n.includes("cmd") || n.includes("exec")) {
    return status === "running" ? "Running" : "Ran";
  }
  if (n === "edit" || n === "edit_file" || n === "str_replace" || n === "apply_patch" || n === "multi_edit") {
    return status === "running" ? "Editing" : "Edited";
  }
  if (n === "write" || n === "write_file" || n === "create_file") {
    return status === "running" ? "Writing" : "Wrote";
  }
  if (n === "read" || n === "read_file") {
    return status === "running" ? "Reading" : "Read";
  }
  if (n.includes("grep") || n.includes("search") || n.includes("find") || n.includes("glob")) {
    return status === "running" ? "Searching" : "Searched";
  }
  return toolName;
}

export function splitStableMarkdownPrefix(raw: string): { stable: string; tail: string } {
  if (!raw) return { stable: "", tail: "" };
  const lineRe = /[^\n]*\n|[^\n]+$/g;
  let openLen = 0;
  let lastSafeIdx = 0;
  let prevBlank = false;
  let match: RegExpExecArray | null;
  while ((match = lineRe.exec(raw)) !== null) {
    const full = match[0];
    const endsWithNl = full.endsWith("\n");
    const lineContent = endsWithNl ? full.slice(0, -1).replace(/\r$/, "") : full.replace(/\r$/, "");
    const lineEnd = lineRe.lastIndex;
    if (openLen === 0) {
      const openMatch = lineContent.match(/^(`{3,})([a-zA-Z0-9_-]*)\s*$/);
      if (openMatch) {
        openLen = openMatch[1].length;
        prevBlank = false;
        continue;
      }
      const isBlank = lineContent.trim().length === 0;
      if (isBlank && endsWithNl && !prevBlank) lastSafeIdx = lineEnd;
      prevBlank = isBlank;
    } else {
      const closeMatch = lineContent.match(/^(`{3,})\s*$/);
      if (closeMatch && closeMatch[1].length >= openLen && endsWithNl) {
        openLen = 0;
        lastSafeIdx = lineEnd;
        prevBlank = false;
      }
    }
  }
  if (lastSafeIdx <= 0) return { stable: "", tail: raw };
  return { stable: raw.slice(0, lastSafeIdx), tail: raw.slice(lastSafeIdx) };
}

export function renderPiMarkdown(raw: string): string {
  return orbitRenderSafeMarkdown(raw, {
    renderFence: (code, lang) => {
      const highlighted = highlightCodeBlock(code, lang);
      const header = `<div class="code-header"><span class="code-lang">${escapeHtml(lang || "text")}</span><button type="button" class="code-copy-btn">Copy</button></div>`;
      return `<div class="code-block">${header}<pre><code>${highlighted}</code></pre></div>`;
    },
  });
}

export function splitAgyContext(raw: string): { context: string | null; body: string } {
  const match = raw.match(/^\s*<agy_context>\s*([\s\S]*?)\s*<\/agy_context>\s*([\s\S]*)$/);
  if (!match) return { context: null, body: raw };
  return { context: match[1].trim() || null, body: match[2].trim() };
}

export function parseHandoffArgs(rest: string): { mode: "latest" | "all"; clear: boolean; note: string } {
  const trimmed = rest.trim();
  if (!trimmed) return { mode: "latest", clear: false, note: "" };
  const firstSpace = trimmed.indexOf(" ");
  const first = (firstSpace >= 0 ? trimmed.slice(0, firstSpace) : trimmed).toLowerCase();
  const tail = firstSpace >= 0 ? trimmed.slice(firstSpace + 1).trim() : "";
  if (first === "all") return { mode: "all", clear: false, note: tail };
  if (first === "clear") return { mode: "latest", clear: true, note: tail };
  return { mode: "latest", clear: false, note: trimmed };
}

const THINKING_LABEL_MAP: Record<string, string> = {
  off: "Off",
  minimal: "Minimal",
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra High",
  max: "Max",
};

export function formatThinkingLabel(level?: string): string {
  if (!level) return "";
  return THINKING_LABEL_MAP[level.toLowerCase()] || level;
}

const TOOL_FILE_PATH_KEYS = ["path", "Path", "file_path", "filePath", "file"] as const;

export function extractToolFilePath(args: unknown): string | null {
  if (!args || typeof args !== "object") return null;
  const obj = args as Record<string, unknown>;
  for (const key of TOOL_FILE_PATH_KEYS) {
    const val = obj[key];
    if (typeof val === "string") {
      const trimmed = val.trim();
      if (trimmed && !/^[a-zA-Z][a-zA-Z0-9+.-]*:\/\//.test(trimmed)) return trimmed;
    }
  }
  return null;
}

export function resolvePosixPath(baseDir: string, rawPath: string): string {
  const input = rawPath.trim();
  if (!input) return baseDir;
  const joined = input.startsWith("/") ? input : `${baseDir.replace(/\/+$/, "")}/${input}`;
  const isAbs = joined.startsWith("/");
  const resolved: string[] = [];
  for (const seg of joined.split("/")) {
    if (!seg || seg === ".") continue;
    if (seg === "..") {
      if (resolved.length > 0 && resolved[resolved.length - 1] !== "..") resolved.pop();
      else if (!isAbs) resolved.push("..");
      continue;
    }
    resolved.push(seg);
  }
  const out = resolved.join("/");
  return isAbs ? `/${out}` : out || ".";
}

export function extractLatestAssistantText(
  items: ReadonlyArray<Pick<ChatItem, "kind" | "blocks" | "errorMessage">>,
): string {
  for (let i = items.length - 1; i >= 0; i -= 1) {
    const it = items[i];
    if (it.kind !== "assistant") continue;
    const txt = (it.blocks || [])
      .filter((b) => b.type === "text" && b.text?.trim())
      .map((b) => b.text)
      .join("\n")
      .trim();
    if (txt) return txt;
    if (it.errorMessage) return `Error: ${it.errorMessage}`;
  }
  return "";
}

export function formatDuration(ms?: number): string {
  return formatDurationMs(ms, "");
}

export function formatTokens(n?: number): string {
  if (!n || !Number.isFinite(n)) return "0";
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
  return String(Math.round(n));
}

export function formatElapsed(startedAt: number): string {
  const sec = Math.max(0, Math.floor((Date.now() - startedAt) / 1000));
  if (sec < 60) return `${sec}s`;
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${m}m ${String(s).padStart(2, "0")}s`;
}

export function summarizeToolArgs(args: unknown): string {
  if (!args) return "";
  if (typeof args === "string") return args.replace(/\s+/g, " ").slice(0, 80);
  if (typeof args !== "object") return String(args);
  const obj = args as Record<string, unknown>;
  for (const key of ["command", "CommandLine", "path", "Path", "file_path", "query", "pattern"]) {
    if (typeof obj[key] === "string" && obj[key]) {
      return String(obj[key]).replace(/\s+/g, " ").slice(0, 90);
    }
  }
  try {
    return JSON.stringify(obj).slice(0, 90);
  } catch {
    return "";
  }
}

export function shortModelLabel(full: string | undefined, catalog: ModelInfo[]): string {
  if (!full) return "default";
  const match = catalog.find((m) => m.fullId === full);
  if (match?.name) return match.name;
  const idx = full.indexOf("/");
  return idx >= 0 ? full.slice(idx + 1) : full;
}

export function getModelDisplayLabel(m: ModelInfo): string {
  return m.name || m.id;
}
