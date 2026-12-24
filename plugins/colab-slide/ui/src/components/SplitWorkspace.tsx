import { Button, CustomSelect } from "@agy-orbit/ui";
import { useRef } from "preact/hooks";
import {
  activeSessionSig,
  drawerTabSig,
  overviewSig,
  secondarySessionSig,
  selectSession,
  splitEnabledSig,
  splitRatioSig,
  wideLayoutSig,
} from "../state";
import { NotebookPane } from "./NotebookPane";

export function SplitWorkspace() {
  const wrapRef = useRef<HTMLDivElement>(null);
  const ov = overviewSig.value;
  const sessions = ov?.sessions || [];
  const primaryName = activeSessionSig.value;
  const secondaryName = secondarySessionSig.value;
  const primary = sessions.find((s) => s.name === primaryName) || sessions[0];
  const secondary = sessions.find((s) => s.name === secondaryName && s.name !== primary?.name);
  const showSplit = wideLayoutSig.value && splitEnabledSig.value && sessions.length >= 2 && Boolean(primary && secondary);

  if (!primary) {
    return (
      <div class="workspace-empty">
        <div class="empty-hero">
          <h2>No active Colab runtime</h2>
          <p class="muted">Allocate a GPU/TPU or launch a saved Profile from the Queue drawer to start editing notebooks and streaming outputs.</p>
          <Button variant="primary" size="sm" onClick={() => (drawerTabSig.value = "queue")}>
            Open Queue &amp; Profiles
          </Button>
        </div>
      </div>
    );
  }

  const startDrag = (e: MouseEvent) => {
    e.preventDefault();
    const wrap = wrapRef.current;
    if (!wrap) return;
    const rect = wrap.getBoundingClientRect();
    const onMove = (mv: MouseEvent) => {
      const ratio = (mv.clientX - rect.left) / Math.max(1, rect.width);
      splitRatioSig.value = Math.max(0.28, Math.min(0.72, ratio));
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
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
