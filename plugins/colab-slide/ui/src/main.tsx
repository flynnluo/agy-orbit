import { bootOrbitApp, connectHostTheming, createInitialResultGate, revealOrbitBoot } from "@agy-orbit/ui";
import { effect, signal } from "@preact/signals";
import { render } from "preact";
import { App } from "./App";
import { bridge } from "./bridge";
import {
  bootErrorSig,
  canContextSig,
  canMessageSig,
  handleInitialToolResult,
  hostReadySig,
  loadOverview,
  overviewSig,
  startEventLoop,
  wideLayoutSig,
} from "./state";

const showSkeletonSig = signal<boolean>(false);
const initialResultGate = createInitialResultGate(120);

window.addEventListener("resize", () => {
  wideLayoutSig.value = window.innerWidth >= 880;
});

const skeletonTimer = window.setTimeout(() => {
  if (overviewSig.value === null && bootErrorSig.value === null) {
    showSkeletonSig.value = true;
  }
}, 1800);

effect(() => {
  if (overviewSig.value !== null || bootErrorSig.value !== null) {
    window.clearTimeout(skeletonTimer);
  }
  const ready =
    hostReadySig.value &&
    (overviewSig.value !== null || bootErrorSig.value !== null || showSkeletonSig.value);
  if (ready) {
    revealOrbitBoot();
  }
});

// Register MCP Apps handlers BEFORE bridge.connect() so no initial notification is missed.
bridge.ontoolresult = (result) => {
  handleInitialToolResult(result);
  if (overviewSig.peek() !== null) {
    initialResultGate.notify();
  }
};
connectHostTheming(bridge);

async function boot(): Promise<void> {
  const root = document.getElementById("root");
  if (root) render(<App showSkeletonSig={showSkeletonSig} />, root);
  const ok = await bootOrbitApp(bridge, {
    fallbackDelayMs: 2_500,
    onFallback: () => {
      hostReadySig.value = true;
    },
    onConnected: () => {
      const caps = bridge.getHostCapabilities();
      canMessageSig.value = Boolean(caps?.message);
      canContextSig.value = Boolean(caps?.updateModelContext);
      hostReadySig.value = true;
    },
    onError: (err) => {
      bootErrorSig.value = err instanceof Error ? err.message : String(err);
      hostReadySig.value = true;
    },
  });
  if (!ok) return;
  if (!overviewSig.peek()) {
    await initialResultGate.wait();
  }
  if (overviewSig.peek()) {
    window.setTimeout(() => void loadOverview(true), 600);
  } else {
    await loadOverview(false);
  }
  void startEventLoop();
}

void boot();
