import { Component } from "preact";
import { useState } from "preact/hooks";
import { Button, Collapse, StatusLed } from "../kit";
import { copyText, fmtDurationMs, formatStreamText } from "../format";
import {
  ArrowDownIcon,
  ArrowUpIcon,
  ChevronIcon,
  CloseIcon,
  CopyIcon,
  PlayIcon,
  PlusIcon,
  RefreshIcon,
  TrashIcon,
} from "../icons";
import { highlightCode, renderMarkdown } from "../markdown";
import { lightboxSrcSig, nowTickSig, showToast } from "../state";
import type { ExecOutputEntry, NotebookCell } from "../types";

const FOLD_LINE_LIMIT = 36;
const FOLD_CHAR_LIMIT = 4000;
const FOLD_PREVIEW_LINES = 26;

function CellElapsed({ startedAt }: { startedAt: number }) {
  const ms = Math.max(0, nowTickSig.value - startedAt);
  return <span class="cell-dur is-running">{fmtDurationMs(ms)}</span>;
}

function outputEntryText(o: ExecOutputEntry): string {
  if (o.type === "stream") return formatStreamText(o.text || "");
  if (o.type === "error") {
    return (o.traceback?.join("") || `${o.ename || "Error"}: ${o.evalue || ""}`).trim();
  }
  return o.text ? formatStreamText(o.text) : "";
}

function truncateLines(text: string, maxLines: number): string {
  const lines = text.split("\n");
  if (lines.length <= maxLines) return text;
  return lines.slice(0, maxLines).join("\n");
}

export function OutputBlock({ outputs, onCopy }: { outputs: ExecOutputEntry[]; onCopy?: () => void }) {
  const [expanded, setExpanded] = useState(false);
  if (!outputs.length) return null;

  let totalLines = 0;
  let totalChars = 0;
  let hasImages = false;
  for (const o of outputs) {
    if (o.imageData && o.imageMime) hasImages = true;
    const t = outputEntryText(o);
    if (t) {
      totalChars += t.length;
      totalLines += t.split("\n").length;
    }
  }
  const isLong = totalLines > FOLD_LINE_LIMIT || totalChars > FOLD_CHAR_LIMIT;
  const shouldFold = isLong && !expanded;

  let remainingLines = FOLD_PREVIEW_LINES;

  return (
    <div class={`cell-outputs${shouldFold ? " is-folded" : ""}`}>
      {onCopy && (
        <button
          type="button"
          class="icon-act-btn cell-out-copy"
          onClick={onCopy}
          title="Copy output"
          aria-label="Copy output"
        >
          <CopyIcon size={12} />
        </button>
      )}
      {outputs.map((o, idx) => {
        if (o.type === "stream") {
          const full = formatStreamText(o.text || "");
          if (shouldFold) {
            if (remainingLines <= 0) return null;
            const clipped = truncateLines(full, remainingLines);
            remainingLines -= clipped.split("\n").length;
            return (
              <pre key={idx} class={`out-stream ${o.name === "stderr" ? "stderr" : ""}`}>
                {clipped}
              </pre>
            );
          }
          return (
            <pre key={idx} class={`out-stream ${o.name === "stderr" ? "stderr" : ""}`}>
              {full}
            </pre>
          );
        }
        if (o.type === "error") {
          const full = (o.traceback?.join("") || `${o.ename || "Error"}: ${o.evalue || ""}`).trim();
          if (shouldFold) {
            if (remainingLines <= 0) return null;
            const clipped = truncateLines(full, remainingLines);
            remainingLines -= clipped.split("\n").length;
            return (
              <pre key={idx} class="out-err">
                {clipped}
              </pre>
            );
          }
          return (
            <pre key={idx} class="out-err">
              {full}
            </pre>
          );
        }
        const dispText = o.text ? formatStreamText(o.text) : "";
        let shownText = dispText;
        if (shouldFold && dispText) {
          if (remainingLines <= 0) {
            shownText = "";
          } else {
            shownText = truncateLines(dispText, remainingLines);
            remainingLines -= shownText.split("\n").length;
          }
        }
        return (
          <div key={idx} class="out-display">
            {shownText && <pre class="out-stream">{shownText}</pre>}
            {o.imageData && o.imageMime && (
              <img
                class="out-img"
                src={`data:${o.imageMime};base64,${o.imageData}`}
                alt="plot"
                onClick={() => (lightboxSrcSig.value = `data:${o.imageMime};base64,${o.imageData}`)}
              />
            )}
            {o.imageTruncated && <div class="muted-note">Image omitted (&gt; 2.5 MiB).</div>}
          </div>
        );
      })}
      {isLong && (
        <div class="out-fold-bar">
          <button
            type="button"
            class="out-fold-btn"
            onClick={() => setExpanded((v) => !v)}
          >
            <ChevronIcon size={12} dir={expanded ? "down" : "right"} />
            <span>
              {expanded
                ? "Collapse output"
                : `Show all ${totalLines} lines${hasImages ? " (images shown)" : ""}`}
            </span>
          </button>
        </div>
      )}
    </div>
  );
}

