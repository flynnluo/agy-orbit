import type { ToolResultPayload } from "../kit";
import { callServerTool } from "../bridge";
import {
  appendExecOutput,
  normalizeCcuHistory,
  type AlertNotice,
  type ConsoleItem,
  type CcuSample,
  type DiagnosticsSnapshot,
  type ExecOutputEntry,
  type HeadlessJob,
  type KeepAliveState,
  type MonitorSettings,
  type OverviewPayload,
  type PollResponse,
  type ProbeSnapshot,
  type QueueTask,
  type SessionInfo,
  type SlideProfile,
  type WebWatchState,
} from "../types";
import {
  activeSessionSig,
  consoleItemsSig,
  drawerTabSig,
  notebooksSig,
  nowTickSig,
  overviewSig,
  showToast,
} from "./signals";
import {
  clearRemovedSessionState,
  ensureSelectedSessions,
  ingestOverview,
  loadOverview,
  loadSessionDetail,
  migrateRenamedSessionCaches,
  selectSession,
} from "./overview";

let eventCursor = 0;
let pollRunning = false;
let pollActive = false;
let pollGen = 0;
let tickerTimer: number | null = null;
let visibilityBound = false;

function startTicker(): void {
  if (tickerTimer === null && (typeof document === "undefined" || !document.hidden)) {
    tickerTimer = window.setInterval(() => {
      nowTickSig.value = Date.now();
    }, 1000);
  }
}

function stopTicker(): void {
  if (tickerTimer !== null) {
    window.clearInterval(tickerTimer);
    tickerTimer = null;
  }
}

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
    const remaining = ov.sessions.filter((x) => x.name !== name);
    overviewSig.value = { ...ov, sessions: remaining };
    clearRemovedSessionState(name);
    ensureSelectedSessions();
    return;
  }
  if (type === "session_renamed" && ov) {
    const { oldName, newName, session } = payload as { oldName: string; newName: string; session: SessionInfo };
    const sessions = ov.sessions.map((x) => (x.name === oldName ? session : x));
    if (!sessions.some((x) => x.name === newName)) sessions.push(session);
    overviewSig.value = { ...ov, sessions };
    migrateRenamedSessionCaches(oldName, newName);
    return;
  }
  if (type === "web_watch_updated" && ov) {
    const w = payload as WebWatchState;
    const prevStatus = ov.webWatch?.status;
    overviewSig.value = { ...ov, webWatch: w };
    if (w.status === "adopted" && prevStatus !== "adopted" && w.adoptedSession?.name) {
      selectSession(w.adoptedSession.name, "primary");
      showToast(`Auto-adopted ${w.adoptedSession.hardwareLabel} as '${w.adoptedSession.name}'.`, "ok");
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
  if (!visibilityBound && typeof document !== "undefined") {
    visibilityBound = true;
    document.addEventListener("visibilitychange", () => {
      if (document.hidden) {
        pollGen += 1;
        pollActive = false;
        stopTicker();
      } else if (pollRunning) {
        nowTickSig.value = Date.now();
        startTicker();
        void runEventLoop();
      }
    });
  }
  if (pollRunning) return;
  pollRunning = true;
  if (typeof document !== "undefined" && document.hidden) return;
  startTicker();
  await runEventLoop();
}

async function runEventLoop(): Promise<void> {
  if (pollActive) return;
  const myGen = ++pollGen;
  pollActive = true;
  let backoffMs = 1500;
  while (pollRunning && pollActive && pollGen === myGen && (typeof document === "undefined" || !document.hidden)) {
    try {
      const res = await callServerTool<PollResponse>(
        "ui_poll_events",
        { cursor: eventCursor, waitMs: 10_000 },
        25_000,
      );
      if (pollGen !== myGen || !pollActive) break;
      backoffMs = 1500;
      eventCursor = res.cursor;
      if (res.reset) {
        await loadOverview(false);
      } else {
        for (const ev of res.events || []) applyEvent(ev.type, ev.payload);
      }
    } catch {
      if (pollGen !== myGen || !pollActive) break;
      await new Promise((r) => setTimeout(r, backoffMs));
      backoffMs = Math.min(10_000, Math.round(backoffMs * 1.5));
    }
  }
  if (pollGen === myGen) {
    pollActive = false;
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
