/**
 * Full-fidelity Pi Slice multi-language 8-token syntax highlighter & Markdown renderer.
 * Supports Python, Shell/Bash (!shell / %%bash), JSON, YAML/TOML, SQL, Diff, JS/TS/Rust/C, CSS, HTML.
 */

import { escapeHtml, renderSafeMarkdown } from "./kit";

const MAX_HIGHLIGHT_LEN = 40_000;
const MAX_CACHE = 180;
const highlightCache = new Map<string, string>();

export { escapeHtml as escHtml };

function wrap(cls: string, raw: string): string {
  return `<span class="tok-${cls}">${escapeHtml(raw)}</span>`;
}

function isIdentStart(ch: number): boolean {
  return (ch >= 65 && ch <= 90) || (ch >= 97 && ch <= 122) || ch === 95 || ch === 36;
}

function isIdentPart(ch: number): boolean {
  return isIdentStart(ch) || (ch >= 48 && ch <= 57);
}

function isDigit(ch: number): boolean {
  return ch >= 48 && ch <= 57;
}

function isUpper(ch: number): boolean {
  return ch >= 65 && ch <= 90;
}

function isHexDigit(ch: number): boolean {
  return isDigit(ch) || (ch >= 65 && ch <= 70) || (ch >= 97 && ch <= 102);
}

function scanQuoted(code: string, start: number, quote: string): number {
  let i = start + 1;
  const n = code.length;
  while (i < n) {
    const c = code[i];
    if (c === "\\") {
      i += 2;
      continue;
    }
    if (c === quote) return i + 1;
    if (quote !== "`" && c === "\n") return i;
    i += 1;
  }
  return n;
}

function scanNumber(code: string, start: number): number {
  const n = code.length;
  let i = start;
  if (code[i] === "0" && i + 1 < n) {
    const next = code[i + 1];
    if (next === "x" || next === "X" || next === "b" || next === "B" || next === "o" || next === "O") {
      i += 2;
      while (i < n && (isHexDigit(code.charCodeAt(i)) || code[i] === "_")) i += 1;
      return i;
    }
  }
  while (i < n && (isDigit(code.charCodeAt(i)) || code[i] === "_")) i += 1;
  if (i < n && code[i] === "." && i + 1 < n && isDigit(code.charCodeAt(i + 1))) {
    i += 1;
    while (i < n && (isDigit(code.charCodeAt(i)) || code[i] === "_")) i += 1;
  }
  if (i < n && (code[i] === "e" || code[i] === "E")) {
    let j = i + 1;
    if (j < n && (code[j] === "+" || code[j] === "-")) j += 1;
    if (j < n && isDigit(code.charCodeAt(j))) {
      i = j;
      while (i < n && isDigit(code.charCodeAt(i))) i += 1;
    }
  }
  return i;
}

const PY_KEYWORDS = new Set([
  "False", "None", "True", "and", "as", "assert", "async", "await", "break",
  "class", "continue", "def", "del", "elif", "else", "except", "finally", "for",
  "from", "global", "if", "import", "in", "is", "lambda", "match", "case",
  "nonlocal", "not", "or", "pass", "raise", "return", "try", "while", "with",
  "yield", "self", "cls",
]);

const PY_TYPES = new Set([
  "int", "float", "str", "bool", "bytes", "list", "dict", "set", "tuple",
  "object", "type", "Any", "Optional", "Union", "List", "Dict", "Tuple", "Set",
  "Callable", "Iterable", "Sequence", "Mapping", "Exception", "Tensor", "DataFrame",
]);

