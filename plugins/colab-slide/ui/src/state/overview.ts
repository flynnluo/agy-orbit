import { createRefreshAction } from "@agy-orbit/ui";
import { effect } from "@preact/signals";
import { callServerTool } from "../bridge";
import { normalizeCcuHistory } from "../types";
import type {
  ConsoleItem,
  DiagnosticsSnapshot,
  MonitorSettings,
  OverviewPayload,
  SessionInfo,
  SlideProfile,
} from "../types";
import {
  activeSessionSig,
  bootErrorSig,
  callUiAction,
  confirmStopAllSig,
  consoleItemsSig,
  drawerTabSig,
  filesErrorSig,
  filesItemsSig,
  filesLoadingSig,
  filesPathSig,
  hydrateQueueBuilder,
  notebooksSig,
  overviewSig,
  qCandidatesSig,
  qModeSig,
  refreshAction,
  registerOverviewFetcher,
  schedulePersistQueueBuilder,
  secondarySessionSig,
  showToast,
  splitEnabledSig,
  stoppingSetSig,
  wideLayoutSig,
  type FileEntry,
  type NotebookState,
} from "./signals";
import { openNotebook } from "./notebook";

let initializedView = false;
let queueEffectReady = false;
effect(() => {
  void qModeSig.value;
  void qCandidatesSig.value;
  if (!queueEffectReady) {
    queueEffectReady = true;
    return;
  }
  schedulePersistQueueBuilder();
});

export function clearRemovedSessionState(name: string, prevActive: string | null): void {
  if (name in consoleItemsSig.value) {
    const nextConsole = { ...consoleItemsSig.value };
    delete nextConsole[name];
    consoleItemsSig.value = nextConsole;
  }
  if (name in notebooksSig.value) {
    const nextNb = { ...notebooksSig.value };
    delete nextNb[name];
    notebooksSig.value = nextNb;
  }
  if (prevActive === name) {
    filesPathSig.value = "content";
    filesItemsSig.value = [];
    filesErrorSig.value = null;
  }
}

function pruneStaleSessionCaches(validNames: Set<string>): void {
  const curConsole = consoleItemsSig.value;
  if (Object.keys(curConsole).some((k) => !validNames.has(k))) {
    const next: Record<string, ConsoleItem[]> = {};
    for (const [k, v] of Object.entries(curConsole)) {
      if (validNames.has(k)) next[k] = v;
    }
    consoleItemsSig.value = next;
  }
  const curNb = notebooksSig.value;
  if (Object.keys(curNb).some((k) => !validNames.has(k))) {
    const next: Record<string, NotebookState> = {};
    for (const [k, v] of Object.entries(curNb)) {
      if (validNames.has(k)) next[k] = v;
    }
    notebooksSig.value = next;
  }
  if (validNames.size === 0) {
    filesPathSig.value = "content";
    filesItemsSig.value = [];
    filesErrorSig.value = null;
    if (drawerTabSig.value === "files") {
      drawerTabSig.value = "queue";
    }
  }
}

export function ingestOverview(ov: OverviewPayload): void {
  overviewSig.value = {
    ...ov,
    ccuHistory: normalizeCcuHistory(ov.ccuHistory || [], 240),
    profiles: ov.profiles || [],
  };
  hydrateQueueBuilder(ov.settings);
  pruneStaleSessionCaches(new Set((ov.sessions || []).map((s) => s.name)));
  ensureSelectedSessions();
  if (!initializedView) {
    initializedView = true;
    const hasSess = (ov.sessions || []).length > 0;
    drawerTabSig.value = hasSess ? null : "queue";
  }
}

export function ensureSelectedSessions(): void {
  const sessions = overviewSig.value?.sessions || [];
  if (sessions.length === 0) {
    activeSessionSig.value = null;
    secondarySessionSig.value = null;
    return;
  }
  const names = new Set(sessions.map((s) => s.name));
  if (!activeSessionSig.value || !names.has(activeSessionSig.value)) {
    activeSessionSig.value = sessions[0].name;
    void loadSessionDetail(sessions[0].name);
    void openNotebook(sessions[0].name, "scratch");
  }
  if (splitEnabledSig.value && sessions.length >= 2) {
    if (!secondarySessionSig.value || !names.has(secondarySessionSig.value) || secondarySessionSig.value === activeSessionSig.value) {
      const other = sessions.find((s) => s.name !== activeSessionSig.value);
      if (other) {
        secondarySessionSig.value = other.name;
        void loadSessionDetail(other.name);
        void openNotebook(other.name, "scratch");
      }
    }
  }
}

export function selectSession(name: string, pane: "primary" | "secondary" = "primary"): void {
  if (pane === "secondary") {
    secondarySessionSig.value = name;
  } else {
    activeSessionSig.value = name;
  }
  void loadSessionDetail(name);
  if (!notebooksSig.value[name]) {
    void openNotebook(name, "scratch");
  }
  if (!wideLayoutSig.value && drawerTabSig.value !== null) {
    drawerTabSig.value = null;
  }
}

