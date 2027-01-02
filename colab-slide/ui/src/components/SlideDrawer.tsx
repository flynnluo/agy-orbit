import { Button, SegmentedTabs, motionMs, type TabOption } from "../kit";
import { useEffect, useState } from "preact/hooks";
import { isActiveQueue } from "../format";
import { CloseIcon } from "../icons";
import {
  drawerTabSig,
  drawerWidthSig,
  overviewSig,
  persistDrawerWidth,
  type DrawerTab,
} from "../state";
import { LaunchPanel } from "./LaunchPanel";
import { SettingsPanel } from "./SettingsPanel";
import { UsagePanel } from "./UsagePanel";

type ActiveDrawerTab = Exclude<DrawerTab, null>;

const TITLES: Record<ActiveDrawerTab, string> = {
  launch: "Launch, Profiles & Jobs",
  usage: "CCU Usage & Trend",
  settings: "Settings & Diagnostics",
};

export function SlideDrawer() {
  const tab = drawerTabSig.value;
  const width = drawerWidthSig.value;
  const [renderedTab, setRenderedTab] = useState<DrawerTab>(tab);
  const [closing, setClosing] = useState(false);
  const [resizing, setResizing] = useState(false);

  const ov = overviewSig.value;
  const activeQueues = (ov?.queues || []).filter(isActiveQueue).length;
  const activeJobs = (ov?.jobs || []).filter((j) => !["completed", "failed", "cancelled"].includes(j.status)).length;
  const isWatching = Boolean(ov?.webWatch?.active);
  const usageErr = Boolean(ov?.usage && !ov.usage.ok);
  const diag = ov?.diagnostics;
  const diagErr = Boolean(diag && (!diag.ok || diag.auth?.ok === false));

  const finishClose = () => {
    setRenderedTab(null);
    setClosing(false);
  };

  useEffect(() => {
    if (tab) {
      setRenderedTab(tab);
      setClosing(false);
      return;
    }
    if (!renderedTab) return;
    setClosing(true);
    const wait = motionMs("--dur-close", 115);
    // Fallback only: normally `onAnimationEnd` below unmounts right after the exit keyframes finish.
    const t = window.setTimeout(finishClose, wait === 0 ? 0 : wait + 40);
    return () => window.clearTimeout(t);
  }, [tab, renderedTab]);

  const startResize = (e: PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const startX = e.clientX;
    const startW = drawerWidthSig.peek();
    let latestW = startW;
    setResizing(true);
    const prevCursor = document.body.style.cursor;
    const prevSelect = document.body.style.userSelect;
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";

    const onMove = (mv: PointerEvent) => {
      latestW = Math.min(540, Math.max(340, Math.round(startW + (startX - mv.clientX))));
      drawerWidthSig.value = latestW;
    };
    const cleanup = () => {
      setResizing(false);
      document.body.style.cursor = prevCursor;
      document.body.style.userSelect = prevSelect;
      persistDrawerWidth(latestW);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", cleanup);
      window.removeEventListener("pointercancel", cleanup);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", cleanup);
    window.addEventListener("pointercancel", cleanup);
  };

  if (!renderedTab) return null;

  const drawerOptions: ReadonlyArray<TabOption<ActiveDrawerTab>> = [
    {
      value: "launch",
      label: (
        <>
          <span>Launch</span>
          {isWatching ? (
            <span class="drawer-tab-dot is-watching" aria-hidden="true" />
          ) : activeQueues + activeJobs > 0 ? (
            <span class="drawer-tab-dot is-active" aria-hidden="true" />
          ) : null}
        </>
      ),
      title: "Web launch, batch jobs, profiles & CLI queue (⌘⇧L)",
    },
    {
      value: "usage",
      label: (
        <>
          <span>Usage</span>
          {usageErr ? <span class="drawer-tab-dot is-err" aria-hidden="true" /> : null}
        </>
      ),
      title: "CCU balance, burn rate & trend (⌘⇧U)",
    },
    {
      value: "settings",
      label: (
        <>
          <span>Settings</span>
          {diagErr ? <span class="drawer-tab-dot is-err" aria-hidden="true" /> : null}
        </>
      ),
      title: "Environment, guards & workspace defaults (⌘,)",
    },
  ];

  return (
    <>
      <div
        class={`drawer-backdrop cs-flat-scrim${closing ? " drawer-backdrop--closing" : ""}`}
        onClick={() => (drawerTabSig.value = null)}
      />
      <aside
        class={`slide-drawer cs-flat-drawer${closing ? " slide-drawer--closing" : ""}${resizing ? " is-resizing" : ""}`}
        style={{ "--drawer-w": `${width}px` } as Record<string, string>}
        role="dialog"
        aria-label={TITLES[renderedTab]}
        onAnimationEnd={(e) => {
          if (closing && e.target === e.currentTarget && e.animationName === "cs-slide-out-right") finishClose();
        }}
      >
        <div
          class="drawer-resize-handle"
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize side drawer"
          title="Drag to resize · Double-click to reset width"
          onPointerDown={(e) => startResize(e as unknown as PointerEvent)}
          onDblClick={() => persistDrawerWidth(404)}
        />
        <div class="drawer-head">
          <SegmentedTabs
            options={drawerOptions}
            value={renderedTab}
            ariaLabel="Side panel views"
            class="drawer-tabs"
            onChange={(next) => (drawerTabSig.value = next)}
          />
          <Button
            variant="ghost"
            iconOnly
            size="sm"
            onClick={() => (drawerTabSig.value = null)}
            title="Close drawer (Esc)"
            aria-label="Close drawer"
          >
            <CloseIcon size={15} />
          </Button>
        </div>
        <div class="drawer-scroll">
          <div key={renderedTab} class="drawer-tab-anim">
            {renderedTab === "launch" && <LaunchPanel />}
            {renderedTab === "usage" && <UsagePanel />}
            {renderedTab === "settings" && <SettingsPanel />}
          </div>
        </div>
      </aside>
    </>
  );
}
