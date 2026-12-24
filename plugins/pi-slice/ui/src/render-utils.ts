import type { ChatItem, ModelInfo } from "./types";

export function escapeHtml(str: string): string {
  return str
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function sanitizeLinkUrl(rawUrl: string): string | null {
  const unescaped = rawUrl.replace(/&amp;/g, "&").trim();
  if (/^(https?:\/\/|mailto:)/i.test(unescaped)) {
    return unescaped;
  }
  return null;
}

export function linkifyPlainText(escapedText: string): string {
  return escapedText.replace(/https?:\/\/[^\s<>"')\]\u3000-\u303f\uff00-\uffef]+/g, (rawUrl) => {
    let url = rawUrl;
    let suffix = "";
    while (/[.,;:!?)]$/.test(url)) {
      suffix = url.slice(-1) + suffix;
      url = url.slice(0, -1);
    }
    if (!url) return rawUrl;
    const safeHref = sanitizeLinkUrl(url);
    if (!safeHref) return rawUrl;
    return `<a class="md-link" href="${escapeHtml(safeHref)}" target="_blank" rel="noopener noreferrer">${url}</a>${suffix}`;
  });
}

function formatInlinePlainSegment(escapedSegment: string): string {
  const linkRe = /\[([^\]]+)\]\(([^)\s]+)\)/g;
  const out: string[] = [];
  let last = 0;
  let match: RegExpExecArray | null;

  const formatText = (txt: string) =>
    linkifyPlainText(txt)
      .replace(/~~([^~]+)~~/g, "<del>$1</del>")
      .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
      .replace(/(^|[^*\w])\*([^*\n]+)\*(?!\w|\*)/g, "$1<em>$2</em>")
      .replace(/(^|[^\w])_([^_\n]+)_(?!\w)/g, "$1<em>$2</em>");

  while ((match = linkRe.exec(escapedSegment)) !== null) {
    if (match.index > last) out.push(formatText(escapedSegment.slice(last, match.index)));
    const label = match[1];
    const safeHref = sanitizeLinkUrl(match[2]);
    if (safeHref) {
      const formattedLabel = label
        .replace(/~~([^~]+)~~/g, "<del>$1</del>")
        .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
        .replace(/(^|[^*\w])\*([^*\n]+)\*(?!\w|\*)/g, "$1<em>$2</em>");
      out.push(
        `<a class="md-link" href="${escapeHtml(safeHref)}" target="_blank" rel="noopener noreferrer">${formattedLabel}</a>`,
      );
    } else {
      out.push(match[0]);
    }
    last = linkRe.lastIndex;
  }
  if (last < escapedSegment.length) out.push(formatText(escapedSegment.slice(last)));
  return out.join("");
}

