import { Button, CustomSelect, SegmentedTabs, type TabOption } from "../kit";
import { computed } from "@preact/signals";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import { copyText, formatStreamText } from "../format";
import { CloseIcon, EditIcon, PlayIcon, PlusIcon, SaveIcon, TrashIcon } from "../icons";
import {
  callUiAction,
  consoleItemsSig,
  executeComposer,
  mutateNotebook,
  notebooksSig,
  openNotebook,
  overviewSig,
  resolveConflictReload,
  runAllCells,
  runNotebookCell,
  saveNotebook,
  showToast,
  stoppingSetSig,
} from "../state";
import type { ConsoleItem, ExecOutputEntry, NotebookCell, SessionInfo } from "../types";
import { CellView, type CellActions } from "./CellView";
import { Composer } from "./Composer";
import { FilesPanel } from "./FilesPanel";
import { LogTab } from "./LogTab";
import { SessionHeader } from "./SessionHeader";

type TaskTab = "notebook" | "files" | "log";

const EMPTY_CONSOLE: ConsoleItem[] = [];

const BIND_LOC_OPTIONS = [
  { value: "local", label: "Local .ipynb" },
  { value: "remote", label: "Remote .ipynb" },
] as const;

export function NotebookPane({ session, paneRole }: { session: SessionInfo; paneRole: "primary" | "secondary" }) {
  // Localized computed slices prevent re-renders when unrelated sessions or overview fields change.
  const nbSig = useMemo(() => computed(() => notebooksSig.value[session.name]), [session.name]);
  const consoleSig = useMemo(
    () => computed(() => consoleItemsSig.value[session.name] || EMPTY_CONSOLE),
    [session.name],
  );
  const stoppingSig = useMemo(() => computed(() => stoppingSetSig.value.has(session.name)), [session.name]);
  const probeIntervalSig = useMemo(
    () => computed(() => overviewSig.value?.settings.probeIntervalSec ?? 60),
    [],
  );

  const nb = nbSig.value;
  const consoleItems = consoleSig.value;
  const stopping = stoppingSig.value;

  const [editingMd, setEditingMd] = useState<string | null>(null);
  const [showBind, setShowBind] = useState(false);
  const [bindLoc, setBindLoc] = useState<"local" | "remote">("local");
  const [bindPath, setBindPath] = useState("");
  const [pendingOpen, setPendingOpen] = useState<{ loc: "local" | "remote"; path: string } | null>(null);
  const [saveAsOpen, setSaveAsOpen] = useState(false);
  const [saveAsPath, setSaveAsPath] = useState("");
  const [taskTab, setTaskTab] = useState<TaskTab>("notebook");
  const pollInFlightRef = useRef(false);
  const sampledAtRef = useRef<number>(0);

  sampledAtRef.current = session.probe?.sampledAt || 0;
  const probeIntervalSec = probeIntervalSig.value;

  // The server probes on `probeIntervalSec` and pushes `probe_updated`; only probe on demand here
  // (first mount / tab becomes visible with a stale sample) instead of a duplicate periodic timer.
  useEffect(() => {
    if (probeIntervalSec <= 0) return;
    const intervalMs = Math.max(10, probeIntervalSec) * 1000;
    let cancelled = false;
    const pollOnce = () => {
      if (cancelled || document.hidden || pollInFlightRef.current) return;
      pollInFlightRef.current = true;
      void callUiAction("probe_now", { sessionName: session.name })
        .catch(() => {})
        .finally(() => {
          pollInFlightRef.current = false;
        });
    };
    if (Date.now() - sampledAtRef.current >= intervalMs) {
      pollOnce();
    }
    const onVis = () => {
      if (!document.hidden && Date.now() - sampledAtRef.current >= intervalMs) {
        pollOnce();
      }
    };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      cancelled = true;
      document.removeEventListener("visibilitychange", onVis);
    };
  }, [session.name, probeIntervalSec]);

  const taskOptions: Array<TabOption<TaskTab>> = [
    { value: "notebook", label: "Notebook" },
    { value: "files", label: "Files" },
    {
      value: "log",
      label: consoleItems.length > 0 ? (
        <>
          Log <span class="tab-count">{consoleItems.length}</span>
        </>
      ) : (
        "Log"
      ),
    },
  ];

  const requestOpenBind = (loc: "local" | "remote", path: string) => {
    if (nb?.dirty && nb.path && path !== nb.path) {
      setPendingOpen({ loc, path });
      return;
    }
    void openNotebook(session.name, loc, path);
    setShowBind(false);
  };

  const addCell = (type: "code" | "markdown", afterIdx?: number) => {
    const id = `c-${Math.random().toString(36).slice(2, 8)}`;
    const cell: NotebookCell =
      type === "code"
        ? { id, type: "code", source: "", metadata: {}, collapsed: false, executionCount: null, outputs: [] }
        : { id, type: "markdown", source: "## Notes\n", metadata: {}, collapsed: false };
    mutateNotebook(session.name, (cells) => {
      if (afterIdx === undefined) return [...cells, cell];
      const next = [...cells];
      next.splice(afterIdx + 1, 0, cell);
      return next;
    });
    if (type === "markdown") setEditingMd(id);
  };

  const moveCell = (idx: number, delta: number) => {
    mutateNotebook(session.name, (cells) => {
      const tgt = idx + delta;
      if (tgt < 0 || tgt >= cells.length) return cells as NotebookCell[];
      const next = [...cells];
      const [it] = next.splice(idx, 1);
      next.splice(tgt, 0, it);
      return next;
    });
  };

  const clearCellOutputs = (id: string) => {
    mutateNotebook(session.name, (cells) =>
      cells.map((c) => (c.id === id ? { ...c, outputs: [], executionCount: null } : c)),
    );
  };

  const deleteCell = (id: string) => {
    mutateNotebook(session.name, (cells) => cells.filter((c) => c.id !== id));
  };

  const toggleCollapse = (id: string) => {
    mutateNotebook(session.name, (cells) =>
      cells.map((c) => (c.id === id ? { ...c, collapsed: !c.collapsed } : c)),
    );
  };

  const updateSource = (id: string, source: string) => {
    mutateNotebook(session.name, (cells) => cells.map((c) => (c.id === id ? { ...c, source } : c)));
  };

  const onCodeKeyDown = (cell: NotebookCell, e: KeyboardEvent) => {
    if ((e.metaKey || e.ctrlKey || e.shiftKey) && e.key === "Enter") {
      e.preventDefault();
      void runNotebookCell(session.name, cell.id);
      return;
    }
    if (e.key === "Tab") {
      e.preventDefault();
      const ta = e.currentTarget as HTMLTextAreaElement;
      const start = ta.selectionStart;
      const end = ta.selectionEnd;
      const val = ta.value;
      if (!e.shiftKey) {
        const next = `${val.slice(0, start)}  ${val.slice(end)}`;
        updateSource(cell.id, next);
        requestAnimationFrame(() => {
          ta.selectionStart = ta.selectionEnd = start + 2;
        });
      } else {
        const lineStart = val.lastIndexOf("\n", start - 1) + 1;
        const remove = val.slice(lineStart).startsWith("  ") ? 2 : val.slice(lineStart).startsWith(" ") ? 1 : 0;
        if (remove > 0) {
          const next = val.slice(0, lineStart) + val.slice(lineStart + remove);
          updateSource(cell.id, next);
          requestAnimationFrame(() => {
            ta.selectionStart = Math.max(lineStart, start - remove);
            ta.selectionEnd = Math.max(lineStart, end - remove);
          });
        }
      }
    }
  };

  const insertConsoleAsCell = (code: string) => {
    const id = `c-${Math.random().toString(36).slice(2, 8)}`;
    mutateNotebook(session.name, (cells) => [
      ...cells,
      { id, type: "code", source: code, metadata: {}, collapsed: false, executionCount: null, outputs: [] },
    ]);
    setTaskTab("notebook");
    showToast("Inserted into notebook.");
  };

  const copyOutputs = async (outputs: ExecOutputEntry[]) => {
    const txt = outputs
      .map((o) =>
        o.type === "stream"
          ? formatStreamText(o.text || "")
          : o.type === "error"
            ? o.traceback?.join("") || `${o.ename}: ${o.evalue}`
            : o.text || "",
      )
      .join("\n")
      .trim();
    if (!txt) {
      showToast("No text output to copy.");
      return;
    }
    const ok = await copyText(txt);
    showToast(ok ? "Copied output." : "Copy failed.");
  };

  const handleMdClick = (e: MouseEvent) => {
    const btn = (e.target as HTMLElement | null)?.closest<HTMLButtonElement>("button[data-md-copy]");
    if (!btn) return;
    e.stopPropagation();
    const code = btn.closest(".md-code-block")?.querySelector("pre code")?.textContent || "";
    if (!code) return;
    void copyText(code).then((ok) => {
      if (ok) {
        btn.textContent = "Copied";
        btn.classList.add("is-copied");
        window.setTimeout(() => {
          btn.textContent = "Copy";
          btn.classList.remove("is-copied");
        }, 1400);
      } else {
        showToast("Copy failed.");
      }
    });
  };

  const rerunFromLog = async (code: string) => {
    try {
      const res = await executeComposer(session.name, code);
      if (res.switchTab) setTaskTab(res.switchTab);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const isBusy = session.status === "busy" || Boolean(nb?.runningCellId);
  const hasAnyOutputs = Boolean(nb?.doc.cells.some((c) => c.type === "code" && c.outputs && c.outputs.length > 0));

  useEffect(() => {
    if (paneRole !== "primary") return;
    const onSwitchTab = (e: Event) => {
      const tab = (e as CustomEvent<{ tab?: TaskTab }>).detail?.tab;
      if (tab === "notebook" || tab === "files" || tab === "log") {
        setTaskTab(tab);
      }
    };
    window.addEventListener("cs:switch-tab", onSwitchTab);
    return () => window.removeEventListener("cs:switch-tab", onSwitchTab);
  }, [paneRole]);

  const clearAllOutputs = () => {
    mutateNotebook(session.name, (cells) => {
      let changed = false;
      const next = cells.map((c) => {
        if (c.type !== "code") return c;
        if (!c.outputs?.length && c.executionCount == null && c.lastDurationMs == null) return c;
        changed = true;
        return { ...c, outputs: [], executionCount: null, lastDurationMs: null };
      });
      return changed ? next : (cells as NotebookCell[]);
    });
    showToast("Cleared all outputs.", "ok");
  };

  const cellActionsRef = useRef<CellActions>({} as CellActions);
  cellActionsRef.current = {
    toggleCollapse,
    runCell: (id) => void runNotebookCell(session.name, id),
    setEditingMd,
    clearOutputs: clearCellOutputs,
    moveCell,
    addCodeBelow: (idx) => addCell("code", idx),
    deleteCell,
    updateSource,
    onCodeKeyDown,
    onMdClick: handleMdClick,
    copyOutputs: (outs) => void copyOutputs(outs),
  };

  return (
    <div class={`nb-pane pane-${paneRole}`}>
      <SessionHeader session={session} isBusy={isBusy} stopping={stopping} />

      <section class="task-card">
        <div class="task-head">
          <SegmentedTabs
            class="task-tabs"
            ariaLabel="Task workspace view"
            options={taskOptions}
            value={taskTab}
            onChange={(t) => setTaskTab(t)}
          />
          {taskTab === "notebook" && (
            <div class="row-gap task-acts">
              <Button variant="ghost" size="sm" class="task-tb-btn" onClick={() => addCell("code")}>
                <PlusIcon size={12} />
                <span>Code</span>
              </Button>
              <Button variant="ghost" size="sm" class="task-tb-btn" onClick={() => addCell("markdown")}>
                <PlusIcon size={12} />
                <span>MD</span>
              </Button>
              {hasAnyOutputs && (
                <Button
                  variant="ghost"
                  iconOnly
                  size="sm"
                  class="task-tb-btn"
                  onClick={clearAllOutputs}
                  disabled={!nb || Boolean(nb.runningCellId)}
                  title="Clear all outputs"
                  aria-label="Clear all outputs"
                >
                  <TrashIcon size={13} />
                </Button>
              )}
              <Button
                variant="primary"
                size="sm"
                class="task-tb-btn"
                onClick={() => void runAllCells(session.name)}
                disabled={!nb || Boolean(nb.runningCellId)}
              >
                <PlayIcon size={10} />
                <span>All</span>
              </Button>
            </div>
          )}
        </div>

        <div key={taskTab} class="task-body-anim">
          {taskTab === "notebook" && (
            <>
              <div class="nb-path-bar">
                <button
                  class="nb-path-btn"
                  onClick={() => {
                    setShowBind(!showBind);
                    setBindLoc(nb?.location || "local");
                    setBindPath(nb?.path || "");
                  }}
                  title="Click to bind local or remote .ipynb path"
                >
                  <span class="ui-badge tone-muted">{nb?.location || "local"}</span>
                  <span class="nb-path-txt">{nb?.path ? nb.path.split("/").slice(-2).join("/") : "scratch.ipynb"}</span>
                  {nb?.dirty ? <span class="dirty-dot" title="Unsaved changes" aria-label="Unsaved changes" /> : null}
                  <span class="path-edit-hint" aria-hidden="true">
                    <EditIcon size={12} />
                  </span>
                </button>
                <Button
                  variant={nb?.dirty ? "primary" : "ghost"}
                  size="xs"
                  class="nb-save-btn"
                  onClick={() => void saveNotebook(session.name)}
                  disabled={!nb || nb.saving}
                  title="Save notebook (Cmd/Ctrl+S)"
                >
                  <SaveIcon size={12} />
                  <span>{nb?.saving ? "Saving…" : "Save"}</span>
                </Button>
              </div>

              {showBind && (
                <div class="inline-bar">
                  <CustomSelect
                    options={BIND_LOC_OPTIONS}
                    value={bindLoc}
                    ariaLabel="Notebook location"
                    onChange={(val) => setBindLoc(val)}
                  />
                  <input
                    class="input xs grow"
                    placeholder={bindLoc === "local" ? "/path/to/notebook.ipynb" : "content/notebook.ipynb"}
                    value={bindPath}
                    onInput={(e) => setBindPath((e.target as HTMLInputElement).value)}
                  />
                  <Button
                    variant="primary"
                    size="xs"
                    onClick={() => {
                      if (!bindPath.trim()) return;
                      requestOpenBind(bindLoc, bindPath.trim());
                    }}
                  >
                    Open
                  </Button>
                </div>
              )}

              {pendingOpen && (
                <div class="alert-banner warn inline-alert">
                  <span>Unsaved changes in current notebook.</span>
                  <span class="row-gap">
                    <Button
                      variant="primary"
                      size="xs"
                      onClick={async () => {
                        const ok = await saveNotebook(session.name);
                        if (ok) {
                          void openNotebook(session.name, pendingOpen.loc, pendingOpen.path);
                          setPendingOpen(null);
                          setShowBind(false);
                        }
                      }}
                    >
                      Save &amp; Open
                    </Button>
                    <Button
                      variant="danger"
                      size="xs"
                      onClick={() => {
                        void openNotebook(session.name, pendingOpen.loc, pendingOpen.path);
                        setPendingOpen(null);
                        setShowBind(false);
                      }}
                    >
                      Discard
                    </Button>
                    <Button variant="ghost" size="xs" onClick={() => setPendingOpen(null)}>
                      Cancel
                    </Button>
                  </span>
                </div>
              )}

              {nb?.conflict && (
                <div class="alert-banner warn inline-alert">
                  <span>
                    External change detected on <code>{nb.path.split("/").pop()}</code>. Auto-save paused.
                  </span>
                  <span class="row-gap">
                    <Button variant="ghost" size="xs" onClick={() => resolveConflictReload(session.name)}>
                      Reload
                    </Button>
                    <Button variant="danger" size="xs" onClick={() => void saveNotebook(session.name, { force: true })}>
                      Overwrite
                    </Button>
                    <Button
                      variant="ghost"
                      size="xs"
                      onClick={() => {
                        setSaveAsPath(nb.path.replace(/\.ipynb$/i, ".copy.ipynb"));
                        setSaveAsOpen(true);
                      }}
                    >
                      Save Copy
                    </Button>
                  </span>
                </div>
              )}

              {saveAsOpen && (
                <div class="inline-bar">
                  <input
                    class="input xs grow"
                    value={saveAsPath}
                    onInput={(e) => setSaveAsPath((e.target as HTMLInputElement).value)}
                    placeholder="Copy path"
                  />
                  <Button
                    variant="primary"
                    size="xs"
                    onClick={() => {
                      setSaveAsOpen(false);
                      void saveNotebook(session.name, { asPath: saveAsPath.trim() });
                    }}
                  >
                    Save
                  </Button>
                  <Button
                    variant="ghost"
                    iconOnly
                    size="xs"
                    class="cell-icon-btn"
                    onClick={() => setSaveAsOpen(false)}
                    aria-label="Cancel save copy"
                  >
                    <CloseIcon size={12} />
                  </Button>
                </div>
              )}

              {nb?.error && <div class="alert-banner err inline-alert">{nb.error}</div>}

              <div class="nb-scroll">
                {nb?.loading && <div class="muted-note">Loading notebook…</div>}
                {nb?.doc.cells.map((cell, idx) => (
                  <CellView
                    key={cell.id}
                    cell={cell}
                    idx={idx}
                    isLast={idx === nb.doc.cells.length - 1}
                    isRunning={nb.runningCellId === cell.id}
                    runningStartedAt={nb.runningCellId === cell.id ? nb.runningStartedAt : null}
                    isMdEditing={cell.type === "markdown" && editingMd === cell.id}
                    actionsRef={cellActionsRef}
                  />
                ))}
              </div>
            </>
          )}

          {taskTab === "files" && (
            <FilesPanel sessionName={session.name} onOpenNotebook={() => setTaskTab("notebook")} />
          )}

          {taskTab === "log" && (
            <LogTab
              sessionName={session.name}
              consoleItems={consoleItems}
              onRerun={(code) => void rerunFromLog(code)}
              onCopyOutputs={(outs) => void copyOutputs(outs)}
              onInsertAsCell={insertConsoleAsCell}
            />
          )}
        </div>

        <Composer
          session={session}
          isBusy={isBusy}
          runningCellId={nb?.runningCellId ?? null}
          onSwitchTab={setTaskTab}
        />
      </section>
    </div>
  );
}
