import { createRefreshAction, pushToast, type ToastTone, type ToolResultPayload } from "@agy-orbit/ui";
import { effect, signal } from "@preact/signals";
import { callServerTool, sendMessage, updateModelContext } from "./bridge";
import { formatStreamText } from "./format";
import {
  appendExecOutput,
  normalizeCandidates,
  normalizeCcuHistory,
  type AcceleratorCandidate,
  type AlertNotice,
  type ConsoleItem,
  type CcuSample,
  type DiagnosticsSnapshot,
  type ExecOutputEntry,
  type HeadlessJob,
  type KeepAliveState,
  type MonitorSettings,
  type NotebookCell,
  type NotebookDoc,
  type NotebookOpenResult,
  type NotebookSaveResult,
  type OverviewPayload,
  type PollResponse,
  type ProbeSnapshot,
  type QueueMode,
  type QueueTask,
  type SessionInfo,
  type SlideProfile,
} from "./types";

export type DrawerTab = "queue" | "files" | "metrics" | null;

export interface FileEntry {
  name: string;
  path: string;
  type: "file" | "directory" | string;
  size?: number;
  lastModified?: string;
}

export interface NotebookConflict {
  diskHash: string;
  diskMtimeMs: number;
  diskNotebook: NotebookDoc;
}

export interface NotebookState {
  location: "local" | "remote";
  path: string;
  hash: string;
  mtimeMs: number;
  doc: NotebookDoc;
  dirty: boolean;
  saving: boolean;
  loading: boolean;
  runningCellId: string | null;
  conflict: NotebookConflict | null;
  error: string | null;
}

export const hostReadySig = signal<boolean>(false);
export const overviewSig = signal<OverviewPayload | null>(null);
export const activeSessionSig = signal<string | null>(null);
export const secondarySessionSig = signal<string | null>(null);
export const splitEnabledSig = signal<boolean>(false);
export const splitRatioSig = signal<number>(0.5);
export const drawerTabSig = signal<DrawerTab>("queue");
export const wideLayoutSig = signal<boolean>(typeof window !== "undefined" ? window.innerWidth >= 880 : false);

export const consoleItemsSig = signal<Record<string, ConsoleItem[]>>({});
export const notebooksSig = signal<Record<string, NotebookState>>({});

export const filesPathSig = signal<string>("content");
export const filesItemsSig = signal<FileEntry[]>([]);
export const filesLoadingSig = signal<boolean>(false);
export const filesErrorSig = signal<string | null>(null);

const refreshAction = createRefreshAction(async () => fetchOverview(true));
export const refreshingSig = refreshAction.refreshing;
export const refreshDoneSig = refreshAction.done;

const QUEUE_STORAGE_KEY = "cs.queueBuilder.v1";
const DEFAULT_QUEUE_CANDIDATES: AcceleratorCandidate[] = [
  { gpu: "A100", highMem: true },
  { gpu: "L4" },
  { gpu: "T4" },
];

function loadSavedQueueBuilder(): { mode: QueueMode; candidates: AcceleratorCandidate[] } {
  try {
    if (typeof localStorage === "undefined") {
      return { mode: "fallback", candidates: DEFAULT_QUEUE_CANDIDATES };
    }
    const raw = localStorage.getItem(QUEUE_STORAGE_KEY);
    if (!raw) return { mode: "fallback", candidates: DEFAULT_QUEUE_CANDIDATES };
    const parsed = JSON.parse(raw) as { mode?: unknown; candidates?: unknown };
    const mode: QueueMode = parsed?.mode === "queue" ? "queue" : "fallback";
    const candidates = normalizeCandidates(parsed?.candidates);
    return {
      mode,
      candidates: candidates.length > 0 ? candidates : DEFAULT_QUEUE_CANDIDATES,
    };
  } catch {
    return { mode: "fallback", candidates: DEFAULT_QUEUE_CANDIDATES };
  }
}

const initialBuilder = loadSavedQueueBuilder();

export const qNameSig = signal<string>("");
export const qModeSig = signal<QueueMode>(initialBuilder.mode);
export const qCandidatesSig = signal<AcceleratorCandidate[]>(initialBuilder.candidates);
export const qPollSecSig = signal<number>(45);
export const qMaxWaitMinSig = signal<number>(60);

let queuePersistReady = false;
effect(() => {
  const mode = qModeSig.value;
  const candidates = qCandidatesSig.value;
  if (!queuePersistReady) {
    queuePersistReady = true;
    return;
  }
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(QUEUE_STORAGE_KEY, JSON.stringify({ mode, candidates }));
    }
  } catch {
    // ignore storage quota/privacy failures
  }
});

