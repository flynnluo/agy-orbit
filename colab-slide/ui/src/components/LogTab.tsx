import { useState } from "preact/hooks";
import { Button } from "../kit";
import { fmtClockTime, fmtDurationMs } from "../format";
import { CopyIcon, PlusIcon, RefreshIcon } from "../icons";
import { clearConsole } from "../state";
import type { ConsoleItem, ExecOutputEntry } from "../types";
import { OutputBlock } from "./CellView";

type LogFilter = "all" | "error" | "agent" | "sidebar";

export function LogTab({
  sessionName,
  consoleItems,
  onRerun,
  onCopyOutputs,
  onInsertAsCell,
}: {
  sessionName: string;
  consoleItems: ConsoleItem[];
  onRerun: (code: string) => void;
  onCopyOutputs: (outputs: ExecOutputEntry[]) => void;
  onInsertAsCell: (code: string) => void;
}) {
  const [logFilter, setLogFilter] = useState<LogFilter>("all");
  const filteredConsole = consoleItems.filter((it) => {
    if (logFilter === "error") return it.status === "error";
    if (logFilter === "agent") return it.origin === "agent";
    if (logFilter === "sidebar") return it.origin === "sidebar";
    return true;
  });

  return (
    <div class="nb-scroll">
      <div class="card-head log-head">
        <div class="filter-tabs">
          {(["all", "error", "agent", "sidebar"] as const).map((f) => (
            <button key={f} class={`chip-tab ${logFilter === f ? "active" : ""}`} onClick={() => setLogFilter(f)}>
              {f === "all" ? `All (${consoleItems.length})` : f[0].toUpperCase() + f.slice(1)}
            </button>
          ))}
        </div>
        {consoleItems.length > 0 && (
          <Button variant="ghost" size="xs" onClick={() => void clearConsole(sessionName)}>
            Clear
          </Button>
        )}
      </div>
      {filteredConsole.length === 0 && (
        <div class="empty-card">
          {consoleItems.length === 0 ? "No executions yet. Run a cell or use the composer below." : "No matching entries."}
        </div>
      )}
      {filteredConsole.slice(-30).map((it) => {
        const dur = it.endedAt && it.startedAt ? fmtDurationMs(it.endedAt - it.startedAt) : "";
        const clock = fmtClockTime(it.startedAt);
        return (
          <div key={it.id} class={`stream-card ${it.status}`}>
            <div class="row-between">
              <span class="stream-meta">
                <b>{it.label}</b>
                <span class={`ui-badge tone-${it.status === "ok" ? "ok" : it.status === "error" ? "err" : "info"}`}>
                  {it.status}
                </span>
                <span>
                  {it.origin}
                  {clock ? ` · ${clock}` : ""}
                  {dur ? ` · ${dur}` : ""}
                </span>
              </span>
              <span class="row-gap">
                {it.code && (
                  <button
                    type="button"
                    class="icon-act-btn"
                    onClick={() => onRerun(it.code!)}
                    title="Re-run"
                    aria-label="Re-run command"
                  >
                    <RefreshIcon size={12} />
                  </button>
                )}
                {it.outputs.length > 0 && (
                  <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn" onClick={() => onCopyOutputs(it.outputs)} title="Copy output" aria-label="Copy output">
                    <CopyIcon size={12} />
                  </Button>
                )}
                {it.code && !it.code.trim().startsWith("/") && (
                  <Button variant="ghost" size="xs" class="nb-save-btn" onClick={() => onInsertAsCell(it.code!)}>
                    <PlusIcon size={12} />
                    <span>Cell</span>
                  </Button>
                )}
              </span>
            </div>
            <OutputBlock outputs={it.outputs} />
          </div>
        );
      })}
    </div>
  );
}
