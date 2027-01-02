import { Button, Skeleton, ToastStack } from "./kit";
import { computed, type Signal } from "@preact/signals";
import { useEffect } from "preact/hooks";
import { CloseIcon } from "./icons";
import { SessionStrip } from "./components/SessionStrip";
import { SlideDrawer } from "./components/SlideDrawer";
import { SplitWorkspace } from "./components/SplitWorkspace";
import { TopRail } from "./components/TopRail";
import {
  activeSessionSig,
  bootErrorSig,
  drawerTabSig,
  hostReadySig,
  lightboxSrcSig,
  loadOverview,
  notebooksSig,
  overviewSig,
  saveNotebook,
  showShortcutsSig,
} from "./state";

const hasOverviewSig = computed(() => overviewSig.value !== null);

const SHORTCUT_ROWS: ReadonlyArray<{ keys: string[]; label: string }> = [
  { keys: ["⌘", "K"], label: "Focus command composer" },
  { keys: ["⌘", ","], label: "Toggle Settings drawer" },
  { keys: ["⌘", "⇧", "L"], label: "Toggle Launch drawer" },
  { keys: ["⌘", "⇧", "U"], label: "Toggle Usage drawer" },
  { keys: ["⌘", "1 / 2 / 3"], label: "Switch Notebook / Files / Log" },
  { keys: ["⌘", "S"], label: "Save current notebook" },
  { keys: ["⌘", "R"], label: "Refresh control plane" },
  { keys: ["⇧", "Enter"], label: "Run focused code cell" },
  { keys: ["?"], label: "Toggle shortcuts reference" },
  { keys: ["Esc"], label: "Close modal or side drawer" },
];

function isEditableTarget(el: EventTarget | null): boolean {
  const node = el as HTMLElement | null;
  if (!node) return false;
  const tag = node.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
  return Boolean(node.isContentEditable);
}

function focusComposer(): void {
  const el =
    document.querySelector<HTMLElement>('[data-cs-composer="active"]') ||
    document.querySelector<HTMLElement>('[data-cs-composer="empty"]');
  if (el) el.focus();
}

export function App({ showSkeletonSig }: { showSkeletonSig: Signal<boolean> }) {
  const lightbox = lightboxSrcSig.value;
  const showKeys = showShortcutsSig.value;
  const bootErr = bootErrorSig.value;
  const hasOv = hasOverviewSig.value;
  const showSkel = showSkeletonSig.value;

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      const key = e.key.toLowerCase();

      if (mod && !e.altKey && !e.shiftKey && key === "r") {
        e.preventDefault();
        void loadOverview(true, true);
        return;
      }
      if (mod && !e.altKey && !e.shiftKey && key === "s") {
        const s = activeSessionSig.value;
        if (s && notebooksSig.value[s]) {
          e.preventDefault();
          void saveNotebook(s);
        }
        return;
      }
      if (mod && !e.altKey && !e.shiftKey && key === ",") {
        e.preventDefault();
        drawerTabSig.value = drawerTabSig.value === "settings" ? null : "settings";
        return;
      }
      if (mod && !e.altKey && e.shiftKey && key === "l") {
        e.preventDefault();
        drawerTabSig.value = drawerTabSig.value === "launch" ? null : "launch";
        return;
      }
      if (mod && !e.altKey && e.shiftKey && key === "u") {
        e.preventDefault();
        drawerTabSig.value = drawerTabSig.value === "usage" ? null : "usage";
        return;
      }
      if (mod && !e.altKey && !e.shiftKey && key === "k") {
        e.preventDefault();
        focusComposer();
        return;
      }
      if (mod && !e.altKey && !e.shiftKey && (key === "1" || key === "2" || key === "3")) {
        if (activeSessionSig.value) {
          e.preventDefault();
          const tab = key === "1" ? "notebook" : key === "2" ? "files" : "log";
          window.dispatchEvent(new CustomEvent("cs:switch-tab", { detail: { tab } }));
        }
        return;
      }
      if (!mod && !e.altKey && e.key === "?" && !isEditableTarget(e.target)) {
        e.preventDefault();
        showShortcutsSig.value = !showShortcutsSig.value;
        return;
      }
      if (e.key !== "Escape") return;
      if (showShortcutsSig.value) {
        showShortcutsSig.value = false;
      } else if (lightboxSrcSig.value) {
        lightboxSrcSig.value = null;
      } else if (drawerTabSig.value) {
        drawerTabSig.value = null;
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  if (!hostReadySig.value || (!hasOv && !bootErr && !showSkel)) {
    return <div class="shell" />;
  }

  return (
    <div class="shell">
      <TopRail />
      <SessionStrip />
      <div class="stage">
        {bootErr && !hasOv ? (
          <div class="workspace-empty">
            <div class="empty-hero">
              <h2>Failed to connect to Colab Slide worker</h2>
              <p class="muted">{bootErr}</p>
              <Button variant="primary" size="sm" onClick={() => void loadOverview(true, true)}>Retry</Button>
            </div>
          </div>
        ) : !hasOv ? (
          <div class="workspace-empty">
            <div class="empty-hero" style={{ width: "min(440px, 100%)", alignItems: "stretch" }}>
              <Skeleton width="42%" height="14px" />
              <Skeleton width="100%" height="64px" />
              <Skeleton width="76%" height="12px" />
            </div>
          </div>
        ) : (
          <SplitWorkspace />
        )}
        <SlideDrawer />
      </div>

      <ToastStack />

      {showKeys && (
        <div class="modal-scrim cs-flat-scrim" onClick={() => (showShortcutsSig.value = false)}>
          <div
            class="keys-modal"
            role="dialog"
            aria-label="Keyboard shortcuts"
            onClick={(e) => e.stopPropagation()}
          >
            <div class="keys-head">
              <span>Keyboard Shortcuts</span>
              <Button
                variant="ghost"
                iconOnly
                size="xs"
                onClick={() => (showShortcutsSig.value = false)}
                aria-label="Close shortcuts"
              >
                <CloseIcon size={14} />
              </Button>
            </div>
            <div class="keys-list">
              {SHORTCUT_ROWS.map((row) => (
                <div key={row.label} class="keys-row">
                  <span class="keys-lbl">{row.label}</span>
                  <span class="keys-combo">
                    {row.keys.map((k) => (
                      <kbd key={k} class="kbd-cap">{k}</kbd>
                    ))}
                  </span>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}

      {lightbox && (
        <div class="lightbox cs-flat-scrim" onClick={() => (lightboxSrcSig.value = null)}>
          <img src={lightbox} alt="Zoomed plot" />
        </div>
      )}
    </div>
  );
}
