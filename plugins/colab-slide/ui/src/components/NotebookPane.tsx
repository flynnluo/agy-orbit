import { Button, CustomSelect } from "@agy-orbit/ui";
import { useState } from "preact/hooks";
import { openLink } from "../bridge";
import { clampPct, fmtDuration, fmtRelativeAge, formatStreamText, isHighMemSession, pctTone } from "../format";
import { GaugeBar, RefreshIcon } from "../icons";
import { highlightCode, renderMarkdown } from "../markdown";
import {
  callUiAction,
  consoleItemsSig,
  drawerTabSig,
  lightboxSrcSig,
  mutateNotebook,
  notebooksSig,
  nowTickSig,
  openNotebook,
  overviewSig,
  resolveConflictReload,
  runAllCells,
  runComposerCommand,
  runNotebookCell,
  saveNotebook,
  showToast,
  stopSession,
  stoppingSetSig,
} from "../state";
import type { ExecOutputEntry, NotebookCell, SessionInfo } from "../types";

const BIND_LOC_OPTIONS = [
  { value: "local", label: "Local .ipynb" },
  { value: "remote", label: "Remote .ipynb" },
] as const;

function OutputBlock({ outputs }: { outputs: ExecOutputEntry[] }) {
  if (!outputs.length) return null;
  return (
    <div class="cell-outputs">
      {outputs.map((o, idx) => {
        if (o.type === "stream") {
          return (
            <pre key={idx} class={`out-stream ${o.name === "stderr" ? "stderr" : ""}`}>
              {formatStreamText(o.text || "")}
            </pre>
          );
        }
        if (o.type === "error") {
          return (
            <pre key={idx} class="out-err">
              {(o.traceback?.join("") || `${o.ename || "Error"}: ${o.evalue || ""}`).trim()}
            </pre>
          );
        }
        return (
          <div key={idx} class="out-display">
            {o.text && <pre class="out-stream">{formatStreamText(o.text)}</pre>}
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
    </div>
  );
}

function ProbeAge({ sampledAt }: { sampledAt: number }) {
  return <span class="probe-age">{fmtRelativeAge(sampledAt, nowTickSig.value)}</span>;
}

export function NotebookPane({ session, paneRole }: { session: SessionInfo; paneRole: "primary" | "secondary" }) {
  const nb = notebooksSig.value[session.name];
  const consoleItems = consoleItemsSig.value[session.name] || [];
  const stopping = stoppingSetSig.value.has(session.name);
  const [confirmStop, setConfirmStop] = useState(false);
  const [editingMd, setEditingMd] = useState<string | null>(null);
  const [showBind, setShowBind] = useState(false);
  const [bindLoc, setBindLoc] = useState<"local" | "remote">("local");
  const [bindPath, setBindPath] = useState("");
  const [saveAsOpen, setSaveAsOpen] = useState(false);
  const [saveAsPath, setSaveAsPath] = useState("");
  const [composer, setComposer] = useState("");
  const [showConsole, setShowConsole] = useState(false);
  const [showProbe, setShowProbe] = useState(false);
  const [probing, setProbing] = useState(false);

  const probe = session.probe;
  const m = probe?.metrics;
  const vramPct = m?.gpu ? clampPct(m.gpu.vramUsedMb, m.gpu.vramTotalMb) : 0;
  const ramPct = m?.ram ? clampPct(m.ram.usedMb, m.ram.totalMb) : 0;
  const diskPct = m?.disk ? clampPct(m.disk.usedGb, m.disk.totalGb) : 0;
  const ka = session.keepAlive;
  const rate = overviewSig.value?.usage.rateHourly;
  const isHm = isHighMemSession(session);

  const triggerProbe = async () => {
    if (probing) return;
    setProbing(true);
    try {
      await callUiAction("probe_now", { sessionName: session.name });
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      window.setTimeout(() => setProbing(false), 320);
    }
  };

  const addCell = (type: "code" | "markdown", afterIdx?: number) => {
    const id = `c-${Math.random().toString(36).slice(2, 8)}`;
    const cell: NotebookCell =
      type === "code"
        ? { id, type: "code", source: "", metadata: {}, collapsed: false, executionCount: null, outputs: [] }
        : { id, type: "markdown", source: "## Notes\n", metadata: {}, collapsed: false };
    mutateNotebook(session.name, (cells) => {
      if (afterIdx === undefined) return [...cells, cell];
      cells.splice(afterIdx + 1, 0, cell);
      return cells;
    });
    if (type === "markdown") setEditingMd(id);
  };

  const moveCell = (idx: number, delta: number) => {
    mutateNotebook(session.name, (cells) => {
      const tgt = idx + delta;
      if (tgt < 0 || tgt >= cells.length) return cells;
      const [it] = cells.splice(idx, 1);
      cells.splice(tgt, 0, it);
      return cells;
    });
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

  const submitComposer = async () => {
    const text = composer.trim();
    if (!text) return;
    setComposer("");
    try {
      await runComposerCommand(session.name, text);
      if (!text.startsWith("/")) setShowConsole(true);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const openWeb = async () => {
    try {
      const res = await callUiAction<{ url: string }>("get_url", { sessionName: session.name });
      if (res.url) await openLink(res.url);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const toggleKeepAlive = async () => {
    try {
      await callUiAction("keepalive_update", {
        sessionName: session.name,
        enabled: !ka?.enabled,
        mode: ka?.mode || overviewSig.value?.settings.defaultKeepAliveMode || "kernel",
      });
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const insertConsoleAsCell = (code: string) => {
    const id = `c-${Math.random().toString(36).slice(2, 8)}`;
    mutateNotebook(session.name, (cells) => [
      ...cells,
      { id, type: "code", source: code, metadata: {}, collapsed: false, executionCount: null, outputs: [] },
    ]);
    showToast("Inserted into notebook.");
  };

  return (
    <div class={`nb-pane pane-${paneRole}`}>
      <div class="hw-capsule">
        <div class="cap-top">
          <div class="cap-left">
            <span class={`led ${session.status === "busy" ? "busy" : "ok"}`} />
            <span class="cap-title">{session.name}</span>
            <span class="code-tag tone-info">{session.hardwareLabel}</span>
            {isHm && <span class="hm-badge" title="High-RAM machine shape">HM</span>}
            {typeof rate === "number" && <span class="cap-rate">{rate.toFixed(2)}/h</span>}
          </div>
          <button
            class={`cap-probe-btn ${showProbe ? "active" : ""}`}
            onClick={() => setShowProbe(!showProbe)}
            aria-expanded={showProbe}
            title="Toggle detailed VM telemetry"
          >
            {m?.gpu && (
              <span class="bar-chip">
                <span class="bar-lbl">VRAM</span>
                <span class="micro-track">
                  <span class={`micro-fill ${pctTone(vramPct)}`} style={{ width: `${vramPct.toFixed(1)}%` }} />
                </span>
                <span class="bar-pct">{Math.round(vramPct)}%</span>
              </span>
            )}
            {m?.ram && (
              <span class="bar-chip">
                <span class="bar-lbl">RAM</span>
                <span class="micro-track">
                  <span class={`micro-fill ${pctTone(ramPct)}`} style={{ width: `${ramPct.toFixed(1)}%` }} />
                </span>
                <span class="bar-pct">{Math.round(ramPct)}%</span>
              </span>
            )}
            {!m?.gpu && !m?.ram && (
              <span class="bar-lbl">{probe?.ok === false && !probe?.skipped ? "Probe err" : "Probe —"}</span>
            )}
            <span class="probe-chev" aria-hidden="true">{showProbe ? "▾" : "▸"}</span>
          </button>
        </div>
        <div class="cap-acts">
          <button
            class={`ka-pill ${ka?.enabled ? "on" : ""}`}
            onClick={() => void toggleKeepAlive()}
            aria-pressed={Boolean(ka?.enabled)}
            title="Toggle Keep-Alive"
          >
            KA {ka?.enabled ? "ON" : "OFF"}
          </button>
          <Button variant="ghost" size="xs" onClick={() => void triggerProbe()} aria-busy={probing} title="Probe telemetry">
            {probing ? "Probing…" : "Probe"}
          </Button>
          <Button variant="ghost" size="xs" onClick={() => void openWeb()} title="Open Colab Web">Web</Button>
          <Button variant="ghost" size="xs" onClick={() => void callUiAction("restart_kernel", { sessionName: session.name })} title="Restart Kernel" aria-label="Restart Kernel">
            ↺
          </Button>
          {session.status === "busy" && (
            <Button variant="ghost" size="xs" tone="warn" onClick={() => void callUiAction("interrupt", { sessionName: session.name })}>
              Stop Run
            </Button>
          )}
          <span class="grow" />
          {confirmStop ? (
            <span class="confirm-inline">
              <Button variant="danger" size="xs" disabled={stopping} onClick={() => { setConfirmStop(false); void stopSession(session.name); }}>
                {stopping ? "Stopping…" : "Confirm"}
              </Button>
              <Button variant="ghost" size="xs" onClick={() => setConfirmStop(false)} aria-label="Cancel stop">✕</Button>
            </span>
          ) : (
            <Button variant="ghost" size="xs" tone="danger" disabled={stopping} onClick={() => setConfirmStop(true)}>
              {stopping ? "…" : "Stop"}
            </Button>
          )}
        </div>
        {showProbe && (
          <div class="probe-drawer">
            <div class="probe-head">
              <span class="probe-head-left">
                <span class="probe-title">Telemetry</span>
                {probe?.source && (
                  <span class={`code-tag tone-${probe.source === "ssh" ? "ok" : "info"}`}>
                    {probe.source.toUpperCase()}
                  </span>
                )}
                {probe?.sampledAt ? <ProbeAge sampledAt={probe.sampledAt} /> : null}
              </span>
              <Button
                variant="ghost"
                iconOnly
                size="xs"
                aria-busy={probing}
                onClick={() => void triggerProbe()}
                title="Refresh telemetry"
                aria-label="Refresh telemetry"
              >
                <RefreshIcon size={12} class={probing ? "orbit-spin-smooth" : undefined} />
              </Button>
            </div>
            {(probe?.sshWarning || (probe?.ok === false && probe?.error)) && (
              <div class="probe-note">{probe.sshWarning || probe.error}</div>
            )}
            {m ? (
              <div class="probe-grid">
                {m.gpu && (
                  <div class="probe-tile">
                    <div class="probe-tile-head">
                      <span>GPU</span>
                      <span class="probe-model" title={m.gpu.name}>{m.gpu.name}</span>
                    </div>
                    <div class="probe-val">
                      {(m.gpu.vramUsedMb / 1024).toFixed(1)} / {(m.gpu.vramTotalMb / 1024).toFixed(1)} GB
                    </div>
                    <GaugeBar pct={vramPct} />
                    <div class="probe-meta">Util {Math.round(m.gpu.utilPct)}% · Temp {Math.round(m.gpu.tempC)}°C</div>
                  </div>
                )}
                {m.ram && (
                  <div class="probe-tile">
                    <div class="probe-tile-head">
                      <span>RAM</span>
                      <span class="probe-meta">{Math.round(ramPct)}%</span>
                    </div>
                    <div class="probe-val">
                      {(m.ram.usedMb / 1024).toFixed(1)} / {(m.ram.totalMb / 1024).toFixed(1)} GB
                    </div>
                    <GaugeBar pct={ramPct} />
                    <div class="probe-meta">Host memory</div>
                  </div>
                )}
                {m.disk && (
                  <div class="probe-tile">
                    <div class="probe-tile-head">
                      <span>Disk</span>
                      <span class="probe-meta">{m.disk.path}</span>
                    </div>
                    <div class="probe-val">
                      {m.disk.usedGb.toFixed(1)} / {m.disk.totalGb.toFixed(1)} GB
                    </div>
                    <GaugeBar pct={diskPct} />
                    <div class="probe-meta">{m.disk.freeGb.toFixed(1)} GB free</div>
                  </div>
                )}
                <div class="probe-tile">
                  <div class="probe-tile-head">
                    <span>System</span>
                    <span class={`code-tag tone-${m.driveMounted ? "ok" : "muted"}`}>
                      {m.driveMounted ? "Drive ON" : "Drive OFF"}
                    </span>
                  </div>
                  <div class="probe-kv">
                    <span>Load</span>
                    <span>{m.loadAvg ? m.loadAvg.map((v) => v.toFixed(2)).join(" / ") : "—"}</span>
                  </div>
                  <div class="probe-kv">
                    <span>Uptime</span>
                    <span>{fmtDuration(m.uptimeSec)}</span>
                  </div>
                  <div class="probe-kv">
                    <span>Python</span>
                    <span>{m.pythonVersion || "—"}</span>
                  </div>
                </div>
              </div>
            ) : (
              <div class="muted-note">No probe snapshot yet — click ↻ to sample telemetry.</div>
            )}
          </div>
        )}
      </div>

      <div class="nb-toolbar">
        <button class="nb-path-btn" onClick={() => { setShowBind(!showBind); setBindLoc(nb?.location || "local"); setBindPath(nb?.path || ""); }} title="Bind local or remote .ipynb path">
          <span class="code-tag tone-muted">{nb?.location || "local"}</span>
          <span class="nb-path-txt">{nb?.path ? nb.path.split("/").slice(-2).join("/") : "scratch.ipynb"}</span>
          {nb?.dirty ? <span class="dirty-dot" title="Unsaved changes">●</span> : null}
        </button>
        <div class="row-gap">
          <Button variant="ghost" size="xs" onClick={() => void saveNotebook(session.name)} disabled={!nb || nb.saving}>
            {nb?.saving ? "Saving…" : "Save"}
          </Button>
          <Button variant="ghost" size="xs" onClick={() => addCell("code")}>+ Code</Button>
          <Button variant="ghost" size="xs" onClick={() => addCell("markdown")}>+ MD</Button>
          <Button variant="primary" size="xs" onClick={() => void runAllCells(session.name)} disabled={!nb || Boolean(nb.runningCellId)}>
            ▶ All
          </Button>
          <Button variant="ghost" size="xs" active={showConsole} onClick={() => setShowConsole(!showConsole)}>
            Log {consoleItems.length ? `(${consoleItems.length})` : ""}
          </Button>
        </div>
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
              void openNotebook(session.name, bindLoc, bindPath.trim());
              setShowBind(false);
            }}
          >
            Open
          </Button>
        </div>
      )}

      {nb?.conflict && (
        <div class="alert-banner warn">
          <span>External change detected on <code>{nb.path.split("/").pop()}</code>. Auto-save paused.</span>
          <span class="row-gap">
            <Button variant="ghost" size="xs" onClick={() => resolveConflictReload(session.name)}>Reload</Button>
            <Button variant="danger" size="xs" onClick={() => void saveNotebook(session.name, { force: true })}>Overwrite</Button>
            <Button variant="ghost" size="xs" onClick={() => { setSaveAsPath(nb.path.replace(/\.ipynb$/i, ".copy.ipynb")); setSaveAsOpen(true); }}>Save Copy</Button>
          </span>
        </div>
      )}

      {saveAsOpen && (
        <div class="inline-bar">
          <input class="input xs grow" value={saveAsPath} onInput={(e) => setSaveAsPath((e.target as HTMLInputElement).value)} placeholder="Copy path" />
          <Button variant="primary" size="xs" onClick={() => { setSaveAsOpen(false); void saveNotebook(session.name, { asPath: saveAsPath.trim() }); }}>Save</Button>
          <Button variant="ghost" size="xs" onClick={() => setSaveAsOpen(false)}>✕</Button>
        </div>
      )}

      {nb?.error && <div class="alert-banner err">{nb.error}</div>}

      <div class="nb-scroll">
        {nb?.loading && <div class="muted-note">Loading notebook…</div>}
        {nb?.doc.cells.map((cell, idx) => {
          const isRunning = nb.runningCellId === cell.id;
          const isMd = cell.type === "markdown";
          const isMdEditing = isMd && editingMd === cell.id;
          return (
            <div key={cell.id} class={`nb-cell ${cell.type} ${isRunning ? "running" : ""} ${cell.collapsed ? "collapsed" : ""}`}>
              <div class="cell-head">
                <button class="cell-gutter" onClick={() => toggleCollapse(cell.id)} title="Collapse/expand">
                  {cell.collapsed ? "▸" : "▾"} {isMd ? "MD" : `[${isRunning ? "*" : cell.executionCount ?? " "}]`}
                </button>
                <span class="grow" />
                {!isMd && (
                  <Button variant="ghost" size="xs" disabled={isRunning} onClick={() => void runNotebookCell(session.name, cell.id)} title="Run cell">
                    {isRunning ? "…" : "▶"}
                  </Button>
                )}
                {isMd && (
                  <Button variant="ghost" size="xs" onClick={() => setEditingMd(isMdEditing ? null : cell.id)}>
                    {isMdEditing ? "Preview" : "Edit"}
                  </Button>
                )}
                <Button variant="ghost" size="xs" disabled={idx === 0} onClick={() => moveCell(idx, -1)}>↑</Button>
                <Button variant="ghost" size="xs" disabled={idx === nb.doc.cells.length - 1} onClick={() => moveCell(idx, 1)}>↓</Button>
                <Button variant="ghost" size="xs" onClick={() => addCell("code", idx)} title="Insert code below">+</Button>
                <Button variant="ghost" size="xs" tone="danger" onClick={() => deleteCell(cell.id)} title="Delete cell">✕</Button>
              </div>
              {!cell.collapsed && (
                <>
                  {isMd ? (
                    isMdEditing ? (
                      <textarea
                        class="cell-editor"
                        rows={Math.max(3, cell.source.split("\n").length)}
                        value={cell.source}
                        onInput={(e) => updateSource(cell.id, (e.target as HTMLTextAreaElement).value)}
                        onKeyDown={(e) => {
                          if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
                            e.preventDefault();
                            setEditingMd(null);
                          }
                        }}
                      />
                    ) : (
                      <div
                        class="md-body"
                        onDblClick={() => setEditingMd(cell.id)}
                        dangerouslySetInnerHTML={{ __html: renderMarkdown(cell.source) }}
                      />
                    )
                  ) : (
                    <>
                      <div class="code-cell-wrap">
                        <textarea
                          class="cell-editor code"
                          rows={Math.max(2, cell.source.split("\n").length)}
                          value={cell.source}
                          spellcheck={false}
                          onInput={(e) => updateSource(cell.id, (e.target as HTMLTextAreaElement).value)}
                          onKeyDown={(e) => {
                            if ((e.metaKey || e.ctrlKey || e.shiftKey) && e.key === "Enter") {
                              e.preventDefault();
                              void runNotebookCell(session.name, cell.id);
                            }
                          }}
                        />
                        {cell.source.trim() && (
                          <pre
                            class="code-preview-hl"
                            aria-hidden="true"
                            dangerouslySetInnerHTML={{ __html: highlightCode(cell.source) + "\n" }}
                          />
                        )}
                      </div>
                      <OutputBlock outputs={cell.outputs || []} />
                    </>
                  )}
                </>
              )}
            </div>
          );
        })}

        {showConsole && (
          <div class="console-rail">
            <div class="card-head">
              <span>Execution Stream · {consoleItems.length}</span>
              <Button variant="ghost" size="xs" onClick={() => (drawerTabSig.value = "files")}>Files</Button>
            </div>
            {consoleItems.length === 0 && <div class="muted-note">No runs yet.</div>}
            {consoleItems.slice(-20).map((it) => (
              <div key={it.id} class={`stream-card ${it.status}`}>
                <div class="row-between">
                  <span class="xs-txt"><b>{it.label}</b> · {it.origin} · {it.status}</span>
                  {it.code && (
                    <Button variant="ghost" size="xs" onClick={() => insertConsoleAsCell(it.code!)}>
                      + Cell
                    </Button>
                  )}
                </div>
                <OutputBlock outputs={it.outputs} />
              </div>
            ))}
          </div>
        )}
      </div>

      <form
        class="composer orbit-glass-bar"
        onSubmit={(e) => {
          e.preventDefault();
          void submitComposer();
        }}
      >
        <input
          class="input composer-in"
          placeholder="Python / !shell / /agy / /ctx / /help"
          value={composer}
          onInput={(e) => setComposer((e.target as HTMLInputElement).value)}
        />
        <Button variant="primary" size="sm" type="submit">Run</Button>
      </form>
    </div>
  );
}
