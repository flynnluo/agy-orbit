import { applyDocumentTheme, applyHostContext, connectHostTheming } from "@agy-orbit/ui";
import { effect } from "@preact/signals";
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

window.addEventListener("resize", () => {
  wideLayoutSig.value = window.innerWidth >= 880;
});

const hostFallbackTimer = window.setTimeout(() => {
  if (!hostReadySig.value) {
    const prefersDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
    applyDocumentTheme(prefersDark ? "dark" : "light");
    hostReadySig.value = true;
  }
}, 450);

effect(() => {
  if (hostReadySig.value) {
    document.documentElement.setAttribute("data-boot", "ready");
  }
});

// Register MCP Apps handlers BEFORE bridge.connect() so no initial notification is missed.
bridge.ontoolresult = handleInitialToolResult;
connectHostTheming(bridge);

async function boot(): Promise<void> {
  const root = document.getElementById("root");
  if (root) render(<App />, root);
  try {
    await bridge.connect();
    window.clearTimeout(hostFallbackTimer);
    applyHostContext(bridge.getHostContext());
    const caps = bridge.getHostCapabilities();
    canMessageSig.value = Boolean(caps?.message);
    canContextSig.value = Boolean(caps?.updateModelContext);
    hostReadySig.value = true;
    if (overviewSig.value) {
      window.setTimeout(() => void loadOverview(true), 80);
    } else {
      await loadOverview(false);
      window.setTimeout(() => void loadOverview(true), 80);
    }
    void startEventLoop();
  } catch (err) {
    window.clearTimeout(hostFallbackTimer);
    const prefersDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
    applyDocumentTheme(prefersDark ? "dark" : "light");
    hostReadySig.value = true;
    bootErrorSig.value = err instanceof Error ? err.message : String(err);
  }
}

void boot();
