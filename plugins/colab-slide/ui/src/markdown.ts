/**
 * Lightweight Python highlighter delegating XSS-safe Markdown parsing to `@agy-orbit/ui`.
 */

import { escapeHtml, renderSafeMarkdown } from "@agy-orbit/ui";

const PY_KEYWORDS = new Set([
  "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
  "elif", "else", "except", "False", "finally", "for", "from", "global", "if", "import",
  "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return",
  "True", "try", "while", "with", "yield",
]);

const PY_TOKEN_RE = /(#.*$|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\b\d+(?:\.\d+)?\b|\b[A-Za-z_][A-Za-z0-9_]*\b)/gm;

const highlightCache = new Map<string, string>();
const MAX_CACHE = 160;

export { escapeHtml as escHtml };

export function highlightCode(raw: string): string {
  if (!raw) return "";
  const hit = highlightCache.get(raw);
  if (hit !== undefined) return hit;

  let out = "";
  let last = 0;
  PY_TOKEN_RE.lastIndex = 0;
  for (let m = PY_TOKEN_RE.exec(raw); m !== null; m = PY_TOKEN_RE.exec(raw)) {
    if (m.index > last) out += escapeHtml(raw.slice(last, m.index));
    const tok = m[0];
    const safe = escapeHtml(tok);
    if (tok.startsWith("#")) out += `<span class="tok-com">${safe}</span>`;
    else if (tok.startsWith('"') || tok.startsWith("'")) out += `<span class="tok-str">${safe}</span>`;
    else if (/^\d/.test(tok)) out += `<span class="tok-num">${safe}</span>`;
    else if (PY_KEYWORDS.has(tok)) out += `<span class="tok-kw">${safe}</span>`;
    else if (raw[PY_TOKEN_RE.lastIndex] === "(") out += `<span class="tok-fn">${safe}</span>`;
    else out += safe;
    last = PY_TOKEN_RE.lastIndex;
  }
  if (last < raw.length) out += escapeHtml(raw.slice(last));

  if (highlightCache.size >= MAX_CACHE) {
    const first = highlightCache.keys().next().value;
    if (first !== undefined) highlightCache.delete(first);
  }
  highlightCache.set(raw, out);
  return out;
}

export function renderMarkdown(src: string): string {
  return renderSafeMarkdown(src, {
    allowHashLinks: true,
    linkClass: "",
    headingClass: () => "",
    hrHtml: "<hr/>",
    quoteClass: "",
    listClass: "",
    tableWrapClass: "",
    tableClass: "",
    emptyHtml: '<p class="md-empty">Empty markdown cell</p>',
    renderFence: (code, lang) => {
      const l = lang.toLowerCase();
      const html = l === "py" || l === "python" ? highlightCode(code) : escapeHtml(code);
      return `<pre class="md-pre"><code>${html}</code></pre>`;
    },
  });
}
