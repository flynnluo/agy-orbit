import { Button, CustomSelect } from "../kit";
import { useRef, useState } from "preact/hooks";
import { openLink } from "../bridge";
import { fmtCountdown } from "../format";
import { ExternalIcon, PlayIcon, TerminalIcon } from "../icons";
import {
  activeSessionSig,
  callUiAction,
  drawerTabSig,
  executeEmptyComposerCommand,
  nowTickSig,
  overviewSig,
  secondarySessionSig,
  selectSession,
  showToast,
  splitEnabledSig,
  splitRatioSig,
  wideLayoutSig,
} from "../state";
import { NotebookPane } from "./NotebookPane";

export function SplitWorkspace() {
  const wrapRef = useRef<HTMLDivElement>(null);
  const [emptyCmd, setEmptyCmd] = useState("");
  const [emptyOut, setEmptyOut] = useState<string | null>(null);
  const ov = overviewSig.value;
  const sessions = ov?.sessions || [];
  const orphans = ov?.orphans || [];
  const primaryName = activeSessionSig.value;
  const secondaryName = secondarySessionSig.value;
  const primary = sessions.find((s) => s.name === primaryName) || sessions[0];
  const secondary = sessions.find((s) => s.name === secondaryName && s.name !== primary?.name);
  const showSplit = wideLayoutSig.value && splitEnabledSig.value && sessions.length >= 2 && Boolean(primary && secondary);

  const adoptOrphan = async (endpoint: string) => {
    try {
      await callUiAction("adopt_orphan", { endpoint });
      showToast(`Adopted ${endpoint.slice(0, 12)}…`);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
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
            <Button variant="subtle" size="sm" class="launch-sync-btn" onClick={() => (drawerTabSig.value = "launch")}>
              Launch &amp; Jobs
            </Button>
          </div>
          <form
            class="empty-cmd-form"
            onSubmit={async (e) => {
              e.preventDefault();
              const raw = emptyCmd.trim();
              if (!raw) return;
              setEmptyCmd("");
              try {
                const out = await executeEmptyComposerCommand(raw);
                setEmptyOut(out);
              } catch (err) {
                setEmptyOut(err instanceof Error ? err.message : String(err));
              }
            }}
          >
            <div class="composer-shell">
              <span class="composer-cmd-btn" aria-hidden="true">
                <TerminalIcon size={14} />
              </span>
              <input
                class="composer-in"
                placeholder="/watch [name] · /adopt <ep> · /status · /help"
                value={emptyCmd}
                onInput={(e) => setEmptyCmd((e.target as HTMLInputElement).value)}
              />
              <Button
                variant={emptyCmd.trim() ? "primary" : "subtle"}
                size="sm"
                class="composer-run-btn"
                type="submit"
                disabled={!emptyCmd.trim()}
              >
                <PlayIcon size={10} />
                <span>Run</span>
              </Button>
            </div>
            {emptyOut && <pre class="empty-cmd-out">{emptyOut}</pre>}
          </form>
          {watch?.active && (
            <div class="watch-banner">
              <span class="row-gap" style={{ minWidth: 0 }}>
                <span class="led busy" />
                <span class="watch-txt">
                  Watching for new Web runtime{watch.expiresAt ? ` · ${fmtCountdown(watch.expiresAt, nowTickSig.value)}` : ""}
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
                    <span class="led warn" />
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