function highlightPython(code: string): string {
  const n = code.length;
  let i = 0;
  let out = "";
  while (i < n) {
    const ch = code[i];
    if ((ch === "!" || ch === "%") && (i === 0 || code[i - 1] === "\n")) {
      let j = code.indexOf("\n", i + 1);
      if (j < 0) j = n;
      const line = code.slice(i, j);
      if (line.startsWith("%")) {
        const sp = line.search(/\s/);
        if (sp > 0) {
          out += wrap("attr", line.slice(0, sp)) + highlightShell(line.slice(sp));
        } else {
          out += wrap("attr", line);
        }
      } else {
        out += wrap("op", "!") + highlightShell(line.slice(1));
      }
      i = j;
      continue;
    }
    if (ch === "#") {
      let j = code.indexOf("\n", i + 1);
      if (j < 0) j = n;
      out += wrap("cmt", code.slice(i, j));
      i = j;
      continue;
    }
    if (ch === '"' || ch === "'") {
      if (code.slice(i, i + 3) === ch.repeat(3)) {
        const close = code.indexOf(ch.repeat(3), i + 3);
        const end = close < 0 ? n : close + 3;
        out += wrap("str", code.slice(i, end));
        i = end;
        continue;
      }
      const end = scanQuoted(code, i, ch);
      out += wrap("str", code.slice(i, end));
      i = end;
      continue;
    }
    if (ch === "@" && i + 1 < n && isIdentStart(code.charCodeAt(i + 1))) {
      let j = i + 2;
      while (j < n && (isIdentPart(code.charCodeAt(j)) || code[j] === ".")) j += 1;
      out += wrap("attr", code.slice(i, j));
      i = j;
      continue;
    }
    if (isDigit(code.charCodeAt(i))) {
      const end = scanNumber(code, i);
      out += wrap("num", code.slice(i, end));
      i = end;
      continue;
    }
    if (isIdentStart(code.charCodeAt(i))) {
      let j = i + 1;
      while (j < n && isIdentPart(code.charCodeAt(j))) j += 1;
      const word = code.slice(i, j);
      if (PY_KEYWORDS.has(word)) {
        out += wrap("kw", word);
      } else if (PY_TYPES.has(word) || (isUpper(word.charCodeAt(0)) && word.length > 1)) {
        out += wrap("type", word);
      } else if (code[j] === "(") {
        out += wrap("func", word);
      } else {
        out += escapeHtml(word);
      }
      i = j;
      continue;
    }
    if ("=+-*/%!&|<>?:".includes(ch)) {
      out += wrap("op", ch);
      i += 1;
      continue;
    }
    out += escapeHtml(ch);
    i += 1;
  }
  return out;
}

const SHELL_KEYWORDS = new Set([
  "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done",
  "case", "esac", "in", "function", "select", "return", "exit", "export",
  "local", "readonly", "unset", "source", "eval", "exec", "set", "shift",
  "trap", "cd", "echo", "printf", "read", "test", "true", "false",
]);

function highlightShell(code: string): string {
  const n = code.length;
  let i = 0;
  let out = "";
  while (i < n) {
    const ch = code[i];
    if (ch === "#" && (i === 0 || code[i - 1] === " " || code[i - 1] === "\t" || code[i - 1] === "\n" || code[i - 1] === ";")) {
      let j = code.indexOf("\n", i + 1);
      if (j < 0) j = n;
      out += wrap("cmt", code.slice(i, j));
      i = j;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      const end = scanQuoted(code, i, ch);
      out += wrap("str", code.slice(i, end));
      i = end;
      continue;
    }
    if (ch === "$") {
      let j = i + 1;
      if (code[j] === "{") {
        const close = code.indexOf("}", j + 1);
        j = close < 0 ? n : close + 1;
      } else if (j < n && (isIdentStart(code.charCodeAt(j)) || isDigit(code.charCodeAt(j)) || "?@*#$!".includes(code[j]))) {
        j += 1;
        while (j < n && isIdentPart(code.charCodeAt(j))) j += 1;
      }
      if (j > i + 1) {
        out += wrap("attr", code.slice(i, j));
        i = j;
        continue;
      }
    }
    if (ch === "-" && (i === 0 || code[i - 1] === " " || code[i - 1] === "\t") && i + 1 < n && (code[i + 1] === "-" || isIdentStart(code.charCodeAt(i + 1)))) {
      let j = i + 1;
      while (j < n && (isIdentPart(code.charCodeAt(j)) || code[j] === "-")) j += 1;
      out += wrap("func", code.slice(i, j));
      i = j;
      continue;
    }
    if (isDigit(code.charCodeAt(i))) {
      const end = scanNumber(code, i);
      out += wrap("num", code.slice(i, end));
      i = end;
      continue;
    }
    if (isIdentStart(code.charCodeAt(i))) {
      let j = i + 1;
      while (j < n && isIdentPart(code.charCodeAt(j))) j += 1;
      const word = code.slice(i, j);
      out += SHELL_KEYWORDS.has(word) ? wrap("kw", word) : escapeHtml(word);
      i = j;
      continue;
    }
    out += escapeHtml(ch);
    i += 1;
  }
  return out;
}