export async function fetchOverview(refresh = true): Promise<boolean> {
  try {
    const ov = await callServerTool<OverviewPayload>("ui_overview", { refresh }, 40_000);
    if (ov && Array.isArray(ov.sessions)) ingestOverview(ov);
    bootErrorSig.value = null;
    return true;
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    if (!overviewSig.value) bootErrorSig.value = msg;
    showToast(msg);
    return false;
  }
}

export async function loadOverview(refresh = true, animate = false): Promise<void> {
  if (animate) {
    await refreshAction.trigger();
    return;
  }
  await fetchOverview(refresh);
}

export async function loadSessionDetail(name: string): Promise<void> {
  try {
    const res = await callServerTool<{ session: SessionInfo | null; items: ConsoleItem[] }>(
      "ui_session_detail",
      { sessionName: name },
    );
    consoleItemsSig.value = { ...consoleItemsSig.value, [name]: res.items || [] };
  } catch {
    // ignore transient session detail errors
  }
}

export async function loadFiles(path = filesPathSig.value): Promise<void> {
  const s = activeSessionSig.value;
  if (!s) return;
  filesLoadingSig.value = true;
  filesErrorSig.value = null;
  try {
    const res = await callUiAction<{ ok: boolean; path: string; items: FileEntry[] }>("files_op", {
      sessionName: s,
      fileAction: "ls",
      path,
    });
    filesPathSig.value = res.path || path;
    filesItemsSig.value = res.items || [];
  } catch (err) {
    filesErrorSig.value = err instanceof Error ? err.message : String(err);
  } finally {
    filesLoadingSig.value = false;
  }
}

export async function saveSettings(patch: Partial<MonitorSettings>, msg = "Settings saved."): Promise<void> {
  try {
    const res = await callUiAction<{ settings: MonitorSettings }>("settings_update", { patch });
    const ov = overviewSig.value;
    if (ov && res.settings) {
      overviewSig.value = { ...ov, settings: res.settings };
    }
    showToast(msg);
  } catch (err) {
    showToast(err instanceof Error ? err.message : String(err));
  }
}

export async function refreshDiagnostics(silent = false): Promise<void> {
  try {
    const res = await callUiAction<DiagnosticsSnapshot>("diagnostics_refresh", { checkTokenInfo: true }, 30_000);
    const ov = overviewSig.value;
    if (ov) overviewSig.value = { ...ov, diagnostics: res };
    if (!silent) showToast("Diagnostics updated.");
  } catch (err) {
    if (!silent) showToast(err instanceof Error ? err.message : String(err));
    throw err;
  }
}

const diagRefreshAction = createRefreshAction(
  async () => {
    try {
      await refreshDiagnostics(false);
      return true;
    } catch {
      return false;
    }
  },
  { minSpinMs: 520, doneMs: 1000, snapTurn: true },
);
export const diagRefreshingSig = diagRefreshAction.refreshing;
export const diagDoneSig = diagRefreshAction.done;
export const triggerDiagnosticsRefresh = diagRefreshAction.trigger;

export async function stopSession(name: string): Promise<void> {
  if (stoppingSetSig.value.has(name)) return;
  const next = new Set(stoppingSetSig.value);
  next.add(name);
  stoppingSetSig.value = next;
  try {
    await callUiAction("stop", { sessionName: name }, 50_000);
    showToast(`Stopped '${name}'.`);
  } catch (err) {
    showToast(err instanceof Error ? err.message : String(err));
  } finally {
    const done = new Set(stoppingSetSig.value);
    done.delete(name);
    stoppingSetSig.value = done;
  }
}

export async function stopAllSessions(): Promise<void> {
  confirmStopAllSig.value = false;
  try {
    const res = await callUiAction<{ ok: boolean; stopped: string[]; errors: string[] }>("stop_all", {}, 65_000);
    showToast(
      res.ok
        ? `Stopped ${res.stopped.length} runtime(s).`
        : `Stopped ${res.stopped.length}; errors: ${res.errors.join("; ")}`,
    );
    await loadOverview(false);
  } catch (err) {
    showToast(err instanceof Error ? err.message : String(err));
  }
}

// ---- Profiles ----
export async function upsertProfile(profile: Partial<SlideProfile> & { name: string }): Promise<void> {
  const res = await callUiAction<{ profile: SlideProfile }>("profile_upsert", { profile });
  showToast(`Saved profile '${res.profile.name}'.`);
}

export async function deleteProfile(id: string): Promise<void> {
  await callUiAction("profile_delete", { id });
  showToast("Profile deleted.");
}

export async function launchProfile(profile: SlideProfile): Promise<void> {
  await callUiAction("queue_create", { profile: profile.id });
  showToast(`Started '${profile.name}'.`);
}

// ---- Notebook bidirectional I/O with SHA-256 optimistic lock ----

registerOverviewFetcher(fetchOverview);
