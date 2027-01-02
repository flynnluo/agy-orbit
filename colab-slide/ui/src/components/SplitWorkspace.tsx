import { Button, CustomSelect, StatusLed } from "../kit";
import { useEffect, useRef, useState } from "preact/hooks";
import { openLink } from "../bridge";
import { CloseIcon, ExternalIcon, SendUpIcon, TerminalIcon } from "../icons";
import {
  activeSessionSig,
  callUiAction,
  drawerTabSig,
  executeEmptyComposerCommand,
  overviewSig,
  secondarySessionSig,
  selectSession,
  showToast,
  SLASH_COMMANDS,
  splitEnabledSig,
  splitRatioSig,
  wideLayoutSig,
  type SlashCommandDef,
} from "../state";
import { NotebookPane } from "./NotebookPane";
import { WatchCountdown } from "./WatchCountdown";

const EMPTY_COMMANDS: ReadonlyArray<SlashCommandDef> = SLASH_COMMANDS.filter((c) => !c.requiresSession);

export function SplitWorkspace() {
  const wrapRef = useRef<HTMLDivElement>(null);
  const emptyInRef = useRef<HTMLInputElement>(null);
  const [emptyCmd, setEmptyCmd] = useState("");
  const [emptyOut, setEmptyOut] = useState<string | null>(null);
  const [cmdSelIdx, setCmdSelIdx] = useState(0);
  const [cmdMenuOpen, setCmdMenuOpen] = useState(false);

  const ov = overviewSig.value;
  const sessions = ov?.sessions || [];
  const orphans = ov?.orphans || [];
  const primaryName = activeSessionSig.value;
  const secondaryName = secondarySessionSig.value;
  const primary = sessions.find((s) => s.name === primaryName) || sessions[0];
  const secondary = sessions.find((s) => s.name === secondaryName && s.name !== primary?.name);
  const showSplit = wideLayoutSig.value && splitEnabledSig.value && sessions.length >= 2 && Boolean(primary && secondary);

  const slashMatch = /^\/([a-z-]*)$/i.exec(emptyCmd);
  const showMenu = Boolean(cmdMenuOpen || slashMatch);
  const menuQuery = (slashMatch ? slashMatch[1] : "").toLowerCase();
  const matchedEmptyCmds = showMenu
    ? EMPTY_COMMANDS.filter((c) => !menuQuery || c.cmd.slice(1).includes(menuQuery) || c.desc.toLowerCase().includes(menuQuery))
    : [];

  useEffect(() => {
    setCmdSelIdx(0);
  }, [menuQuery, showMenu]);

  const adoptOrphan = async (endpoint: string) => {
    try {
      await callUiAction("adopt_orphan", { endpoint });
      showToast(`Adopted ${endpoint.slice(0, 12)}…`);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const runEmptyCmd = async (rawText: string) => {
    const raw = rawText.trim();
    if (!raw) return;
    setEmptyCmd("");
    setCmdMenuOpen(false);
    try {
      const out = await executeEmptyComposerCommand(raw);
      setEmptyOut(out);
    } catch (err) {
      setEmptyOut(err instanceof Error ? err.message : String(err));
    }
  };

  const pickEmptyCmd = (item: SlashCommandDef, completeOnly = false) => {
    if (!completeOnly && item.instantRun) {
      void runEmptyCmd(item.cmd);
      return;
    }
    const val = item.requiresArgs || item.args ? `${item.cmd} ` : item.cmd;
    setEmptyCmd(val);
    setCmdMenuOpen(false);
    requestAnimationFrame(() => {
      const el = emptyInRef.current;
      if (!el) return;
      el.focus();
      el.selectionStart = el.selectionEnd = val.length;
    });
  };

  if (!primary) {
    const watch = ov?.webWatch;
    const defaultUrl = ov?.settings.defaultWebUrl?.trim() || "https://colab.research.google.com/";
    const openWebAndWatch = async () => {
      await openLink(defaultUrl);
      try {
        await callUiAction("web_watch_start", { timeoutSec: 180 });
      } catch (err) {
        showToast(err instanceof Error ? err.message : String(err));
      }
    };
    return (
      <div class="workspace-empty">
        <div class="empty-hero-card">
          <h2>No active Colab runtime</h2>
          <p class="muted-note">
            Open Colab Web to allocate a GPU/TPU with browser priority. Watch mode will auto-adopt the new runtime once connected.
          </p>
          <div class="launch-actions center">
            <Button variant="primary" size="sm" class="launch-web-btn" onClick={() => void openWebAndWatch()}>
              <span>Open Colab Web</span>
              <ExternalIcon size={12} />
            </Button>
            <Button
              variant="subtle"
              size="sm"
              class="launch-sync-btn"
              onClick={() => (drawerTabSig.value = drawerTabSig.value === "launch" ? null : "launch")}
            >
              Launch &amp; Jobs
            </Button>
          </div>
          <form
            class="empty-cmd-form"
            onSubmit={(e) => {
              e.preventDefault();
              void runEmptyCmd(emptyCmd);
            }}
          >
            {showMenu && matchedEmptyCmds.length > 0 && (
              <div class="empty-cmd-menu" role="listbox" aria-label="Empty workspace commands">
                {matchedEmptyCmds.map((c, idx) => (
                  <button
                    key={c.cmd}
                    type="button"
                    role="option"
                    aria-selected={idx === cmdSelIdx}
                    class={`cmd-menu-item${idx === cmdSelIdx ? " active" : ""}`}
                    onMouseDown={(e) => {
                      e.preventDefault();
                      pickEmptyCmd(c, false);
                    }}
                  >
                    <span class="cmd-menu-left">
                      <span class="cmd-menu-name">{c.cmd}</span>
                      {c.args && <span class="cmd-menu-args">{c.args}</span>}
                    </span>
                    <span class="cmd-menu-desc">{c.desc}</span>
                  </button>
                ))}
              </div>
            )}
            <div class="composer-shell">
              <button
                type="button"
                class="composer-cmd-btn"
                title="Show commands"
                aria-label="Show commands"
                onClick={() => setCmdMenuOpen((v) => !v)}
              >
                <TerminalIcon size={15} />
              </button>
              <input
                ref={emptyInRef}
                data-cs-composer="empty"
                class="composer-in"
                placeholder="/watch [name] · /adopt <ep> · /status · /help"
                value={emptyCmd}
                onInput={(e) => setEmptyCmd((e.target as HTMLInputElement).value)}
                onKeyDown={(e) => {
                  if (showMenu && matchedEmptyCmds.length > 0) {
                    if (e.key === "ArrowDown") {
                      e.preventDefault();
                      setCmdSelIdx((i) => (i + 1) % matchedEmptyCmds.length);
                      return;
                    }
                    if (e.key === "ArrowUp") {
                      e.preventDefault();
                      setCmdSelIdx((i) => (i - 1 + matchedEmptyCmds.length) % matchedEmptyCmds.length);
                      return;
                    }
                    if (e.key === "Tab") {
                      e.preventDefault();
                      pickEmptyCmd(matchedEmptyCmds[cmdSelIdx] || matchedEmptyCmds[0], true);
                      return;
                    }
                    if (e.key === "Enter" && !e.shiftKey) {
                      e.preventDefault();
                      pickEmptyCmd(matchedEmptyCmds[cmdSelIdx] || matchedEmptyCmds[0], false);
                      return;
                    }
                    if (e.key === "Escape") {
                      e.preventDefault();
                      setCmdMenuOpen(false);
                      return;
                    }
                  }
                }}
              />
              {!emptyCmd && (
                <kbd class="composer-kbd-hint" aria-hidden="true">⌘K</kbd>
              )}
              <button
                type="submit"
                class="composer-submit-btn"
                disabled={!emptyCmd.trim()}
                title="Run command"
                aria-label="Run command"
              >
                <SendUpIcon size={15} />
              </button>
            </div>
            <div class="empty-quick-chips">
              <button
                type="button"
                class="quick-cmd-chip"
                onClick={() => void runEmptyCmd("/status")}
              >
                /status
              </button>
              <button
                type="button"
                class="quick-cmd-chip"
                onClick={() => pickEmptyCmd(EMPTY_COMMANDS.find((c) => c.cmd === "/watch") || EMPTY_COMMANDS[0], true)}
              >
                /watch
              </button>
              <button
                type="button"
                class="quick-cmd-chip"
                onClick={() => void runEmptyCmd("/help")}
              >
                /help
              </button>
            </div>
            {emptyOut && (
              <div class="empty-cmd-out-wrap">
                <button
                  type="button"
                  class="icon-act-btn empty-cmd-close"
                  title="Dismiss output"
                  aria-label="Dismiss output"
                  onClick={() => setEmptyOut(null)}
                >
                  <CloseIcon size={12} />
                </button>
                <pre class="empty-cmd-out">{emptyOut}</pre>
              </div>
            )}
          </form>
          {watch?.active && (
            <div class="watch-banner">
              <span class="row-gap" style={{ minWidth: 0 }}>
                <StatusLed tone="streaming" size="sm" />
                <span class="watch-txt">
                  Watching for new Web runtime{watch.expiresAt ? <WatchCountdown expiresAt={watch.expiresAt} /> : null}
                </span>
              </span>
              <Button variant="ghost" size="xs" tone="danger" onClick={() => void callUiAction("web_watch_stop")}>
                Stop Watch
              </Button>
            </div>
          )}
          {orphans.length > 0 && (
            <div class="hw-list" style={{ width: "100%", marginTop: "4px" }}>
              {orphans.map((o) => (
                <div key={o.endpoint} class="orphan-row">
                  <div class="row-gap" style={{ minWidth: 0 }}>
                    <StatusLed tone="aborted" size="sm" />
                    <span class="hw-name">{o.hardwareLabel}</span>
                    <span class="hw-detail">{o.endpoint}</span>
                  </div>
                  <Button variant="primary" size="xs" onClick={() => void adoptOrphan(o.endpoint)}>Adopt</Button>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    );
  }

  const startDrag = (e: MouseEvent) => {
    e.preventDefault();
    const wrap = wrapRef.current;
    if (!wrap) return;
    const rect = wrap.getBoundingClientRect();
    const prevSelect = document.body.style.userSelect;
    document.body.style.userSelect = "none";
    const onMove = (mv: MouseEvent) => {
      const ratio = (mv.clientX - rect.left) / Math.max(1, rect.width);
      splitRatioSig.value = Math.max(0.28, Math.min(0.72, ratio));
    };
    const cleanup = () => {
      document.body.style.userSelect = prevSelect;
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", cleanup);
      window.removeEventListener("pointercancel", cleanup);
      window.removeEventListener("blur", cleanup);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", cleanup);
    window.addEventListener("pointercancel", cleanup);
    window.addEventListener("blur", cleanup);
  };

  if (!showSplit) {
    return (
      <main class="workspace single anim-slide">
        <NotebookPane key={primary.name} session={primary} paneRole="primary" />
      </main>
    );
  }

  const leftPct = (splitRatioSig.value * 100).toFixed(2);
  const paneAOpts = sessions
    .filter((s) => s.name !== secondary!.name)
    .map((s) => ({ value: s.name, label: `${s.name} (${s.hardwareLabel})` }));
  const paneBOpts = sessions
    .filter((s) => s.name !== primary.name)
    .map((s) => ({ value: s.name, label: `${s.name} (${s.hardwareLabel})` }));

  return (
    <main ref={wrapRef} class="workspace split">
      <div class="split-col" style={{ width: `${leftPct}%` }}>
        <div class="split-pick-bar">
          <span class="split-pane-lbl a">PANE A</span>
          <CustomSelect
            options={paneAOpts}
            value={primary.name}
            ariaLabel="Pane A session"
            onChange={(val) => selectSession(val, "primary")}
          />
        </div>
        <NotebookPane key={`a-${primary.name}`} session={primary} paneRole="primary" />
      </div>
      <div class="split-divider" role="separator" aria-orientation="vertical" onMouseDown={startDrag} title="Drag to resize panes" />
      <div class="split-col grow">
        <div class="split-pick-bar">
          <span class="split-pane-lbl b">PANE B</span>
          <CustomSelect
            options={paneBOpts}
            value={secondary!.name}
            ariaLabel="Pane B session"
            onChange={(val) => selectSession(val, "secondary")}
          />
        </div>
        <NotebookPane key={`b-${secondary!.name}`} session={secondary!} paneRole="secondary" />
      </div>
    </main>
  );
}