function highlightJson(code: string): string {
  const n = code.length;
  let i = 0;
  let out = "";
  while (i < n) {
    const ch = code[i];
    if (ch === "/" && code[i + 1] === "/") {
      let j = code.indexOf("\n", i + 2);
      if (j < 0) j = n;
      out += wrap("cmt", code.slice(i, j));
      i = j;
      continue;
    }
    if (ch === '"') {
      const end = scanQuoted(code, i, '"');
      let k = end;
      while (k < n && (code[k] === " " || code[k] === "\t")) k += 1;
      out += wrap(code[k] === ":" ? "attr" : "str", code.slice(i, end));
      i = end;
      continue;
    }
    if ((ch === "-" && i + 1 < n && isDigit(code.charCodeAt(i + 1))) || isDigit(code.charCodeAt(i))) {
      const start = i;
      if (ch === "-") i += 1;
      const end = scanNumber(code, i);
      out += wrap("num", code.slice(start, end));
      i = end;
      continue;
    }
    if (isIdentStart(code.charCodeAt(i))) {
      let j = i + 1;
      while (j < n && isIdentPart(code.charCodeAt(j))) j += 1;
      const word = code.slice(i, j);
      out += word === "true" || word === "false" || word === "null" ? wrap("kw", word) : escapeHtml(word);
      i = j;
      continue;
    }
    out += escapeHtml(ch);
    i += 1;
  }
  return out;
}

function highlightDiff(code: string): string {
  return code
    .split("\n")
    .map((line) => {
      if (line.startsWith("@@")) return wrap("func", line);
      if (line.startsWith("diff ") || line.startsWith("index ") || line.startsWith("--- ") || line.startsWith("+++ ")) {
        return wrap("cmt", line);
      }
      if (line.startsWith("+")) return wrap("str", line);
      if (line.startsWith("-")) return wrap("attr", line);
      return escapeHtml(line);
    })
    .join("\n");
}

const C_LIKE_KEYWORDS = new Set([
  "as", "async", "await", "break", "case", "catch", "class", "const", "continue",
  "default", "defer", "delete", "do", "else", "enum", "export", "extends", "false",
  "finally", "fn", "for", "from", "func", "function", "if", "impl", "import", "in",
  "interface", "let", "loop", "match", "mod", "mut", "new", "nil", "null", "pub",
  "return", "self", "Self", "static", "struct", "super", "switch", "this", "throw",
  "trait", "true", "try", "type", "typeof", "undefined", "use", "var", "void", "while",
]);

function highlightCLike(code: string): string {
  const n = code.length;
  let i = 0;
  let out = "";
  while (i < n) {
    const ch = code[i];
    const next = code[i + 1];
    if (ch === "/" && next === "/") {
      let j = code.indexOf("\n", i + 2);
      if (j < 0) j = n;
      out += wrap("cmt", code.slice(i, j));
      i = j;
      continue;
    }
    if (ch === "/" && next === "*") {
      let j = code.indexOf("*/", i + 2);
      j = j < 0 ? n : j + 2;
      out += wrap("cmt", code.slice(i, j));
      i = j;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      const end = scanQuoted(code, i, ch);
      out += wrap("str", code.slice(i, end));
      i = end;
      continue;
    }
    if (isDigit(code.charCodeAt(i))) {
      const end = scanNumber(code, i);
      out += wrap("num", code.slice(i, end));
      i = end;
      continue;
    }
    if (isIdentStart(code.charCodeAt(i))) {
      let j = i + 1;
      while (j < n && isIdentPart(code.charCodeAt(j))) j += 1;
      const word = code.slice(i, j);
      if (C_LIKE_KEYWORDS.has(word)) out += wrap("kw", word);
      else if (code[j] === "(") out += wrap("func", word);
      else if (isUpper(word.charCodeAt(0)) && word.length > 1) out += wrap("type", word);
      else out += escapeHtml(word);
      i = j;
      continue;
    }
    if ("=+-*/%!&|<>?:".includes(ch)) {
      out += wrap("op", ch);
      i += 1;
      continue;
    }
    out += escapeHtml(ch);
    i += 1;
  }
  return out;
}

