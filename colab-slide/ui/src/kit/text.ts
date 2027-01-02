export function escapeHtml(raw: unknown): string {
  return String(raw ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export function sanitizeLinkUrl(rawUrl: string, allowHash = false): string | null {
  const unescaped = rawUrl.replace(/&amp;/g, "&").trim();
  const re = allowHash ? /^(https?:\/\/|mailto:|#)/i : /^(https?:\/\/|mailto:)/i;
  return re.test(unescaped) ? unescaped : null;
}

export function stripAnsi(s: string): string {
  return s.replace(/\x1b\[[0-9;?]*[a-zA-Z]/g, "");
}

export function formatRelativeAge(
  tsMs: number | null | undefined,
  opts?: { now?: number; prefix?: string; empty?: string; justNowSec?: number; compactHours?: boolean },
): string {
  if (!tsMs) return opts?.empty ?? "—";
  const now = opts?.now ?? Date.now();
  const sec = Math.max(0, Math.floor((now - tsMs) / 1000));
  const prefix = opts?.prefix ?? "";
  if (sec < (opts?.justNowSec ?? 5)) return prefix ? `${prefix}just now` : "just now";
  if (sec < 60) return `${prefix}${sec}s ago`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${prefix}${min}m ago`;
  const hrs = Math.floor(min / 60);
  if (opts?.compactHours === false) return `${prefix}${hrs}h ${min % 60}m ago`;
  return `${prefix}${hrs}h ago`;
}

function linkifyPlainText(escapedText: string): string {
  return escapedText.replace(/https?:\/\/[^\s<>"')\]\u3000-\u303f\uff00-\uffef]+/g, (rawUrl) => {
    let url = rawUrl;
    let suffix = "";
    while (/[.,;:!?)]$/.test(url)) {
      suffix = url.slice(-1) + suffix;
      url = url.slice(0, -1);
    }
    const safeHref = url ? sanitizeLinkUrl(url) : null;
    return safeHref ? `<a href="${escapeHtml(safeHref)}" target="_blank" rel="noopener noreferrer">${url}</a>${suffix}` : rawUrl;
  });
}

function formatInlinePlain(seg: string): string {
  const linkRe = /\[([^\]]+)\]\(([^)\s]+)\)/g;
  const out: string[] = [];
  let last = 0;
  let m: RegExpExecArray | null;
  const fmt = (txt: string) =>
    linkifyPlainText(txt)
      .replace(/~~([^~]+)~~/g, "<del>$1</del>")
      .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
      .replace(/(^|[^*\w])\*([^*\n]+)\*(?!\w|\*)/g, "$1<em>$2</em>")
      .replace(/(^|[^\w])_([^_\n]+)_(?!\w)/g, "$1<em>$2</em>");
  while ((m = linkRe.exec(seg)) !== null) {
    if (m.index > last) out.push(fmt(seg.slice(last, m.index)));
    const safe = sanitizeLinkUrl(m[2], true);
    out.push(safe ? `<a href="${escapeHtml(safe)}" target="_blank" rel="noopener noreferrer">${m[1].replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")}</a>` : m[0]);
    last = linkRe.lastIndex;
  }
  if (last < seg.length) out.push(fmt(seg.slice(last)));
  return out.join("");
}

function inlineMd(escaped: string): string {
  const codeRe = /`([^`]+)`/g;
  const parts: string[] = [];
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = codeRe.exec(escaped)) !== null) {
    if (m.index > last) parts.push(formatInlinePlain(escaped.slice(last, m.index)));
    parts.push(`<code>${m[1]}</code>`);
    last = codeRe.lastIndex;
  }
  if (last < escaped.length) parts.push(formatInlinePlain(escaped.slice(last)));
  return parts.join("");
}

function splitCells(line: string): string[] {
  let t = line.trim();
  if (t.startsWith("|")) t = t.slice(1);
  if (t.endsWith("|")) t = t.slice(0, -1);
  return t.split("|").map((c) => c.trim());
}

export function renderSafeMarkdown(raw: string, opts: { emptyHtml: string; renderFence: (code: string, lang: string) => string }): string {
  if (!raw || !raw.trim()) return opts.emptyHtml;
  const lines = raw.replace(/\r\n?/g, "\n").split("\n");
  const segments: Array<{ t: "text"; v: string } | { t: "fence"; lang: string; code: string }> = [];
  let buf: string[] = [];
  let openLen = 0;
  let lang = "";
  let code: string[] = [];
  const flush = () => { if (buf.length) { segments.push({ t: "text", v: buf.join("\n") }); buf = []; } };
  for (const line of lines) {
    if (openLen === 0) {
      const m = line.match(/^(`{3,})([a-zA-Z0-9_-]*)\s*$/);
      if (m) { flush(); openLen = m[1].length; lang = m[2] || ""; code = []; continue; }
      buf.push(line);
    } else {
      const m = line.match(/^(`{3,})\s*$/);
      if (m && m[1].length >= openLen) { segments.push({ t: "fence", lang, code: code.join("\n") }); openLen = 0; lang = ""; code = []; continue; }
      code.push(line);
    }
  }
  if (openLen > 0) segments.push({ t: "fence", lang, code: code.join("\n") });
  else flush();

  const parts: string[] = [];
  const isSep = (l: string) => /^\s*\|?\s*:?-{3,}:?\s*(?:\|\s*:?-{3,}:?\s*)+\|?\s*$/.test(l);
  for (const seg of segments) {
    if (seg.t === "fence") { parts.push(opts.renderFence(seg.code.replace(/\n$/, ""), seg.lang.trim())); continue; }
    for (const block of seg.v.split(/\n{2,}/)) {
      if (!block.trim()) continue;
      const bl = block.replace(/^\n+|\n+$/g, "").split("\n");
      let i = 0;
      while (i < bl.length) {
        const line = bl[i];
        if (!line.trim()) { i++; continue; }
        if (/^(?:---+|\*\*\*+|___+)\s*$/.test(line.trim())) { parts.push("<hr/>"); i++; continue; }
        const h = line.match(/^(#{1,6})\s+(.+)$/);
        if (h) { parts.push(`<h${h[1].length}>${inlineMd(escapeHtml(h[2]))}</h${h[1].length}>`); i++; continue; }
        if (line.includes("|") && i + 1 < bl.length && isSep(bl[i + 1])) {
          const head = splitCells(line);
          i += 2;
          const rows: string[][] = [];
          while (i < bl.length && bl[i].trim() && bl[i].includes("|")) { rows.push(splitCells(bl[i])); i++; }
          parts.push(`<table><thead><tr>${head.map((c) => `<th>${inlineMd(escapeHtml(c))}</th>`).join("")}</tr></thead><tbody>${rows.map((r) => `<tr>${head.map((_, k) => `<td>${inlineMd(escapeHtml(r[k] ?? ""))}</td>`).join("")}</tr>`).join("")}</tbody></table>`);
          continue;
        }
        if (/^\s*(?:[-*]|\d+\.)\s+/.test(line)) {
          const ordered = /^\s*\d+\./.test(line);
          const items: string[] = [];
          while (i < bl.length && /^\s*(?:[-*]|\d+\.)\s+/.test(bl[i])) {
            items.push(`<li>${inlineMd(escapeHtml(bl[i].replace(/^\s*(?:[-*]|\d+\.)\s+/, "")))}</li>`);
            i++;
          }
          parts.push(`<${ordered ? "ol" : "ul"}>${items.join("")}</${ordered ? "ol" : "ul"}>`);
          continue;
        }
        if (/^\s*>\s?/.test(line)) {
          const ql: string[] = [];
          while (i < bl.length && /^\s*>\s?/.test(bl[i])) { ql.push(inlineMd(escapeHtml(bl[i].replace(/^\s*>\s?/, "")))); i++; }
          parts.push(`<blockquote>${ql.join("<br />")}</blockquote>`);
          continue;
        }
        const pl: string[] = [];
        while (i < bl.length && bl[i].trim() && !/^(#{1,6})\s+/.test(bl[i]) && !/^\s*(?:[-*]|\d+\.|>)\s*/.test(bl[i])) {
          pl.push(inlineMd(escapeHtml(bl[i])));
          i++;
        }
        if (pl.length) parts.push(`<p>${pl.join("<br />")}</p>`);
      }
    }
  }
  return parts.join("");
}
