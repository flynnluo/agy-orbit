/**
 * Shared XSS-safe Markdown block & inline parser with pluggable fenced code rendering.
 */

import { escapeHtml, sanitizeLinkUrl } from "./format";

export interface MarkdownOptions {
  allowHashLinks?: boolean;
  linkClass?: string;
  headingClass?: (level: number) => string;
  hrHtml?: string;
  quoteClass?: string;
  listClass?: string;
  tableWrapClass?: string;
  tableClass?: string;
  emptyHtml?: string;
  renderFence?: (code: string, lang: string) => string;
}

interface FenceBlock {
  type: "fence";
  lang: string;
  code: string;
}

export function linkifyPlainText(escapedText: string, linkClass = "md-link"): string {
  const clsAttr = linkClass ? ` class="${linkClass}"` : "";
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
    return `<a${clsAttr} href="${escapeHtml(safeHref)}" target="_blank" rel="noopener noreferrer">${url}</a>${suffix}`;
  });
}

function formatInlinePlainSegment(
  escapedSegment: string,
  linkClass: string,
  allowHashLinks: boolean,
): string {
  const linkRe = /\[([^\]]+)\]\(([^)\s]+)\)/g;
  const clsAttr = linkClass ? ` class="${linkClass}"` : "";
  const out: string[] = [];
  let last = 0;
  let match: RegExpExecArray | null;

  const formatText = (txt: string) =>
    linkifyPlainText(txt, linkClass)
      .replace(/~~([^~]+)~~/g, "<del>$1</del>")
      .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
      .replace(/(^|[^*\w])\*([^*\n]+)\*(?!\w|\*)/g, "$1<em>$2</em>")
      .replace(/(^|[^\w])_([^_\n]+)_(?!\w)/g, "$1<em>$2</em>");

  while ((match = linkRe.exec(escapedSegment)) !== null) {
    if (match.index > last) out.push(formatText(escapedSegment.slice(last, match.index)));
    const label = match[1];
    const safeHref = sanitizeLinkUrl(match[2], allowHashLinks);
    if (safeHref) {
      const formattedLabel = label
        .replace(/~~([^~]+)~~/g, "<del>$1</del>")
        .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
        .replace(/(^|[^*\w])\*([^*\n]+)\*(?!\w|\*)/g, "$1<em>$2</em>");
      out.push(
        `<a${clsAttr} href="${escapeHtml(safeHref)}" target="_blank" rel="noopener noreferrer">${formattedLabel}</a>`,
      );
    } else {
      out.push(match[0]);
    }
    last = linkRe.lastIndex;
  }
  if (last < escapedSegment.length) out.push(formatText(escapedSegment.slice(last)));
  return out.join("");
}