export const stoppingSetSig = signal<Set<string>>(new Set());
export const confirmStopAllSig = signal<boolean>(false);
export const lightboxSrcSig = signal<string | null>(null);
export const nowTickSig = signal<number>(Date.now());
export const canMessageSig = signal<boolean>(false);
export const canContextSig = signal<boolean>(false);
export const bootErrorSig = signal<string | null>(null);

let eventCursor = 0;
let pollRunning = false;
let tickerTimer: number | null = null;
let initializedView = false;

function inferToastTone(msg: string): ToastTone {
  const m = msg.toLowerCase();
  if (/(fail|error|conflict|cannot|invalid|required|denied)/.test(m)) return "err";
  if (/(warn|pause|limit|412|429|stop)/.test(m)) return "warn";
  if (/(updated|saved|loaded|reloaded|adopted|deleted|started|copied|inserted|downloaded|ready|ok\b)/.test(m)) return "ok";
  return "info";
}

export function showToast(msg: string, tone?: ToastTone): void {
  pushToast(msg, tone || inferToastTone(msg), 3200);
}

export async function callUiAction<T = Record<string, unknown>>(
  action: string,
  payload: Record<string, unknown> = {},
  timeoutMs = 120_000,
): Promise<T> {
  return callServerTool<T>("ui_action", { action, ...payload }, timeoutMs);
}

