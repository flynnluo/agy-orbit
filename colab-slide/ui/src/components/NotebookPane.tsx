import { Button, CustomSelect, Popover, SegmentedTabs, type TabOption } from "../kit";
import { useEffect, useRef, useState } from "preact/hooks";
import { openLink } from "../bridge";
import {
  clampPct,
  copyText,
  fmtClockTime,
  fmtCountdown,
  fmtDurationMs,
  fmtExactUptime,
  fmtRelativeAge,
  formatStreamText,
  isHighMemSession,
  pctTone,
} from "../format";
import {
  ActivityIcon,
  ArrowDownIcon,
  ArrowUpIcon,
  ChevronIcon,
  CloseIcon,
  CopyIcon,
  EditIcon,
  ExternalIcon,
  FlatCheckbox,
  GaugeBar,
  PlayIcon,
  PlusIcon,
  RefreshIcon,
  RotateIcon,
  SaveIcon,
  StopSquareIcon,
  TerminalIcon,
  TrashIcon,
} from "../icons";
import { highlightCode, renderMarkdown } from "../markdown";
import {
  callUiAction,
  clearConsole,
  consoleItemsSig,
  executeComposer,
  lightboxSrcSig,
  loadComposerHistory,
  mutateNotebook,
  notebooksSig,
  nowTickSig,
  openNotebook,
  overviewSig,
  pushComposerHistory,
  resolveConflictReload,
  runAllCells,
  runNotebookCell,
  saveNotebook,
  showToast,
  SLASH_COMMANDS,
  stopSession,
  stoppingSetSig,
  type SlashCommandDef,
} from "../state";
import type { ExecOutputEntry, KeepAliveMode, NotebookCell, SessionInfo } from "../types";
import { FilesPanel } from "./FilesPanel";

type TaskTab = "notebook" | "files" | "log";
type LogFilter = "all" | "error" | "agent" | "sidebar";

const BIND_LOC_OPTIONS = [
  { value: "local", label: "Local .ipynb" },
  { value: "remote", label: "Remote .ipynb" },
] as const;

const AWAKE_MODE_OPTIONS = [
  { value: "kernel" as KeepAliveMode, label: "Kernel" },
  { value: "ssh" as KeepAliveMode, label: "SSH" },
] as const;

const CMD_GROUPS: ReadonlyArray<SlashCommandDef["group"]> = ["Runtime", "Files", "Control", "AGY"];

