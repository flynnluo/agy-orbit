import { Button, CustomSelect } from "../kit";
import { useRef } from "preact/hooks";
import { openLink } from "../bridge";
import { ExternalIcon } from "../icons";
import {
  activeSessionSig,
  callUiAction,
  drawerTabSig,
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
    return (
      <div class="workspace-empty">
        <div class="empty-hero-card">
          <h2>No active Colab runtime</h2>
          <p class="muted-note">
            Open Colab Web to allocate a GPU/TPU (browser has higher priority than CLI), then sync &amp; adopt it here to run notebooks and browse files.
          </p>
          <div class="launch-actions center">
            <Button variant="primary" size="sm" class="launch-web-btn" onClick={() => void openLink("https://colab.research.google.com/")}>
              <span>Open Colab Web</span>
              <ExternalIcon size={12} />
            </Button>
            <Button variant="subtle" size="sm" class="launch-sync-btn" onClick={() => (drawerTabSig.value = "launch")}>
              Launch &amp; Jobs
            </Button>
          </div>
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