function clearRemovedSessionState(name: string, prevActive: string | null): void {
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

async function fetchOverview(refresh = true): Promise<boolean> {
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
export async function openNotebook(
  sessionName: string,
  location: "scratch" | "local" | "remote" = "scratch",
  path?: string,
): Promise<void> {
  const prev = notebooksSig.value[sessionName];
  notebooksSig.value = {
    ...notebooksSig.value,
    [sessionName]: {
      location: location === "remote" ? "remote" : "local",
      path: path || prev?.path || "",
      hash: prev?.hash || "",
      mtimeMs: prev?.mtimeMs || 0,
      doc: prev?.doc || { nbformat: 4, nbformatMinor: 5, metadata: {}, cells: [] },
      dirty: false,
      saving: false,
      loading: true,
      runningCellId: null,
      conflict: null,
      error: null,
    },
  };
  try {
    const res = await callUiAction<NotebookOpenResult>(
      "notebook_open",
      { sessionName, location, ...(path ? { path } : {}) },
      60_000,
    );
    if (!res.ok || !res.notebook) throw new Error(res.error || "Failed to load notebook.");
    notebooksSig.value = {
      ...notebooksSig.value,
      [sessionName]: {
        location: res.location || "local",
        path: res.path || "",
        hash: res.hash || "",
        mtimeMs: res.mtimeMs || Date.now(),
        doc: res.notebook,
        dirty: false,
        saving: false,
        loading: false,
        runningCellId: null,
        conflict: null,
        error: null,
      },
    };
  } catch (err) {
    notebooksSig.value = {
      ...notebooksSig.value,
      [sessionName]: {
        ...notebooksSig.value[sessionName],
        loading: false,
        error: err instanceof Error ? err.message : String(err),
      },
    };
  }
}

export function mutateNotebook(sessionName: string, fn: (cells: NotebookCell[]) => NotebookCell[]): void {
  const cur = notebooksSig.value[sessionName];
  if (!cur) return;
  const cells = fn(cur.doc.cells.map((c) => ({ ...c })));
  notebooksSig.value = {
    ...notebooksSig.value,
    [sessionName]: { ...cur, doc: { ...cur.doc, cells }, dirty: true, error: null },
  };
}

export async function saveNotebook(
  sessionName: string,
  opts: { force?: boolean; asPath?: string; location?: "local" | "remote" } = {},
): Promise<boolean> {
  const cur = notebooksSig.value[sessionName];
  if (!cur) return false;
  const targetPath = opts.asPath || cur.path;
  const targetLoc = opts.location || cur.location;
  if (!targetPath) {
    showToast("Bind a local or remote .ipynb path first.");
    return false;
  }
  notebooksSig.value = {
    ...notebooksSig.value,
    [sessionName]: { ...cur, saving: true, error: null },
  };
  try {
    const res = await callUiAction<NotebookSaveResult>(
      "notebook_save",
      {
        sessionName,
        location: targetLoc,
        path: targetPath,
        notebook: cur.doc,
        expectedHash: opts.asPath ? undefined : cur.hash || undefined,
        force: Boolean(opts.force),
      },
      60_000,
    );

    if (res.conflict && res.diskNotebook) {
      notebooksSig.value = {
        ...notebooksSig.value,
        [sessionName]: {
          ...notebooksSig.value[sessionName],
          saving: false,
          conflict: {
            diskHash: res.diskHash || "",
            diskMtimeMs: res.diskMtimeMs || Date.now(),
            diskNotebook: res.diskNotebook,
          },
        },
      };
      showToast("Notebook changed externally — resolve conflict.");
      return false;
    }
    if (!res.ok) throw new Error(res.error || "Save failed.");
    notebooksSig.value = {
      ...notebooksSig.value,
      [sessionName]: {
        ...notebooksSig.value[sessionName],
        location: res.location || targetLoc,
        path: res.path || targetPath,
        hash: res.hash || "",
        mtimeMs: res.mtimeMs || Date.now(),
        dirty: false,
        saving: false,
        conflict: null,
        error: null,
      },
    };
    showToast(opts.asPath ? `Saved copy -> ${res.path}` : "Notebook saved.");
    return true;
  } catch (err) {
    notebooksSig.value = {
      ...notebooksSig.value,
      [sessionName]: {
        ...notebooksSig.value[sessionName],
        saving: false,
        error: err instanceof Error ? err.message : String(err),
      },
    };
    showToast(err instanceof Error ? err.message : String(err));
    return false;
  }
}

export function resolveConflictReload(sessionName: string): void {
  const cur = notebooksSig.value[sessionName];
  if (!cur?.conflict) return;
  notebooksSig.value = {
    ...notebooksSig.value,
    [sessionName]: {
      ...cur,
      doc: cur.conflict.diskNotebook,
      hash: cur.conflict.diskHash,
      mtimeMs: cur.conflict.diskMtimeMs,
      dirty: false,
      conflict: null,
      error: null,
    },
  };
  showToast("Reloaded external notebook version.");
}

export async function runNotebookCell(sessionName: string, cellId: string): Promise<boolean> {
  const cur = notebooksSig.value[sessionName];
  if (!cur) return false;
  const cell = cur.doc.cells.find((c) => c.id === cellId);
  if (!cell || cell.type !== "code") return false;
  notebooksSig.value = {
    ...notebooksSig.value,
    [sessionName]: {
      ...cur,
      runningCellId: cellId,
      doc: {
        ...cur.doc,
        cells: cur.doc.cells.map((c) => (c.id === cellId ? { ...c, outputs: [] } : c)),
      },
    },
  };
  try {
    const res = await callUiAction<{
      ok: boolean;
      executionCount: number | null;
      outputs: ExecOutputEntry[];
      error?: string;
    }>("notebook_run_cell", { sessionName, cellId, code: cell.source }, 3_600_000);
    const latest = notebooksSig.value[sessionName];
    if (latest) {
      notebooksSig.value = {
        ...notebooksSig.value,
        [sessionName]: {
          ...latest,
          runningCellId: null,
          dirty: true,
          doc: {
            ...latest.doc,
            cells: latest.doc.cells.map((c) =>
              c.id === cellId
                ? { ...c, executionCount: res.executionCount, outputs: res.outputs || c.outputs || [] }
                : c,
            ),
          },
        },
      };
      if (!latest.conflict && latest.path) {
        void saveNotebook(sessionName);
      }
    }
    return Boolean(res.ok);
  } catch (err) {
    const latest = notebooksSig.value[sessionName];
    if (latest) {
      notebooksSig.value = {
        ...notebooksSig.value,
        [sessionName]: { ...latest, runningCellId: null, error: err instanceof Error ? err.message : String(err) },
      };
    }
    showToast(err instanceof Error ? err.message : String(err));
    return false;
  }
}

export async function runAllCells(sessionName: string): Promise<void> {
  const cur = notebooksSig.value[sessionName];
  if (!cur) return;
  const codeIds = cur.doc.cells.filter((c) => c.type === "code" && c.source.trim()).map((c) => c.id);
  for (const id of codeIds) {
    const ok = await runNotebookCell(sessionName, id);
    if (!ok) break;
  }
}

export function buildHandoffSummary(sessionName: string | null, note?: string): string {
  const ov = overviewSig.value;
  const sess = ov?.sessions.find((s) => s.name === sessionName);
  const lines: string[] = [];
  if (note) lines.push(note, "");
  if (ov?.usage.ok) {
    lines.push(`CCU: ${ov.usage.balance?.toFixed(2)} | Rate: ${ov.usage.rateHourly?.toFixed(2)}/h`);
  }
  if (sess) {
    lines.push(`Session: ${sess.name} (${sess.hardwareLabel}, ${sess.shapeLabel}, ${sess.status})`);
    const items = consoleItemsSig.value[sess.name] || [];
    const last = items[items.length - 1];
    if (last) {
      const txt = last.outputs
        .map((o) => (o.type === "stream" ? formatStreamText(o.text || "") : o.type === "error" ? `${o.ename}: ${o.evalue}` : o.text || ""))
        .join("\n")
        .slice(-2400);
      if (txt.trim()) lines.push("", "Latest output:", "```", txt.trim(), "```");
    }
  }
  return lines.join("\n") || "Colab Slide status";
}

export async function runComposerCommand(sessionName: string, raw: string): Promise<void> {
  const text = raw.trim();
  if (!text) return;
  if (text === "/help") {
    showToast("/agy [note] | /ctx [clear|note] | /agy-new [note] | Python / !shell / %%bash");
    return;
  }
  if (/^\/(agy|send)(\s|$)/i.test(text)) {
    if (!canMessageSig.value) {
      showToast("Messaging AGY is unavailable in this view.");
      return;
    }
    const note = text.replace(/^\/(agy|send)\s*/i, "").trim();
    await sendMessage(buildHandoffSummary(sessionName, note), "current");
    showToast("Sent output to AGY conversation.");
    return;
  }
  if (/^\/agy-new(\s|$)/i.test(text)) {
    if (!canMessageSig.value) {
      showToast("Starting AGY conversation is unavailable in this view.");
      return;
    }
    const note = text.replace(/^\/agy-new\s*/i, "").trim();
    await sendMessage(buildHandoffSummary(sessionName, note), "new");
    showToast("Started background AGY conversation.");
    return;
  }
  if (/^\/(ctx|attach)(\s|$)/i.test(text)) {
    if (!canContextSig.value) {
      showToast("Context attachment is unavailable in this view.");
      return;
    }
    const arg = text.replace(/^\/(ctx|attach)\s*/i, "").trim();
    if (arg.toLowerCase() === "clear") {
      await updateModelContext(null);
      showToast("Cleared attached Colab context.");
    } else {
      await updateModelContext(buildHandoffSummary(sessionName, arg), `Colab: ${sessionName}`);
      showToast("Attached Colab context to next AGY message.");
    }
    return;
  }
  await callUiAction("execute", { sessionName, code: text });
}

// ---- Delta event reducer ----
function applyEvent(type: string, payload: unknown): void {
  const ov = overviewSig.value;
  if (type === "usage_updated" && ov) {
    overviewSig.value = { ...ov, usage: payload as OverviewPayload["usage"] };
    return;
  }
  if (type === "overview_updated" && ov) {
    const delta = payload as { orphans?: SessionInfo[]; latestCcuSample?: CcuSample; serverTime?: number };
    const nextHist = delta.latestCcuSample
      ? normalizeCcuHistory([...ov.ccuHistory, delta.latestCcuSample], 240)
      : ov.ccuHistory;
    overviewSig.value = {
      ...ov,
      ...(delta.orphans ? { orphans: delta.orphans } : {}),
      ccuHistory: nextHist,
      serverTime: delta.serverTime || Date.now(),
    };
    return;
  }
  if (type === "session_updated" && ov) {
    const s = payload as SessionInfo;
    const idx = ov.sessions.findIndex((x) => x.name === s.name);
    const sessions = idx >= 0 ? ov.sessions.map((x, i) => (i === idx ? s : x)) : [...ov.sessions, s];
    overviewSig.value = { ...ov, sessions };
    ensureSelectedSessions();
    return;
  }
  if (type === "session_removed" && ov) {
    const { name } = payload as { name: string };
    const prevActive = activeSessionSig.value;
    const remaining = ov.sessions.filter((x) => x.name !== name);
    overviewSig.value = { ...ov, sessions: remaining };
    clearRemovedSessionState(name, prevActive);
    ensureSelectedSessions();
    if (remaining.length === 0 && drawerTabSig.value === "files") {
      drawerTabSig.value = "queue";
    } else if (prevActive === name && drawerTabSig.value === "files" && activeSessionSig.value) {
      void loadFiles("content");
    }
    return;
  }
  if (type === "probe_updated" && ov) {
    const { sessionName, probe } = payload as { sessionName: string; probe: ProbeSnapshot };
    overviewSig.value = {
      ...ov,
      sessions: ov.sessions.map((s) => (s.name === sessionName ? { ...s, probe } : s)),
    };
    return;
  }
  if (type === "keepalive_updated" && ov) {
    const { sessionName, keepAlive } = payload as { sessionName: string; keepAlive: KeepAliveState };
    overviewSig.value = {
      ...ov,
      sessions: ov.sessions.map((s) => (s.name === sessionName ? { ...s, keepAlive } : s)),
    };
    return;
  }
  if (type === "queue_updated" && ov) {
    const q = payload as QueueTask;
    const idx = ov.queues.findIndex((x) => x.queueId === q.queueId);
    const queues = idx >= 0 ? ov.queues.map((x, i) => (i === idx ? q : x)) : [q, ...ov.queues];
    overviewSig.value = { ...ov, queues };
    return;
  }
  if (type === "job_updated" && ov) {
    const j = payload as HeadlessJob;
    const idx = ov.jobs.findIndex((x) => x.jobId === j.jobId);
    const jobs = idx >= 0 ? ov.jobs.map((x, i) => (i === idx ? j : x)) : [j, ...ov.jobs];
    const pendingCleanupJobs = jobs.filter((x) => x.pendingCleanup && x.endpoint);
    overviewSig.value = { ...ov, jobs, pendingCleanupJobs };
    return;
  }
  if (type === "profile_updated" && ov) {
    const { profiles } = payload as { profiles: SlideProfile[] };
    overviewSig.value = { ...ov, profiles };
    return;
  }
  if (type === "settings_updated" && ov) {
    overviewSig.value = { ...ov, settings: payload as MonitorSettings };
    return;
  }
  if (type === "diagnostics_updated" && ov) {
    overviewSig.value = { ...ov, diagnostics: payload as DiagnosticsSnapshot };
    return;
  }
  if (type === "alert" && ov) {
    const al = payload as AlertNotice;
    overviewSig.value = { ...ov, alerts: [...ov.alerts.slice(-14), al] };
    if (al.level !== "info") showToast(al.message);
    return;
  }
  if (type === "console_item") {
    const it = payload as ConsoleItem;
    const cur = consoleItemsSig.value[it.sessionName] || [];
    const idx = cur.findIndex((x) => x.runId === it.runId);
    const next = idx >= 0 ? cur.map((x, i) => (i === idx ? it : x)) : [...cur, it].slice(-120);
    consoleItemsSig.value = { ...consoleItemsSig.value, [it.sessionName]: next };
    return;
  }
  if (type === "console_output") {
    const d = payload as { sessionName: string; runId: string; cellId?: string | null; output: ExecOutputEntry };
    const cur = consoleItemsSig.value[d.sessionName] || [];
    const idx = cur.findIndex((x) => x.runId === d.runId);
    if (idx >= 0) {
      const outputs = [...cur[idx].outputs];
      appendExecOutput(outputs, d.output);
      const nextItem = { ...cur[idx], outputs };
      consoleItemsSig.value = {
        ...consoleItemsSig.value,
        [d.sessionName]: cur.map((x, i) => (i === idx ? nextItem : x)),
      };
    }
    if (d.cellId) {
      const nb = notebooksSig.value[d.sessionName];
      if (nb) {
        notebooksSig.value = {
          ...notebooksSig.value,
          [d.sessionName]: {
            ...nb,
            doc: {
              ...nb.doc,
              cells: nb.doc.cells.map((c) => {
                if (c.id !== d.cellId) return c;
                const outs = [...(c.outputs || [])];
                appendExecOutput(outs, d.output);
                return { ...c, outputs: outs };
              }),
            },
          },
        };
      }
    }
  }
}

export async function startEventLoop(): Promise<void> {
  if (pollRunning) return;
  pollRunning = true;
  if (tickerTimer === null) {
    tickerTimer = window.setInterval(() => {
      nowTickSig.value = Date.now();
    }, 1000);
  }
  while (pollRunning) {
    try {
      const res = await callServerTool<PollResponse>(
        "ui_poll_events",
        { cursor: eventCursor, waitMs: 10_000 },
        25_000,
      );
      eventCursor = res.cursor;
      if (res.reset) {
        await loadOverview(false);
      } else {
        for (const ev of res.events || []) applyEvent(ev.type, ev.payload);
      }
    } catch {
      await new Promise((r) => setTimeout(r, 1500));
    }
  }
}

export function handleInitialToolResult(result: ToolResultPayload): void {
  const sc = (result?.structuredContent || {}) as Record<string, unknown>;
  const ov = sc.overview && typeof sc.overview === "object"
    ? (sc.overview as OverviewPayload)
    : Array.isArray(sc.sessions)
      ? (sc as unknown as OverviewPayload)
      : null;
  if (ov) ingestOverview(ov);
  if (typeof sc.focusSessionName === "string") {
    activeSessionSig.value = sc.focusSessionName;
    drawerTabSig.value = null;
    void loadSessionDetail(sc.focusSessionName);
  }
}