export interface CellActions {
  toggleCollapse: (id: string) => void;
  runCell: (id: string) => void;
  setEditingMd: (id: string | null) => void;
  clearOutputs: (id: string) => void;
  moveCell: (idx: number, delta: number) => void;
  addCodeBelow: (idx: number) => void;
  deleteCell: (id: string) => void;
  updateSource: (id: string, source: string) => void;
  onCodeKeyDown: (cell: NotebookCell, e: KeyboardEvent) => void;
  onMdClick: (e: MouseEvent) => void;
  copyOutputs: (outputs: ExecOutputEntry[]) => void;
}

export interface CellViewProps {
  cell: NotebookCell;
  idx: number;
  isLast: boolean;
  isRunning: boolean;
  runningStartedAt: number | null;
  isMdEditing: boolean;
  actionsRef: { current: CellActions };
}

/**
 * Reference-memoized notebook cell (native Preact `shouldComponentUpdate`, no `preact/compat`).
 * Combined with structural sharing in `mutateNotebook` and immutable `appendExecOutput`, typing in
 * or streaming output to one cell never re-renders or re-highlights sibling cells.
 */
export class CellView extends Component<CellViewProps> {
  shouldComponentUpdate(next: CellViewProps): boolean {
    const p = this.props;
    return (
      p.cell !== next.cell ||
      p.idx !== next.idx ||
      p.isLast !== next.isLast ||
      p.isRunning !== next.isRunning ||
      p.runningStartedAt !== next.runningStartedAt ||
      p.isMdEditing !== next.isMdEditing
    );
  }

