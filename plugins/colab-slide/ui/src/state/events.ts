import type { ToolResultPayload } from "@agy-orbit/ui";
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
  loadFiles,
  loadOverview,
  loadSessionDetail,
} from "./overview";

let eventCursor = 0;
let pollRunning = false;
let pollActive = false;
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
  if (!visibilityBound && typeof document !== "undefined") {
    visibilityBound = true;
    document.addEventListener("visibilitychange", () => {
      if (document.hidden) {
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
  pollActive = true;
  while (pollRunning && pollActive && (typeof document === "undefined" || !document.hidden)) {
    try {
      const res = await callServerTool<PollResponse>(
        "ui_poll_events",
        { cursor: eventCursor, waitMs: 10_000 },
        25_000,
      );
      if (!pollActive) break;
      eventCursor = res.cursor;
      if (res.reset) {
        await loadOverview(false);
      } else {
        for (const ev of res.events || []) applyEvent(ev.type, ev.payload);
      }
    } catch {
      if (!pollActive) break;
      await new Promise((r) => setTimeout(r, 1500));
    }
  }
  pollActive = false;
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
