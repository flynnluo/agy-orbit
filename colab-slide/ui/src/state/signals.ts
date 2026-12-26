import { createRefreshAction, pushToast, type ToastTone } from "../kit";
import { signal } from "@preact/signals";
import { callServerTool } from "../bridge";
import type {
  AcceleratorCandidate,
  ConsoleItem,
  MonitorSettings,
  NotebookDoc,
  OverviewPayload,
  QueueMode,
} from "../types";

export type DrawerTab = "launch" | "usage" | "settings" | null;
export type SettingsSection = "auth" | "ssh" | "probe" | "guard" | "keepalive" | "stack" | null;

export interface FileEntry {
  name: string;
  path: string;
  type: "file" | "directory" | string;
  size?: number;
  lastModified?: string;
}

export interface FilesState {
  path: string;
  items: FileEntry[];
  loading: boolean;
  error: string | null;
  loaded: boolean;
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
export const drawerTabSig = signal<DrawerTab>(null);
export type SettingsSectionKey = Exclude<SettingsSection, null>;
export const settingsSectionSig = signal<SettingsSection>(null);
export const settingsOpenSectionsSig = signal<Set<SettingsSectionKey>>(new Set());
export const wideLayoutSig = signal<boolean>(typeof window !== "undefined" ? window.innerWidth >= 880 : false);

export const consoleItemsSig = signal<Record<string, ConsoleItem[]>>({});
export const notebooksSig = signal<Record<string, NotebookState>>({});
export const filesBySessionSig = signal<Record<string, FilesState>>({});

export const DEFAULT_QUEUE_CANDIDATES: AcceleratorCandidate[] = [
  { gpu: "A100", highMem: true },
  { gpu: "L4" },
  { gpu: "T4" },
];

export const qNameSig = signal<string>("");
export const qModeSig = signal<QueueMode>("fallback");
export const qCandidatesSig = signal<AcceleratorCandidate[]>(DEFAULT_QUEUE_CANDIDATES);
export const qPollSecSig = signal<number>(45);
export const qMaxWaitMinSig = signal<number>(60);

export const stoppingSetSig = signal<Set<string>>(new Set());
export const confirmStopAllSig = signal<boolean>(false);
export const lightboxSrcSig = signal<string | null>(null);
export const nowTickSig = signal<number>(Date.now());
export const canMessageSig = signal<boolean>(false);
export const canContextSig = signal<boolean>(false);
export const bootErrorSig = signal<string | null>(null);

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

let overviewFetcher: ((refresh?: boolean) => Promise<boolean>) | null = null;
export function registerOverviewFetcher(fn: (refresh?: boolean) => Promise<boolean>): void {
  overviewFetcher = fn;
}

export const refreshAction = createRefreshAction(async () =>
  overviewFetcher ? overviewFetcher(true) : false,
);
export const refreshingSig = refreshAction.refreshing;
export const refreshDoneSig = refreshAction.done;

let queuePersistTimer: number | null = null;
let queueHydrated = false;
let hydratingQueueBuilder = false;

export function hydrateQueueBuilder(settings?: MonitorSettings): void {
  if (queueHydrated) return;
  const qb = settings?.queueBuilder;
  if (!qb) {
    queueHydrated = true;
    return;
  }
  hydratingQueueBuilder = true;
  try {
    queueHydrated = true;
    qModeSig.value = qb.mode === "queue" ? "queue" : "fallback";
    if (typeof qb.pollIntervalSec === "number" && Number.isFinite(qb.pollIntervalSec)) {
      qPollSecSig.value = Math.min(300, Math.max(10, Math.round(qb.pollIntervalSec)));
    }
    if (typeof qb.maxWaitMin === "number" && Number.isFinite(qb.maxWaitMin)) {
      qMaxWaitMinSig.value = Math.min(360, Math.max(1, Math.round(qb.maxWaitMin)));
    }
    if (Array.isArray(qb.candidates) && qb.candidates.length > 0) {
      qCandidatesSig.value = qb.candidates;
    }
  } finally {
    hydratingQueueBuilder = false;
  }
}

export function schedulePersistQueueBuilder(): void {
  if (!queueHydrated || hydratingQueueBuilder) return;
  if (queuePersistTimer !== null) window.clearTimeout(queuePersistTimer);
  queuePersistTimer = window.setTimeout(() => {
    queuePersistTimer = null;
    const mode = qModeSig.value;
    const candidates = qCandidatesSig.value;
    const pollIntervalSec = qPollSecSig.value;
    const maxWaitMin = qMaxWaitMinSig.value;
    void callUiAction<{ settings: MonitorSettings }>("settings_update", {
      patch: { queueBuilder: { mode, candidates, pollIntervalSec, maxWaitMin } },
    })
      .then((res) => {
        const ov = overviewSig.value;
        if (ov && res.settings) {
          overviewSig.value = { ...ov, settings: res.settings };
        }
      })
      .catch(() => {});
  }, 350);
}