function OutputBlock({ outputs, onCopy }: { outputs: ExecOutputEntry[]; onCopy?: () => void }) {
  if (!outputs.length) return null;
  return (
    <div class="cell-outputs">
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

function ProbeUptime({ uptimeSec, sampledAt }: { uptimeSec?: number | null; sampledAt?: number }) {
  return <span class="probe-mono">{fmtExactUptime(uptimeSec, sampledAt, nowTickSig.value)}</span>;
}

function AwakeCountdown({ nextPingAt }: { nextPingAt: number }) {
  return <span>Next in {fmtCountdown(nextPingAt, nowTickSig.value)}</span>;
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
  const [pendingOpen, setPendingOpen] = useState<{ loc: "local" | "remote"; path: string } | null>(null);
  const [saveAsOpen, setSaveAsOpen] = useState(false);
  const [saveAsPath, setSaveAsPath] = useState("");
  const [composer, setComposer] = useState("");
  const [cmdMenuForced, setCmdMenuForced] = useState(false);
  const [cmdSelIdx, setCmdSelIdx] = useState(0);
  const [cmdHistory, setCmdHistory] = useState<string[]>(() => loadComposerHistory());
  const [histCursor, setHistCursor] = useState<number | null>(null);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  const composerWrapRef = useRef<HTMLFormElement>(null);
  const cmdListRef = useRef<HTMLDivElement>(null);
  const lastPtrRef = useRef({ x: -1, y: -1 });
  const [taskTab, setTaskTab] = useState<TaskTab>("notebook");
  const [logFilter, setLogFilter] = useState<LogFilter>("all");
  const [showProbe, setShowProbe] = useState(false);
  const [probing, setProbing] = useState(false);
  const [showAwake, setShowAwake] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [renameDraft, setRenameDraft] = useState(session.name);
  const pollInFlightRef = useRef(false);
  const sampledAtRef = useRef<number>(0);

  const probe = session.probe;
  sampledAtRef.current = probe?.sampledAt || 0;
  const probeIntervalSec = overviewSig.value?.settings.probeIntervalSec ?? 60;

  useEffect(() => {
    setRenameDraft(session.name);
    setRenaming(false);
  }, [session.name]);

  // Keep telemetry micro-bars live even when the drawer is collapsed.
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
    const id = window.setInterval(pollOnce, intervalMs);
    const onVis = () => {
      if (!document.hidden && Date.now() - sampledAtRef.current >= intervalMs) {
        pollOnce();
      }
    };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      cancelled = true;
      window.clearInterval(id);
      document.removeEventListener("visibilitychange", onVis);
    };
  }, [session.name, probeIntervalSec]);

  const m = probe?.metrics;
  const vramPct = m?.gpu ? clampPct(m.gpu.vramUsedMb, m.gpu.vramTotalMb) : 0;
  const ramPct = m?.ram ? clampPct(m.ram.usedMb, m.ram.totalMb) : 0;
  const diskPct = m?.disk ? clampPct(m.disk.usedGb, m.disk.totalGb) : 0;
  const ka = session.keepAlive;
  const isHm = isHighMemSession(session);

  const probeTitleParts: string[] = [];
  if (m?.gpu) {
    probeTitleParts.push(
      `${m.gpu.name}: ${(m.gpu.vramUsedMb / 1024).toFixed(1)}/${(m.gpu.vramTotalMb / 1024).toFixed(1)} GB · ${Math.round(m.gpu.utilPct)}% · ${Math.round(m.gpu.tempC)}°C`,
    );
  }
  if (m?.tpu) probeTitleParts.push(`TPU ${m.tpu.name} (${m.tpu.devices})`);
  if (m?.ram) {
    probeTitleParts.push(
      `RAM ${(m.ram.usedMb / 1024).toFixed(1)}/${(m.ram.totalMb / 1024).toFixed(1)} GB${m.cpu?.cores ? ` · ${m.cpu.cores} vCPU` : ""}`,
    );
  }
  const probeTooltip = probeTitleParts.length > 0 ? probeTitleParts.join("\n") : "Toggle VM telemetry details";

  const awakeFallback = ka?.lastResult === "ok_kernel_fallback";
  const awakeWarn = Boolean(ka?.enabled && (awakeFallback || (ka.consecutiveFailures || 0) > 0));
  const awakeErr = Boolean(!ka?.enabled && ka?.lastResult === "error");
  const awakeCls = awakeErr ? "err" : awakeWarn ? "warn" : ka?.enabled ? "on" : "";
  const awakeStatusTag = awakeErr
    ? { label: "ERROR", tone: "err" }
    : awakeFallback
      ? { label: "FALLBACK", tone: "warn" }
      : ka?.enabled
        ? { label: "ON", tone: "ok" }
        : { label: "OFF", tone: "muted" };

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

  const commitRename = async () => {
    const next = renameDraft.trim();
    setRenaming(false);
    if (!next || next === session.name) {
      setRenameDraft(session.name);
      return;
    }
    try {
      await callUiAction("rename_session", { oldName: session.name, newName: next });
      showToast(`Renamed to '${next}'.`);
    } catch (err) {
      setRenameDraft(session.name);
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const updateAwake = async (patch: Partial<{ enabled: boolean; mode: KeepAliveMode; intervalMin: number; maxHours: number; stopOnExpire: boolean }>) => {
    try {
      await callUiAction("keepalive_update", {
        sessionName: session.name,
        enabled: patch.enabled ?? Boolean(ka?.enabled),
        mode: patch.mode ?? ka?.mode ?? overviewSig.value?.settings.defaultKeepAliveMode ?? "kernel",
        intervalMin: patch.intervalMin ?? ka?.intervalMin ?? overviewSig.value?.settings.defaultKeepAliveIntervalMin ?? 10,
        maxHours: patch.maxHours ?? ka?.maxHours ?? overviewSig.value?.settings.defaultKeepAliveMaxHours ?? 4,
        stopOnExpire: patch.stopOnExpire ?? Boolean(ka?.stopOnExpire),
      });
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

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

  const slashMatch = /^\/([a-z-]*)$/i.exec(composer);
  const menuOpen = Boolean(cmdMenuForced || slashMatch);
  const menuQuery = (slashMatch ? slashMatch[1] : "").toLowerCase();
  const matchedCmds: ReadonlyArray<SlashCommandDef> = menuOpen
    ? SLASH_COMMANDS.filter((c) => !menuQuery || c.cmd.slice(1).includes(menuQuery) || c.desc.toLowerCase().includes(menuQuery))
    : [];
  const groupedCmds = CMD_GROUPS.map((group) => ({
    group,
    items: matchedCmds.filter((c) => c.group === group),
  })).filter((g) => g.items.length > 0);
  const filteredCmds: ReadonlyArray<SlashCommandDef> = groupedCmds.flatMap((g) => g.items);

  useEffect(() => {
    setCmdSelIdx(0);
  }, [menuQuery, menuOpen]);

  useEffect(() => {
    if (!menuOpen) return;
    const el = cmdListRef.current?.querySelector<HTMLElement>(`[data-cmd-idx="${cmdSelIdx}"]`);
    el?.scrollIntoView({ block: "nearest" });
  }, [cmdSelIdx, menuOpen, menuQuery]);

  useEffect(() => {
    if (!cmdMenuForced) return;
    const onDown = (ev: MouseEvent) => {
      if (!composerWrapRef.current?.contains(ev.target as Node)) setCmdMenuForced(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [cmdMenuForced]);

  const submitComposer = async (overrideText?: string, opts?: { clearAndRecord?: boolean }) => {
    const text = (overrideText ?? composer).trim();
    if (!text) return;
    if (overrideText === undefined || opts?.clearAndRecord) {
      setComposer("");
      setCmdMenuForced(false);
      setHistCursor(null);
      setCmdHistory(pushComposerHistory(text));
      if (composerRef.current) composerRef.current.style.height = "auto";
    }
    try {
      const res = await executeComposer(session.name, text);
      if (res.switchTab) setTaskTab(res.switchTab);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const pickCommand = (item: SlashCommandDef, completeOnly = false) => {
    if (!completeOnly && item.instantRun) {
      void submitComposer(item.cmd, { clearAndRecord: true });
      return;
    }
    const val = item.requiresArgs || item.args ? `${item.cmd} ` : item.cmd;
    setComposer(val);
    setCmdMenuForced(false);
    setHistCursor(null);
    requestAnimationFrame(() => {
      const el = composerRef.current;
      if (!el) return;
      el.focus();
      el.selectionStart = el.selectionEnd = val.length;
      syncComposerHeight(el);
    });
  };

  const syncComposerHeight = (el: HTMLTextAreaElement) => {
    el.style.height = "auto";
    el.style.height = `${Math.min(96, Math.max(26, el.scrollHeight))}px`;
  };

  const openWeb = async () => {
    if (session.webUrl) {
      await openLink(session.webUrl);
      return;
    }
    try {
      const res = await callUiAction<{ url: string }>("get_url", { sessionName: session.name });
      if (res.url) await openLink(res.url);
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
    setTaskTab("notebook");
    showToast("Inserted into notebook.");
  };

  const copyOutputs = async (outputs: ExecOutputEntry[]) => {
    const txt = outputs
      .map((o) => (o.type === "stream" ? formatStreamText(o.text || "") : o.type === "error" ? (o.traceback?.join("") || `${o.ename}: ${o.evalue}`) : o.text || ""))
      .join("\n")
      .trim();
    if (!txt) {
      showToast("No text output to copy.");
      return;
    }
    const ok = await copyText(txt);
    showToast(ok ? "Copied output." : "Copy failed.");
  };

  const filteredConsole = consoleItems.filter((it) => {
    if (logFilter === "error") return it.status === "error";
    if (logFilter === "agent") return it.origin === "agent";
    if (logFilter === "sidebar") return it.origin === "sidebar";
    return true;
  });

  return (
    <div class={`nb-pane pane-${paneRole}`}>
      <section class="session-card">
        <div class="cap-top">
          <div class="cap-left">
            <span class={`led ${session.status === "busy" ? "busy" : "ok"}`} />
            {renaming ? (
              <input
                class="cap-rename-in"
                value={renameDraft}
                autoFocus
                onInput={(e) => setRenameDraft((e.target as HTMLInputElement).value)}
                onBlur={() => void commitRename()}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void commitRename();
                  if (e.key === "Escape") {
                    setRenameDraft(session.name);
                    setRenaming(false);
                  }
                }}
              />
            ) : (
              <span class="cap-title-wrap">
                <span class="cap-title" onDblClick={() => setRenaming(true)} title="Double-click to rename session">
                  {session.name}
                </span>
                <button
                  type="button"
                  class="cap-rename-btn"
                  onClick={() => setRenaming(true)}
                  title="Rename session"
                  aria-label="Rename session"
                >
                  <EditIcon size={12} />
                </button>
              </span>
            )}
            <span class="code-tag tone-muted">{session.hardwareLabel}</span>
            {isHm && <span class="hm-badge" title="High-RAM machine shape">HM</span>}
          </div>
          <button
            class={`cap-probe-btn ${showProbe ? "active" : ""}`}
            onClick={() => setShowProbe(!showProbe)}
            aria-expanded={showProbe}
            title={probeTooltip}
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
            {!m?.gpu && m?.tpu && (
              <span class="bar-chip">
                <span class="code-tag tone-info">TPU×{m.tpu.devices}</span>
              </span>
            )}
            {(m?.gpu || m?.tpu) && m?.ram && <span class="bar-sep" aria-hidden="true" />}
            {m?.ram && (
              <span class="bar-chip">
                <span class="bar-lbl">RAM</span>
                <span class="micro-track">
                  <span class={`micro-fill ${pctTone(ramPct)}`} style={{ width: `${ramPct.toFixed(1)}%` }} />
                </span>
                <span class="bar-pct">{Math.round(ramPct)}%</span>
              </span>
            )}
            {!m?.gpu && !m?.tpu && !m?.ram && (
              <span class="bar-lbl">{probe?.ok === false && !probe?.skipped ? "Telemetry err" : "Telemetry"}</span>
            )}
            <span class="probe-chev" aria-hidden="true">
              <ChevronIcon size={12} dir={showProbe ? "down" : "right"} />
            </span>
          </button>
        </div>

        <div class="cap-acts">
          <Popover
            open={showAwake}
            onOpenChange={setShowAwake}
            align="start"
            class="awake-pop-card"
            trigger={
              <button
                type="button"
                class={`awake-pill ${awakeCls}`}
                onClick={() => setShowAwake((v) => !v)}
                aria-expanded={showAwake}
                title="Configure Awake (keep-alive) for this session"
              >
                <ActivityIcon size={12} />
                <span>{ka?.enabled ? `Awake · ${ka.intervalMin}m` : "Awake"}</span>
              </button>
            }
          >
            <div class="awake-pop-head">
              <span class="row-gap">
                <b>Keep Awake</b>
                <span class={`code-tag tone-${awakeStatusTag.tone}`}>{awakeStatusTag.label}</span>
              </span>
              <Button
                variant={ka?.enabled ? "subtle" : "primary"}
                size="xs"
                onClick={() => void updateAwake({ enabled: !ka?.enabled })}
              >
                {ka?.enabled ? "Turn Off" : "Turn On"}
              </Button>
            </div>
            <div class="awake-pop-row">
              <span class="awake-lbl">Mode</span>
              <SegmentedTabs
                options={AWAKE_MODE_OPTIONS}
                value={ka?.mode || overviewSig.value?.settings.defaultKeepAliveMode || "kernel"}
                ariaLabel="Keep-awake mode"
                class="cs-mode-tabs"
                onChange={(mode) => void updateAwake({ mode })}
              />
            </div>
            <div class="awake-pop-row">
              <span class="awake-lbl">Interval</span>
              <span class="row-gap">
                <input
                  type="number"
                  class="input xs num"
                  min={2}
                  max={30}
                  value={ka?.intervalMin ?? 10}
                  onChange={(e) => {
                    const v = Number((e.target as HTMLInputElement).value);
                    if (Number.isFinite(v)) void updateAwake({ intervalMin: Math.min(30, Math.max(2, Math.round(v))) });
                  }}
                />
                <span class="muted">min</span>
                <input
                  type="number"
                  class="input xs num"
                  min={0.5}
                  max={24}
                  step={0.5}
                  value={ka?.maxHours ?? 4}
                  onChange={(e) => {
                    const v = Number((e.target as HTMLInputElement).value);
                    if (Number.isFinite(v)) void updateAwake({ maxHours: Math.min(24, Math.max(0.5, v)) });
                  }}
                />
                <span class="muted">h</span>
              </span>
            </div>
            <FlatCheckbox
              checked={Boolean(ka?.stopOnExpire)}
              onChange={(checked) => void updateAwake({ stopOnExpire: checked })}
            >
              Stop VM when max duration expires
            </FlatCheckbox>
            <div class="awake-pop-foot">
              <span>{ka?.enabled && ka?.nextPingAt ? <AwakeCountdown nextPingAt={ka.nextPingAt} /> : "Idle timer paused"}</span>
              {ka?.lastResult && <span class="probe-mono">{ka.lastResult}</span>}
            </div>
            {ka?.lastError && <div class="muted-note err-text">{ka.lastError}</div>}
          </Popover>
          <Button variant="ghost" size="xs" class="cap-act-btn" onClick={() => void openWeb()} title="Open runtime in Colab Web">
            <span>Web</span>
            <ExternalIcon size={12} />
          </Button>
          <Button variant="ghost" size="xs" class="cap-act-btn" onClick={() => void callUiAction("restart_kernel", { sessionName: session.name })} title="Restart Kernel" aria-label="Restart Kernel">
            <RotateIcon size={12} />
            <span>Restart</span>
          </Button>
          {session.status === "busy" && (
            <Button variant="ghost" size="xs" tone="warn" class="cap-act-btn" onClick={() => void callUiAction("interrupt", { sessionName: session.name })}>
              <StopSquareIcon size={10} />
              <span>Stop Run</span>
            </Button>
          )}
          <span class="grow" />
          {confirmStop ? (
            <span class="confirm-inline">
              <Button variant="danger" size="xs" class="stop-btn is-confirm" disabled={stopping} onClick={() => { setConfirmStop(false); void stopSession(session.name); }}>
                {stopping ? "Stopping…" : "Confirm Stop"}
              </Button>
              <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn" onClick={() => setConfirmStop(false)} aria-label="Cancel stop">
                <CloseIcon size={12} />
              </Button>
            </span>
          ) : (
            <button
              type="button"
              class="stop-btn"
              disabled={stopping}
              onClick={() => setConfirmStop(true)}
              title="Terminate this Colab runtime"
            >
              <StopSquareIcon size={10} />
              <span>{stopping ? "…" : "Stop"}</span>
            </button>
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
                variant="subtle"
                iconOnly
                size="sm"
                aria-busy={probing}
                onClick={() => void triggerProbe()}
                title="Refresh telemetry"
                aria-label="Refresh telemetry"
              >
                <RefreshIcon size={14} class={probing ? "orbit-spin-smooth" : undefined} />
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
                      <span class="probe-pct">{Math.round(vramPct)}%</span>
                    </div>
                    <div class="probe-val">
                      {(m.gpu.vramUsedMb / 1024).toFixed(1)} / {(m.gpu.vramTotalMb / 1024).toFixed(1)} GB
                    </div>
                    <GaugeBar pct={vramPct} />
                    <div class="probe-meta-row">
                      <span>Util {Math.round(m.gpu.utilPct)}% · {Math.round(m.gpu.tempC)}°C</span>
                      <span class="probe-mono" title={m.gpu.name}>{m.gpu.name}</span>
                    </div>
                  </div>
                )}
                {!m.gpu && m.tpu && (
                  <div class="probe-tile">
                    <div class="probe-tile-head">
                      <span>TPU</span>
                      <span class="code-tag tone-info">{m.tpu.devices} dev</span>
                    </div>
                    <div class="probe-val">{m.tpu.name}</div>
                    <div class="probe-meta-row"><span>Accelerator detected</span></div>
                  </div>
                )}
                {m.ram && (
                  <div class="probe-tile">
                    <div class="probe-tile-head">
                      <span>RAM</span>
                      <span class="probe-pct">{Math.round(ramPct)}%</span>
                    </div>
                    <div class="probe-val">
                      {(m.ram.usedMb / 1024).toFixed(1)} / {(m.ram.totalMb / 1024).toFixed(1)} GB
                    </div>
                    <GaugeBar pct={ramPct} />
                    <div class="probe-meta-row">
                      <span>Host memory{m.cpu?.cores ? ` · ${m.cpu.cores} vCPU` : ""}</span>
                    </div>
                  </div>
                )}
                {m.disk && (
                  <div class="probe-tile">
                    <div class="probe-tile-head">
                      <span>Disk</span>
                      <span class="probe-pct">{Math.round(diskPct)}%</span>
                    </div>
                    <div class="probe-val">
                      {m.disk.usedGb.toFixed(1)} / {m.disk.totalGb.toFixed(1)} GB
                    </div>
                    <GaugeBar pct={diskPct} />
                    <div class="probe-meta-row">
                      <span>{m.disk.freeGb.toFixed(1)} GB free</span>
                      <span class="probe-mono" title={m.disk.path}>{m.disk.path}</span>
                    </div>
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
                    <span class="probe-mono">{m.loadAvg ? m.loadAvg.map((v) => v.toFixed(2)).join(" / ") : "—"}</span>
                  </div>
                  <div class="probe-kv">
                    <span>Uptime</span>
                    <ProbeUptime uptimeSec={m.uptimeSec} sampledAt={probe?.sampledAt} />
                  </div>
                  <div class="probe-kv">
                    <span>Python</span>
                    <span class="probe-mono">{m.pythonVersion || "—"}</span>
                  </div>
                </div>
              </div>
            ) : (
              <div class="muted-note">No probe snapshot yet — click refresh to sample telemetry.</div>
            )}
          </div>
        )}
      </section>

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
              <Button variant="primary" size="sm" class="task-tb-btn" onClick={() => void runAllCells(session.name)} disabled={!nb || Boolean(nb.runningCellId)}>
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
                onClick={() => { setShowBind(!showBind); setBindLoc(nb?.location || "local"); setBindPath(nb?.path || ""); }}
                title="Click to bind local or remote .ipynb path"
              >
                <span class="code-tag tone-muted">{nb?.location || "local"}</span>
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
                  <Button variant="ghost" size="xs" onClick={() => setPendingOpen(null)}>Cancel</Button>
                </span>
              </div>
            )}

            {nb?.conflict && (
              <div class="alert-banner warn inline-alert">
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
                <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn" onClick={() => setSaveAsOpen(false)} aria-label="Cancel save copy">
                  <CloseIcon size={12} />
                </Button>
              </div>
            )}

            {nb?.error && <div class="alert-banner err inline-alert">{nb.error}</div>}

            <div class="nb-scroll">
              {nb?.loading && <div class="muted-note">Loading notebook…</div>}
              {nb?.doc.cells.map((cell, idx) => {
                const isRunning = nb.runningCellId === cell.id;
                const isMd = cell.type === "markdown";
                const isMdEditing = isMd && editingMd === cell.id;
                const hasOutputs = !isMd && Boolean(cell.outputs && cell.outputs.length > 0);
                return (
                  <div key={cell.id} class={`nb-cell ${cell.type} ${isRunning ? "running" : ""} ${cell.collapsed ? "collapsed" : ""}`}>
                    <div class="cell-head">
                      <button class="cell-gutter" onClick={() => toggleCollapse(cell.id)} title="Collapse/expand">
                        <ChevronIcon size={12} dir={cell.collapsed ? "right" : "down"} />
                        <span>{isMd ? "MD" : `[${isRunning ? "*" : cell.executionCount ?? " "}]`}</span>
                        {!isMd && !isRunning && typeof cell.lastDurationMs === "number" && cell.lastDurationMs >= 0 && (
                          <span class="cell-dur">{fmtDurationMs(cell.lastDurationMs)}</span>
                        )}
                      </button>
                      <span class="grow" />
                      {!isMd && (
                        <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn cell-play-btn" disabled={isRunning} onClick={() => void runNotebookCell(session.name, cell.id)} title="Run cell" aria-label="Run cell">
                          {isRunning ? <RefreshIcon size={12} class="orbit-spin-smooth" /> : <PlayIcon size={10} />}
                        </Button>
                      )}
                      {isMd && (
                        <Button variant="ghost" size="xs" class="cell-md-btn" onClick={() => setEditingMd(isMdEditing ? null : cell.id)}>
                          {isMdEditing ? "Preview" : "Edit"}
                        </Button>
                      )}
                      <span class="cell-util-acts">
                        <Button
                          variant="ghost"
                          iconOnly
                          size="xs"
                          class="cell-icon-btn"
                          onClick={() => void copyText(cell.source).then((ok) => showToast(ok ? "Copied cell." : "Copy failed."))}
                          title="Copy cell source"
                          aria-label="Copy cell source"
                        >
                          <CopyIcon size={12} />
                        </Button>
                        {hasOutputs && (
                          <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn" onClick={() => clearCellOutputs(cell.id)} title="Clear output" aria-label="Clear cell output">
                            <TrashIcon size={12} />
                          </Button>
                        )}
                        <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn" disabled={idx === 0} onClick={() => moveCell(idx, -1)} title="Move up" aria-label="Move cell up">
                          <ArrowUpIcon size={12} />
                        </Button>
                        <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn" disabled={idx === nb.doc.cells.length - 1} onClick={() => moveCell(idx, 1)} title="Move down" aria-label="Move cell down">
                          <ArrowDownIcon size={12} />
                        </Button>
                        <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn" onClick={() => addCell("code", idx)} title="Insert code below" aria-label="Insert code cell below">
                          <PlusIcon size={12} />
                        </Button>
                        <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn cell-del-btn" onClick={() => deleteCell(cell.id)} title="Delete cell" aria-label="Delete cell">
                          <CloseIcon size={12} />
                        </Button>
                      </span>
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
                                rows={1}
                                value={cell.source}
                                placeholder="Write Python or !shell…"
                                spellcheck={false}
                                onInput={(e) => updateSource(cell.id, (e.target as HTMLTextAreaElement).value)}
                                onKeyDown={(e) => onCodeKeyDown(cell, e as unknown as KeyboardEvent)}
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
                              onCopy={() => void copyOutputs(cell.outputs || [])}
                            />
                          </>
                        )}
                      </>
                    )}
                  </div>
                );
              })}
            </div>
          </>
        )}

        {taskTab === "files" && (
          <FilesPanel sessionName={session.name} onOpenNotebook={() => setTaskTab("notebook")} />
        )}

        {taskTab === "log" && (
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
                <Button variant="ghost" size="xs" onClick={() => void clearConsole(session.name)}>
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
                      <span class={`code-tag tone-${it.status === "ok" ? "ok" : it.status === "error" ? "err" : "info"}`}>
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
                          onClick={() => void submitComposer(it.code!)}
                          title="Re-run"
                          aria-label="Re-run command"
                        >
                          <RefreshIcon size={12} />
                        </button>
                      )}
                      {it.outputs.length > 0 && (
                        <Button variant="ghost" iconOnly size="xs" class="cell-icon-btn" onClick={() => void copyOutputs(it.outputs)} title="Copy output" aria-label="Copy output">
                          <CopyIcon size={12} />
                        </Button>
                      )}
                      {it.code && !it.code.trim().startsWith("/") && (
                        <Button variant="ghost" size="xs" class="nb-save-btn" onClick={() => insertConsoleAsCell(it.code!)}>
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
        )}
        </div>

        <form
          ref={composerWrapRef}
          class="composer"
          onSubmit={(e) => {
            e.preventDefault();
            void submitComposer();
          }}
        >
          {menuOpen && filteredCmds.length > 0 && (
            <div class="cmd-menu">
              <div ref={cmdListRef} class="cmd-menu-list" role="listbox" aria-label="Slash commands">
                {(() => {
                  let flatIdx = 0;
                  return groupedCmds.map((g) => (
                    <div key={g.group}>
                      <div class="cmd-menu-group">{g.group}</div>
                      {g.items.map((c) => {
                        const idx = flatIdx++;
                        return (
                          <button
                            key={c.cmd}
                            type="button"
                            role="option"
                            data-cmd-idx={idx}
                            aria-selected={idx === cmdSelIdx}
                            class={`cmd-menu-item${idx === cmdSelIdx ? " active" : ""}`}
                            onMouseMove={(e) => {
                              if (e.clientX !== lastPtrRef.current.x || e.clientY !== lastPtrRef.current.y) {
                                lastPtrRef.current = { x: e.clientX, y: e.clientY };
                                setCmdSelIdx(idx);
                              }
                            }}
                            onMouseDown={(e) => {
                              e.preventDefault();
                              pickCommand(c, false);
                            }}
                          >
                            <span class="cmd-menu-left">
                              <span class="cmd-menu-name">{c.cmd}</span>
                              {c.args && <span class="cmd-menu-args">{c.args}</span>}
                            </span>
                            <span class="cmd-menu-desc">{c.desc}</span>
                          </button>
                        );
                      })}
                    </div>
                  ));
                })()}
              </div>
              <div class="cmd-menu-foot">↑↓ Navigate · Tab Complete · Enter Run</div>
            </div>
          )}
          <div class="composer-shell">
            <button
              type="button"
              class={`composer-cmd-btn${menuOpen ? " active" : ""}`}
              onClick={() => {
                const next = !cmdMenuForced;
                setCmdMenuForced(next);
                if (next) composerRef.current?.focus();
              }}
              title="Toggle slash command palette (/)"
              aria-label="Toggle command palette"
              aria-expanded={menuOpen}
            >
              <TerminalIcon size={14} />
            </button>
            <textarea
              ref={composerRef}
              rows={1}
              class="composer-in"
              placeholder="Python · !shell · / command"
              value={composer}
              onInput={(e) => {
                const el = e.currentTarget as HTMLTextAreaElement;
                setComposer(el.value);
                setHistCursor(null);
                if (!el.value.startsWith("/")) setCmdMenuForced(false);
                syncComposerHeight(el);
              }}
              onKeyDown={(e) => {
                if (menuOpen && filteredCmds.length > 0) {
                  if (e.key === "ArrowDown") {
                    e.preventDefault();
                    setCmdSelIdx((i) => (i + 1) % filteredCmds.length);
                    return;
                  }
                  if (e.key === "ArrowUp") {
                    e.preventDefault();
                    setCmdSelIdx((i) => (i - 1 + filteredCmds.length) % filteredCmds.length);
                    return;
                  }
                  if (e.key === "Tab") {
                    e.preventDefault();
                    pickCommand(filteredCmds[cmdSelIdx] || filteredCmds[0], true);
                    return;
                  }
                  if (e.key === "Escape") {
                    e.preventDefault();
                    setCmdMenuForced(false);
                    if (slashMatch) setComposer("");
                    return;
                  }
                  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
                    const sel = filteredCmds[cmdSelIdx] || filteredCmds[0];
                    if (sel.instantRun) {
                      e.preventDefault();
                      pickCommand(sel, false);
                      return;
                    }
                    const exactNoArg = !sel.requiresArgs && composer.trim().toLowerCase() === sel.cmd;
                    if (!exactNoArg) {
                      e.preventDefault();
                      pickCommand(sel, true);
                      return;
                    }
                  }
                } else if (!e.shiftKey && e.key === "ArrowUp" && (!composer || histCursor !== null) && cmdHistory.length > 0) {
                  e.preventDefault();
                  const nextIdx = histCursor === null ? cmdHistory.length - 1 : Math.max(0, histCursor - 1);
                  setHistCursor(nextIdx);
                  setComposer(cmdHistory[nextIdx]);
                  requestAnimationFrame(() => composerRef.current && syncComposerHeight(composerRef.current));
                  return;
                } else if (!e.shiftKey && e.key === "ArrowDown" && histCursor !== null) {
                  e.preventDefault();
                  const nextIdx = histCursor + 1;
                  if (nextIdx >= cmdHistory.length) {
                    setHistCursor(null);
                    setComposer("");
                  } else {
                    setHistCursor(nextIdx);
                    setComposer(cmdHistory[nextIdx]);
                  }
                  requestAnimationFrame(() => composerRef.current && syncComposerHeight(composerRef.current));
                  return;
                }
                if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
                  e.preventDefault();
                  void submitComposer();
                }
              }}
            />
            <Button
              variant={composer.trim() ? "primary" : "subtle"}
              size="sm"
              class="composer-run-btn"
              type="submit"
              disabled={!composer.trim()}
              title="Run (Enter · Shift+Enter for newline · ↑↓ history)"
            >
              <PlayIcon size={10} />
              <span>Run</span>
            </Button>
          </div>
        </form>
      </section>
    </div>
  );
}