function highlightConfig(code: string): string {
  return code
    .split("\n")
    .map((line) => {
      const trimmed = line.trimStart();
      if (trimmed.startsWith("#")) return wrap("cmt", line);
      if (trimmed.startsWith("[") && trimmed.endsWith("]")) return wrap("type", line);
      const eqIdx = line.search(/[:=]/);
      if (eqIdx > 0) {
        const lead = line.slice(0, eqIdx);
        const sep = line[eqIdx];
        const rest = line.slice(eqIdx + 1);
        if (/^\s*(?:-\s+)?[A-Za-z0-9_."'-]+\s*$/.test(lead)) {
          const val = rest.trimStart();
          const pad = rest.slice(0, rest.length - val.length);
          const mv = val.trim();
          let hl = escapeHtml(val);
          if (mv === "true" || mv === "false" || mv === "null") hl = wrap("kw", val);
          else if (/^-?\d+(?:\.\d+)?$/.test(mv)) hl = wrap("num", val);
          else if ((mv.startsWith('"') && mv.endsWith('"')) || (mv.startsWith("'") && mv.endsWith("'"))) hl = wrap("str", val);
          return wrap("attr", lead) + wrap("op", sep) + escapeHtml(pad) + hl;
        }
      }
      return escapeHtml(line);
    })
    .join("\n");
}

const SQL_KEYWORDS = new Set([
  "select", "from", "where", "join", "inner", "left", "right", "on", "as", "and",
  "or", "not", "null", "is", "in", "insert", "into", "values", "update", "set",
  "delete", "create", "table", "order", "by", "group", "having", "limit", "union",
  "distinct", "case", "when", "then", "else", "end", "asc", "desc", "true", "false",
]);

function highlightSql(code: string): string {
  const n = code.length;
  let i = 0;
  let out = "";
  while (i < n) {
    const ch = code[i];
    if (ch === "-" && code[i + 1] === "-") {
      let j = code.indexOf("\n", i + 2);
      if (j < 0) j = n;
      out += wrap("cmt", code.slice(i, j));
      i = j;
      continue;
    }
    if (ch === "'" || ch === '"') {
      const end = scanQuoted(code, i, ch);
      out += wrap("str", code.slice(i, end));
      i = end;
      continue;
    }
    if (isDigit(code.charCodeAt(i))) {
      const end = scanNumber(code, i);
      out += wrap("num", code.slice(i, end));
      i = end;
      continue;
    }
    if (isIdentStart(code.charCodeAt(i))) {
      let j = i + 1;
      while (j < n && isIdentPart(code.charCodeAt(j))) j += 1;
      const word = code.slice(i, j);
      out += SQL_KEYWORDS.has(word.toLowerCase()) ? wrap("kw", word) : escapeHtml(word);
      i = j;
      continue;
    }
    out += escapeHtml(ch);
    i += 1;
  }
  return out;
}

export function highlightCode(raw: string, lang = "python"): string {
  if (!raw || raw.length > MAX_HIGHLIGHT_LEN) return escapeHtml(raw || "");
  const l = lang.trim().toLowerCase() || "python";
  const cacheKey = `${l}\0${raw}`;
  const hit = highlightCache.get(cacheKey);
  if (hit !== undefined) return hit;

  let out: string;
  if (l === "py" || l === "python") {
    const trimmed = raw.trimStart();
    out = trimmed.startsWith("%%bash") || trimmed.startsWith("%%sh") ? highlightShell(raw) : highlightPython(raw);
  } else if (l === "sh" || l === "bash" || l === "zsh" || l === "shell" || l === "console") {
    out = highlightShell(raw);
  } else if (l === "json" || l === "jsonc") {
    out = highlightJson(raw);
  } else if (l === "diff" || l === "patch") {
    out = highlightDiff(raw);
  } else if (l === "yaml" || l === "yml" || l === "toml" || l === "ini" || l === "env") {
    out = highlightConfig(raw);
  } else if (l === "sql") {
    out = highlightSql(raw);
  } else if (["js", "javascript", "ts", "typescript", "tsx", "jsx", "rs", "rust", "go", "c", "cpp", "java"].includes(l)) {
    out = highlightCLike(raw);
  } else {
    out = escapeHtml(raw);
  }

  if (highlightCache.size >= MAX_CACHE) {
    const first = highlightCache.keys().next().value;
    if (first !== undefined) highlightCache.delete(first);
  }
  highlightCache.set(cacheKey, out);
  return out;
}

const mdCache = new Map<string, string>();

export function renderMarkdown(src: string): string {
  const canCache = src.length <= MAX_HIGHLIGHT_LEN * 2;
  if (canCache) {
    const hit = mdCache.get(src);
    if (hit !== undefined) return hit;
  }
  const out = renderSafeMarkdown(src, {
    emptyHtml: '<p class="md-empty">Empty markdown cell</p>',
    renderFence: (code, lang) => {
      const label = (lang || "text").trim().toLowerCase();
      const html = lang ? highlightCode(code, label) : escapeHtml(code);
      return `<div class="md-code-block"><div class="md-code-header"><span class="md-code-lang">${escapeHtml(label)}</span><button type="button" class="md-code-copy" data-md-copy="1">Copy</button></div><pre class="md-code-pre"><code>${html}</code></pre></div>`;
    },
  });
  if (canCache) {
    if (mdCache.size >= MAX_CACHE) {
      const first = mdCache.keys().next().value;
      if (first !== undefined) mdCache.delete(first);
    }
    mdCache.set(src, out);
  }
  return out;
}