export function renderInlineMarkdown(escapedLine: string): string {
  const codeRe = /`([^`]+)`/g;
  const parts: string[] = [];
  let last = 0;
  let match: RegExpExecArray | null;
  while ((match = codeRe.exec(escapedLine)) !== null) {
    if (match.index > last) parts.push(formatInlinePlainSegment(escapedLine.slice(last, match.index)));
    parts.push(`<code>${match[1]}</code>`);
    last = codeRe.lastIndex;
  }
  if (last < escapedLine.length) parts.push(formatInlinePlainSegment(escapedLine.slice(last)));
  return parts.join("");
}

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

interface FenceBlock {
  lang: string;
  code: string;
  closed: boolean;
}

function parseMarkdownSegments(raw: string): Array<{ type: "text"; text: string } | ({ type: "fence" } & FenceBlock)> {
  const normalized = raw.replace(/\r\n?/g, "\n");
  const lines = normalized.split("\n");
  const segments: Array<{ type: "text"; text: string } | ({ type: "fence" } & FenceBlock)> = [];
  let textBuf: string[] = [];
  let openLen = 0;
  let openLang = "";
  let codeBuf: string[] = [];
  const flushText = () => {
    if (textBuf.length > 0) {
      segments.push({ type: "text", text: textBuf.join("\n") });
      textBuf = [];
    }
  };
  for (const line of lines) {
    if (openLen === 0) {
      const openMatch = line.match(/^(`{3,})([a-zA-Z0-9_-]*)\s*$/);
      if (openMatch) {
        flushText();
        openLen = openMatch[1].length;
        openLang = openMatch[2] || "";
        codeBuf = [];
        continue;
      }
      textBuf.push(line);
    } else {
      const closeMatch = line.match(/^(`{3,})\s*$/);
      if (closeMatch && closeMatch[1].length >= openLen) {
        segments.push({ type: "fence", lang: openLang, code: codeBuf.join("\n"), closed: true });
        openLen = 0;
        openLang = "";
        codeBuf = [];
        continue;
      }
      codeBuf.push(line);
    }
  }
  if (openLen > 0) segments.push({ type: "fence", lang: openLang, code: codeBuf.join("\n"), closed: false });
  else flushText();
  return segments;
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

function splitTableCells(line: string): string[] {
  let trimmed = line.trim();
  if (trimmed.startsWith("|")) trimmed = trimmed.slice(1);
  if (trimmed.endsWith("|")) trimmed = trimmed.slice(0, -1);
  const cells: string[] = [];
  let cur = "";
  for (let i = 0; i < trimmed.length; i += 1) {
    if (trimmed[i] === "\\" && trimmed[i + 1] === "|") {
      cur += "|";
      i += 1;
      continue;
    }
    if (trimmed[i] === "|") {
      cells.push(cur.trim());
      cur = "";
      continue;
    }
    cur += trimmed[i];
  }
  cells.push(cur.trim());
  return cells;
}

function isTableSeparatorLine(line: string): boolean {
  return (
    /^\s*\|?\s*:?-{3,}:?\s*(?:\|\s*:?-{3,}:?\s*)+\|?\s*$/.test(line) ||
    /^\s*\|\s*:?-{3,}:?\s*\|\s*$/.test(line)
  );
}

function parseTableAlignments(sepLine: string): Array<"left" | "center" | "right" | null> {
  return splitTableCells(sepLine).map((cell) => {
    const left = cell.startsWith(":");
    const right = cell.endsWith(":");
    if (left && right) return "center";
    if (right) return "right";
    if (left) return "left";
    return null;
  });
}

function renderListRun(lines: string[], startIndex: number): { html: string; nextIndex: number } {
  const parseItem = (line: string) => {
    const ul = line.match(/^(\s*)[-*]\s+(.*)$/);
    if (ul) {
      const indent = ul[1].replace(/\t/g, "  ").length;
      const body = ul[2];
      const task = body.match(/^\[([ xX])\]\s+(.*)$/);
      return {
        indent,
        tag: "ul" as const,
        body: task ? task[2] : body,
        task: task ? task[1].toLowerCase() === "x" : null,
      };
    }
    const ol = line.match(/^(\s*)\d+\.\s+(.*)$/);
    if (ol) {
      return {
        indent: ol[1].replace(/\t/g, "  ").length,
        tag: "ol" as const,
        body: ol[2],
        task: null,
      };
    }
    return null;
  };
  let i = startIndex;
  const first = parseItem(lines[i]);
  if (!first) return { html: "", nextIndex: i };
  const buildLevel = (baseIndent: number, listTag: "ul" | "ol"): string => {
    const items: string[] = [];
    while (i < lines.length) {
      const parsed = parseItem(lines[i]);
      if (!parsed || parsed.indent < baseIndent) break;
      if (parsed.indent === baseIndent && parsed.tag !== listTag) break;
      if (parsed.indent > baseIndent) {
        const nested = buildLevel(parsed.indent, parsed.tag);
        if (items.length > 0) items[items.length - 1] = items[items.length - 1].replace(/<\/li>$/, `${nested}</li>`);
        else items.push(`<li>${nested}</li>`);
        continue;
      }
      const contentHtml =
        parsed.task !== null
          ? `<span class="md-task-box${parsed.task ? " checked" : ""}" aria-hidden="true">${parsed.task ? "✓" : ""}</span><span>${renderInlineMarkdown(escapeHtml(parsed.body))}</span>`
          : renderInlineMarkdown(escapeHtml(parsed.body));
      items.push(`<li${parsed.task !== null ? ' class="md-task-item"' : ""}>${contentHtml}</li>`);
      i += 1;
      if (i < lines.length) {
        const peek = parseItem(lines[i]);
        if (peek && peek.indent > baseIndent) {
          const nested = buildLevel(peek.indent, peek.tag);
          items[items.length - 1] = items[items.length - 1].replace(/<\/li>$/, `${nested}</li>`);
        }
      }
    }
    return `<${listTag} class="md-list">${items.join("")}</${listTag}>`;
  };
  return { html: buildLevel(first.indent, first.tag), nextIndex: i };
}

export function renderSafeMarkdown(raw: string): string {
  if (!raw) return "";
  const parts: string[] = [];
  const isHr = (line: string) => /^(?:---+|\*\*\*+|___+)\s*$/.test(line.trim());
  const isListLine = (line: string) => /^\s*(?:[-*]|\d+\.)\s+/.test(line);

  const pushText = (chunk: string) => {
    const blocks = chunk.split(/\n{2,}/);
    for (const block of blocks) {
      if (!block.trim()) continue;
      const lines = block.replace(/^\n+|\n+$/g, "").split("\n");
      let i = 0;
      while (i < lines.length) {
        const line = lines[i];
        if (!line.trim()) {
          i += 1;
          continue;
        }
        if (isHr(line)) {
          parts.push('<hr class="md-hr" />');
          i += 1;
          continue;
        }
        const heading = line.match(/^(#{1,6})\s+(.+)$/);
        if (heading) {
          const lvl = heading[1].length;
          parts.push(
            `<h${lvl} class="md-heading md-h${lvl}">${renderInlineMarkdown(escapeHtml(heading[2]))}</h${lvl}>`,
          );
          i += 1;
          continue;
        }
        if (line.includes("|") && i + 1 < lines.length && isTableSeparatorLine(lines[i + 1])) {
          const headers = splitTableCells(line);
          const aligns = parseTableAlignments(lines[i + 1]);
          i += 2;
          const bodyRows: string[][] = [];
          while (i < lines.length && lines[i].trim() && lines[i].includes("|")) {
            bodyRows.push(splitTableCells(lines[i]));
            i += 1;
          }
          const thHtml = headers
            .map((h, idx) => {
              const style = aligns[idx] ? ` style="text-align:${aligns[idx]}"` : "";
              return `<th${style}>${renderInlineMarkdown(escapeHtml(h))}</th>`;
            })
            .join("");
          const trHtml = bodyRows
            .map((row) => {
              const tds = headers
                .map((_, idx) => {
                  const style = aligns[idx] ? ` style="text-align:${aligns[idx]}"` : "";
                  return `<td${style}>${renderInlineMarkdown(escapeHtml(row[idx] ?? ""))}</td>`;
                })
                .join("");
              return `<tr>${tds}</tr>`;
            })
            .join("");
          parts.push(
            `<div class="md-table-wrap"><table class="md-table"><thead><tr>${thHtml}</tr></thead>${trHtml ? `<tbody>${trHtml}</tbody>` : ""}</table></div>`,
          );
          continue;
        }
        if (isListLine(line)) {
          const { html, nextIndex } = renderListRun(lines, i);
          if (html) parts.push(html);
          i = nextIndex;
          continue;
        }
        if (/^\s*>\s?/.test(line)) {
          const qLines: string[] = [];
          while (i < lines.length && /^\s*>\s?/.test(lines[i])) {
            qLines.push(renderInlineMarkdown(escapeHtml(lines[i].replace(/^\s*>\s?/, ""))));
            i += 1;
          }
          parts.push(`<blockquote class="md-quote">${qLines.join("<br />")}</blockquote>`);
          continue;
        }
        const pLines: string[] = [];
        while (
          i < lines.length &&
          lines[i].trim() &&
          !isHr(lines[i]) &&
          !/^(#{1,6})\s+/.test(lines[i]) &&
          !isListLine(lines[i]) &&
          !/^\s*>\s?/.test(lines[i]) &&
          !(lines[i].includes("|") && i + 1 < lines.length && isTableSeparatorLine(lines[i + 1]))
        ) {
          pLines.push(renderInlineMarkdown(escapeHtml(lines[i])));
          i += 1;
        }
        if (pLines.length > 0) parts.push(`<p>${pLines.join("<br />")}</p>`);
      }
    }
  };

  for (const seg of parseMarkdownSegments(raw)) {
    if (seg.type === "text") {
      pushText(seg.text);
    } else {
      const lang = seg.lang.trim();
      const highlighted = highlightCodeBlock(seg.code.replace(/\n$/, ""), lang);
      const header = `<div class="code-header"><span class="code-lang">${escapeHtml(lang || "text")}</span><button type="button" class="code-copy-btn">Copy</button></div>`;
      parts.push(`<div class="code-block">${header}<pre><code>${highlighted}</code></pre></div>`);
    }
  }
  return parts.join("");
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
  if (ms === undefined || !Number.isFinite(ms)) return "";
  if (ms < 1000) return `${Math.round(ms)}ms`;
  return `${(ms / 1000).toFixed(1)}s`;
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

export function formatClockTime(ts: number): string {
  const d = new Date(ts);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}:${String(d.getSeconds()).padStart(2, "0")}`;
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

export async function copyTextToClipboard(text: string): Promise<boolean> {
  if (!text) return false;
  if (navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Fall through to execCommand fallback.
    }
  }
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    ta.remove();
    return ok;
  } catch {
    return false;
  }
}
