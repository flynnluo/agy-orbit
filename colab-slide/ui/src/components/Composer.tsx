import { useEffect, useRef, useState } from "preact/hooks";
import { StatusLed } from "../kit";
import { clampPct } from "../format";
import { SendUpIcon, StopSquareIcon, TerminalIcon } from "../icons";
import {
  callUiAction,
  executeComposer,
  loadComposerHistory,
  pushComposerHistory,
  showToast,
  SLASH_COMMANDS,
  type SlashCommandDef,
} from "../state";
import type { SessionInfo } from "../types";

const CMD_GROUPS: ReadonlyArray<SlashCommandDef["group"]> = ["Runtime", "Files", "Control", "AGY"];

export function Composer({
  session,
  isBusy,
  runningCellId,
  onSwitchTab,
}: {
  session: SessionInfo;
  isBusy: boolean;
  runningCellId: string | null;
  onSwitchTab: (tab: "notebook" | "files" | "log") => void;
}) {
  const [composer, setComposer] = useState("");
  const [cmdMenuForced, setCmdMenuForced] = useState(false);
  const [cmdSelIdx, setCmdSelIdx] = useState(0);
  const [cmdHistory, setCmdHistory] = useState<string[]>(() => loadComposerHistory());
  const [histCursor, setHistCursor] = useState<number | null>(null);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  const composerWrapRef = useRef<HTMLFormElement>(null);
  const cmdListRef = useRef<HTMLDivElement>(null);
  const lastPtrRef = useRef({ x: -1, y: -1 });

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

  const syncComposerHeight = (el: HTMLTextAreaElement) => {
    el.style.height = "auto";
    el.style.height = `${Math.min(140, Math.max(22, el.scrollHeight))}px`;
  };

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
      if (res.switchTab) onSwitchTab(res.switchTab);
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

  const m = session.probe?.metrics;
  const vramPct = m?.gpu ? clampPct(m.gpu.vramUsedMb, m.gpu.vramTotalMb) : 0;
  const ramPct = m?.ram ? clampPct(m.ram.usedMb, m.ram.totalMb) : 0;
  const ka = session.keepAlive;
  const composerMultiline = composer.includes("\n");
  const canInterruptComposer = !composer.trim() && isBusy;

  return (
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
          <div class="cmd-menu-head">
            <span class="cmd-menu-title">Commands</span>
            <span class="cmd-menu-hint">↑↓ Navigate · Tab Complete · Enter Run</span>
          </div>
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
        </div>
      )}

      <div class="cs-composer-status">
        <span class={`cs-status-phase ${isBusy ? "is-busy" : "is-idle"}`}>
          <StatusLed tone={isBusy ? "streaming" : "idle"} size="sm" />
          <span>
            {runningCellId
              ? "Running notebook cell…"
              : isBusy
                ? "Kernel busy…"
                : `Ready · ${session.hardwareLabel}`}
          </span>
        </span>
        <span class="cs-status-metrics">
          {m?.gpu ? <span>VRAM {Math.round(vramPct)}%</span> : null}
          {m?.gpu && m?.ram ? <span aria-hidden="true">·</span> : null}
          {m?.ram ? <span>RAM {Math.round(ramPct)}%</span> : null}
          {(m?.gpu || m?.ram) && ka?.enabled ? <span aria-hidden="true">·</span> : null}
          {ka?.enabled ? <span>Awake {ka.intervalMin}m</span> : null}
        </span>
      </div>

      <div class={`composer-shell${composerMultiline ? " is-multiline" : ""}`}>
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
          <TerminalIcon size={15} />
        </button>
        <textarea
          ref={composerRef}
          data-cs-composer="active"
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
        {canInterruptComposer ? (
          <button
            type="button"
            class="composer-submit-btn is-stop"
            onClick={() => void callUiAction("interrupt", { sessionName: session.name })}
            title="Interrupt kernel execution"
            aria-label="Interrupt kernel execution"
          >
            <StopSquareIcon size={12} />
          </button>
        ) : (
          <button
            type="submit"
            class="composer-submit-btn"
            disabled={!composer.trim()}
            title="Run (Enter · Shift+Enter for newline · ↑↓ history)"
            aria-label="Run command"
          >
            <SendUpIcon size={15} />
          </button>
        )}
      </div>
    </form>
  );
}