  render() {
    const { cell, idx, isLast, isRunning, runningStartedAt, isMdEditing, actionsRef } = this.props;
    const isMd = cell.type === "markdown";
    const hasOutputs = !isMd && Boolean(cell.outputs && cell.outputs.length > 0);
    const hasErr = Boolean(cell.outputs?.some((o) => o.type === "error"));

    return (
      <div
        class={`nb-cell ${cell.type} ${isRunning ? "running" : ""} ${hasErr ? "has-error" : ""} ${cell.collapsed ? "collapsed" : ""}`}
      >
        <div class="cell-head">
          <button
            class="cell-gutter"
            aria-expanded={!cell.collapsed}
            onClick={() => actionsRef.current.toggleCollapse(cell.id)}
            title="Collapse/expand"
          >
            <ChevronIcon size={13} dir={cell.collapsed ? "right" : "down"} />
            {isRunning && <StatusLed tone="streaming" size="sm" />}
            <span>{isMd ? "MD" : `[${isRunning ? "*" : cell.executionCount ?? " "}]`}</span>
            {!isMd && isRunning && runningStartedAt != null && (
              <CellElapsed startedAt={runningStartedAt} />
            )}
            {!isMd && !isRunning && typeof cell.lastDurationMs === "number" && cell.lastDurationMs >= 0 && (
              <span class="cell-dur">{fmtDurationMs(cell.lastDurationMs)}</span>
            )}
          </button>
          <span class="grow" />
          {!isMd && (
            <Button
              variant="ghost"
              iconOnly
              size="xs"
              class="cell-icon-btn cell-play-btn"
              disabled={isRunning}
              onClick={() => actionsRef.current.runCell(cell.id)}
              title="Run cell (Shift+Enter)"
              aria-label="Run cell"
            >
              {isRunning ? <RefreshIcon size={12} class="cs-spin-smooth" /> : <PlayIcon size={10} />}
            </Button>
          )}
          {isMd && (
            <Button
              variant="ghost"
              size="xs"
              class="cell-md-btn"
              onClick={() => actionsRef.current.setEditingMd(isMdEditing ? null : cell.id)}
            >
              {isMdEditing ? "Preview" : "Edit"}
            </Button>
          )}
          <span class="cell-util-acts">
            <Button
              variant="ghost"
              iconOnly
              size="xs"
              class="cell-icon-btn"
              onClick={() =>
                void copyText(cell.source).then((ok) => showToast(ok ? "Copied cell." : "Copy failed."))
              }
              title="Copy cell source"
              aria-label="Copy cell source"
            >
              <CopyIcon size={12} />
            </Button>
            {hasOutputs && (
              <Button
                variant="ghost"
                iconOnly
                size="xs"
                class="cell-icon-btn"
                onClick={() => actionsRef.current.clearOutputs(cell.id)}
                title="Clear output"
                aria-label="Clear cell output"
              >
                <TrashIcon size={12} />
              </Button>
            )}
            <Button
              variant="ghost"
              iconOnly
              size="xs"
              class="cell-icon-btn"
              disabled={idx === 0}
              onClick={() => actionsRef.current.moveCell(idx, -1)}
              title="Move up"
              aria-label="Move cell up"
            >
              <ArrowUpIcon size={12} />
            </Button>
            <Button
              variant="ghost"
              iconOnly
              size="xs"
              class="cell-icon-btn"
              disabled={isLast}
              onClick={() => actionsRef.current.moveCell(idx, 1)}
              title="Move down"
              aria-label="Move cell down"
            >
              <ArrowDownIcon size={12} />
            </Button>
            <Button
              variant="ghost"
              iconOnly
              size="xs"
              class="cell-icon-btn"
              onClick={() => actionsRef.current.addCodeBelow(idx)}
              title="Insert code below"
              aria-label="Insert code cell below"
            >
              <PlusIcon size={12} />
            </Button>
            <Button
              variant="ghost"
              iconOnly
              size="xs"
              class="cell-icon-btn cell-del-btn"
              onClick={() => actionsRef.current.deleteCell(cell.id)}
              title="Delete cell"
              aria-label="Delete cell"
            >
              <CloseIcon size={12} />
            </Button>
          </span>
        </div>
        <Collapse open={!cell.collapsed} unmountOnClose>
          {isMd ? (
            isMdEditing ? (
              <textarea
                class="cell-editor"
                rows={Math.max(3, cell.source.split("\n").length)}
                value={cell.source}
                onInput={(e) => actionsRef.current.updateSource(cell.id, (e.target as HTMLTextAreaElement).value)}
                onKeyDown={(e) => {
                  if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                    e.preventDefault();
                    actionsRef.current.setEditingMd(null);
                  }
                }}
              />
            ) : (
              <div
                class="md-body"
                onClick={(e) => actionsRef.current.onMdClick(e as unknown as MouseEvent)}
                onDblClick={() => actionsRef.current.setEditingMd(cell.id)}
                dangerouslySetInnerHTML={{ __html: renderMarkdown(cell.source) }}
              />
            )
          ) : (
            <>
              <div class="code-cell-wrap">
                <textarea
                  class="cell-editor code"
                  rows={1}
                  value={cell.source}
                  placeholder="Write Python or !shell…"
                  spellcheck={false}
                  onInput={(e) => actionsRef.current.updateSource(cell.id, (e.target as HTMLTextAreaElement).value)}
                  onKeyDown={(e) => actionsRef.current.onCodeKeyDown(cell, e as unknown as KeyboardEvent)}
                />
                <pre
                  class="code-preview-hl"
                  aria-hidden="true"
                  dangerouslySetInnerHTML={{
                    __html: cell.source.length > 0 ? `${highlightCode(cell.source)}\n` : " \n ",
                  }}
                />
              </div>
              <OutputBlock
                outputs={cell.outputs || []}
                onCopy={() => actionsRef.current.copyOutputs(cell.outputs || [])}
              />
            </>
          )}
        </Collapse>
      </div>
    );
  }
}
