/**
 * Zero-dependency XSS-safe mini-Markdown renderer and lightweight Python/Bash highlighter.
 * Math formulas remain raw monospace text (no KaTeX bloat).
 */

const PY_KEYWORDS = new Set([
  "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
  "elif", "else", "except", "False", "finally", "for", "from", "global", "if", "import",
  "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return",
  "True", "try", "while", "with", "yield",
]);

const PY_TOKEN_RE = /(#.*$|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\b\d+(?:\.\d+)?\b|\b[A-Za-z_][A-Za-z0-9_]*\b)/gm;

const highlightCache = new Map<string, string>();
const MAX_CACHE = 160;

export function escHtml(raw: unknown): string {
  return String(raw ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export function highlightCode(raw: string): string {
  if (!raw) return "";
  const hit = highlightCache.get(raw);
  if (hit !== undefined) return hit;

  let out = "";
  let last = 0;
  PY_TOKEN_RE.lastIndex = 0;
  for (let m = PY_TOKEN_RE.exec(raw); m !== null; m = PY_TOKEN_RE.exec(raw)) {
    if (m.index > last) out += escHtml(raw.slice(last, m.index));
    const tok = m[0];
    const safe = escHtml(tok);
    if (tok.startsWith("#")) out += `<span class="tok-com">${safe}</span>`;
    else if (tok.startsWith('"') || tok.startsWith("'")) out += `<span class="tok-str">${safe}</span>`;
    else if (/^\d/.test(tok)) out += `<span class="tok-num">${safe}</span>`;
    else if (PY_KEYWORDS.has(tok)) out += `<span class="tok-kw">${safe}</span>`;
    else if (raw[PY_TOKEN_RE.lastIndex] === "(") out += `<span class="tok-fn">${safe}</span>`;
    else out += safe;
    last = PY_TOKEN_RE.lastIndex;
  }
  if (last < raw.length) out += escHtml(raw.slice(last));

  if (highlightCache.size >= MAX_CACHE) {
    const first = highlightCache.keys().next().value;
    if (first !== undefined) highlightCache.delete(first);
  }
  highlightCache.set(raw, out);
  return out;
}

function safeHref(url: string): string | null {
  const trimmed = url.trim();
  if (/^(https?:|mailto:|#)/i.test(trimmed)) return trimmed;
  return null;
}

function renderInline(raw: string): string {
  let s = escHtml(raw);
  const codes: string[] = [];
  s = s.replace(/`([^`]+)`/g, (_m, c: string) => {
    const idx = codes.push(`<code>${c}</code>`) - 1;
    return `\u0000${idx}\u0000`;
  });
  s = s.replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_m, label: string, url: string) => {
    const ok = safeHref(url.replace(/&amp;/g, "&"));
    return ok ? `<a href="${escHtml(ok)}" target="_blank" rel="noopener noreferrer">${label}</a>` : label;
  });
  s = s.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
  s = s.replace(/\*([^*]+)\*/g, "<em>$1</em>");
  s = s.replace(/\u0000(\d+)\u0000/g, (_m, idx: string) => codes[Number(idx)] || "");
  return s;
}

export function renderMarkdown(src: string): string {
  if (!src.trim()) return '<p class="md-empty">Empty markdown cell</p>';
  const lines = src.replace(/\r\n/g, "\n").split("\n");
  const out: string[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];
    const fence = line.match(/^```([A-Za-z0-9_-]*)\s*$/);
    if (fence) {
      const lang = fence[1].toLowerCase();
      const buf: string[] = [];
      i += 1;
      while (i < lines.length && !/^```\s*$/.test(lines[i])) {
        buf.push(lines[i]);
        i += 1;
      }
      i += 1;
      const body = buf.join("\n");
      const html = lang === "py" || lang === "python" ? highlightCode(body) : escHtml(body);
      out.push(`<pre class="md-pre"><code>${html}</code></pre>`);
      continue;
    }
    const h = line.match(/^(#{1,4})\s+(.+)$/);
    if (h) {
      const lvl = h[1].length;
      out.push(`<h${lvl}>${renderInline(h[2])}</h${lvl}>`);
      i += 1;
      continue;
    }
    if (line.startsWith(">")) {
      const buf: string[] = [];
      while (i < lines.length && lines[i].startsWith(">")) {
        buf.push(lines[i].replace(/^>\s?/, ""));
        i += 1;
      }
      out.push(`<blockquote>${buf.map(renderInline).join("<br/>")}</blockquote>`);
      continue;
    }
    if (line.includes("|") && i + 1 < lines.length && /^\|?[\s:-]+\|[\s|:-]*$/.test(lines[i + 1])) {
      const splitRow = (r: string) =>
        r.replace(/^\||\|$/g, "").split("|").map((c) => renderInline(c.trim()));
      const headers = splitRow(line);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].includes("|") && lines[i].trim()) {
        rows.push(splitRow(lines[i]));
        i += 1;
      }
      out.push(
        `<table><thead><tr>${headers.map((c) => `<th>${c}</th>`).join("")}</tr></thead><tbody>${rows
          .map((r) => `<tr>${r.map((c) => `<td>${c}</td>`).join("")}</tr>`)
          .join("")}</tbody></table>`,
      );
      continue;
    }
    if (/^\s*[-*]\s+/.test(line)) {
      const items: string[] = [];
      while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
        items.push(`<li>${renderInline(lines[i].replace(/^\s*[-*]\s+/, ""))}</li>`);
        i += 1;
      }
      out.push(`<ul>${items.join("")}</ul>`);
      continue;
    }
    if (/^\s*\d+\.\s+/.test(line)) {
      const items: string[] = [];
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        items.push(`<li>${renderInline(lines[i].replace(/^\s*\d+\.\s+/, ""))}</li>`);
        i += 1;
      }
      out.push(`<ol>${items.join("")}</ol>`);
      continue;
    }
    if (/^---+$/.test(line.trim())) {
      out.push("<hr/>");
      i += 1;
      continue;
    }
    if (!line.trim()) {
      i += 1;
      continue;
    }
    const para: string[] = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !/^(#{1,4}\s|```|>|\s*[-*]\s+|\s*\d+\.\s+|---+$)/.test(lines[i])
    ) {
      para.push(lines[i]);
      i += 1;
    }
    out.push(`<p>${para.map(renderInline).join("<br/>")}</p>`);
  }
  return out.join("");
}