export function renderInlineMarkdown(
  escapedLine: string,
  linkClass = "md-link",
  allowHashLinks = false,
): string {
  const codeRe = /`([^`]+)`/g;
  const parts: string[] = [];
  let last = 0;
  let match: RegExpExecArray | null;
  while ((match = codeRe.exec(escapedLine)) !== null) {
    if (match.index > last) {
      parts.push(formatInlinePlainSegment(escapedLine.slice(last, match.index), linkClass, allowHashLinks));
    }
    parts.push(`<code>${match[1]}</code>`);
    last = codeRe.lastIndex;
  }
  if (last < escapedLine.length) {
    parts.push(formatInlinePlainSegment(escapedLine.slice(last), linkClass, allowHashLinks));
  }
  return parts.join("");
}

function parseMarkdownSegments(raw: string): Array<{ type: "text"; text: string } | FenceBlock> {
  const lines = raw.replace(/\r\n?/g, "\n").split("\n");
  const segments: Array<{ type: "text"; text: string } | FenceBlock> = [];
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
        segments.push({ type: "fence", lang: openLang, code: codeBuf.join("\n") });
        openLen = 0;
        openLang = "";
        codeBuf = [];
        continue;
      }
      codeBuf.push(line);
    }
  }
  if (openLen > 0) segments.push({ type: "fence", lang: openLang, code: codeBuf.join("\n") });
  else flushText();
  return segments;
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

function renderListRun(
  lines: string[],
  startIndex: number,
  listClass: string,
  inline: (escaped: string) => string,
): { html: string; nextIndex: number } {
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
      return { indent: ol[1].replace(/\t/g, "  ").length, tag: "ol" as const, body: ol[2], task: null };
    }
    return null;
  };
  let i = startIndex;
  const first = parseItem(lines[i]);
  if (!first) return { html: "", nextIndex: i };
  const clsAttr = listClass ? ` class="${listClass}"` : "";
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
          ? `<span class="md-task-box${parsed.task ? " checked" : ""}" aria-hidden="true">${parsed.task ? "✓" : ""}</span><span>${inline(escapeHtml(parsed.body))}</span>`
          : inline(escapeHtml(parsed.body));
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
    return `<${listTag}${clsAttr}>${items.join("")}</${listTag}>`;
  };
  return { html: buildLevel(first.indent, first.tag), nextIndex: i };
}

export function renderSafeMarkdown(raw: string, opts?: MarkdownOptions): string {
  if (!raw || !raw.trim()) return opts?.emptyHtml ?? "";
  const linkClass = opts?.linkClass ?? "md-link";
  const allowHash = opts?.allowHashLinks ?? false;
  const inline = (escaped: string) => renderInlineMarkdown(escaped, linkClass, allowHash);
  const hrHtml = opts?.hrHtml ?? '<hr class="md-hr" />';
  const quoteAttr = opts?.quoteClass !== undefined ? (opts.quoteClass ? ` class="${opts.quoteClass}"` : "") : ' class="md-quote"';
  const listClass = opts?.listClass ?? "md-list";
  const tableWrap = opts?.tableWrapClass ?? "md-table-wrap";
  const tableCls = opts?.tableClass ?? "md-table";
  const headingCls = opts?.headingClass ?? ((lvl: number) => `md-heading md-h${lvl}`);
  const renderFence = opts?.renderFence ?? ((code: string) => `<pre class="md-pre"><code>${escapeHtml(code)}</code></pre>`);

  const parts: string[] = [];
  const isHr = (line: string) => /^(?:---+|\*\*\*+|___+)\s*$/.test(line.trim());
  const isListLine = (line: string) => /^\s*(?:[-*]|\d+\.)\s+/.test(line);

  const pushText = (chunk: string) => {
    for (const block of chunk.split(/\n{2,}/)) {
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
          parts.push(hrHtml);
          i += 1;
          continue;
        }
        const heading = line.match(/^(#{1,6})\s+(.+)$/);
        if (heading) {
          const lvl = heading[1].length;
          const cls = headingCls(lvl);
          parts.push(`<h${lvl}${cls ? ` class="${cls}"` : ""}>${inline(escapeHtml(heading[2]))}</h${lvl}>`);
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
            .map((h, idx) => `<th${aligns[idx] ? ` style="text-align:${aligns[idx]}"` : ""}>${inline(escapeHtml(h))}</th>`)
            .join("");
          const trHtml = bodyRows
            .map(
              (row) =>
                `<tr>${headers
                  .map((_, idx) => `<td${aligns[idx] ? ` style="text-align:${aligns[idx]}"` : ""}>${inline(escapeHtml(row[idx] ?? ""))}</td>`)
                  .join("")}</tr>`,
            )
            .join("");
          const tableHtml = `<table${tableCls ? ` class="${tableCls}"` : ""}><thead><tr>${thHtml}</tr></thead>${trHtml ? `<tbody>${trHtml}</tbody>` : ""}</table>`;
          parts.push(tableWrap ? `<div class="${tableWrap}">${tableHtml}</div>` : tableHtml);
          continue;
        }
        if (isListLine(line)) {
          const { html, nextIndex } = renderListRun(lines, i, listClass, inline);
          if (html) parts.push(html);
          i = nextIndex;
          continue;
        }
        if (/^\s*>\s?/.test(line)) {
          const qLines: string[] = [];
          while (i < lines.length && /^\s*>\s?/.test(lines[i])) {
            qLines.push(inline(escapeHtml(lines[i].replace(/^\s*>\s?/, ""))));
            i += 1;
          }
          parts.push(`<blockquote${quoteAttr}>${qLines.join("<br />")}</blockquote>`);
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
          pLines.push(inline(escapeHtml(lines[i])));
          i += 1;
        }
        if (pLines.length > 0) parts.push(`<p>${pLines.join("<br />")}</p>`);
      }
    }
  };

  for (const seg of parseMarkdownSegments(raw)) {
    if (seg.type === "text") pushText(seg.text);
    else parts.push(renderFence(seg.code.replace(/\n$/, ""), seg.lang.trim()));
  }
  return parts.join("");
}
