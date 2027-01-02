declare const __APP_VERSION__: string | undefined;
export const APP_VERSION: string = typeof __APP_VERSION__ !== "undefined" ? __APP_VERSION__ : "0.0.0";
export const APP_NAME = "colab-slide";
export const APP_DISPLAY_NAME = "Colab Slide";
export const APP_URI = "ui://colab-slide/app.html";

export type AuthProvider = "oauth2" | "adc";
export type KeepAliveMode = "kernel" | "ssh";
export type QueueMode = "fallback" | "queue";
export type ExecutionOrigin = "agent" | "sidebar" | "job";
export type ProbeIntervalSec = 0 | 10 | 30 | 60 | 180 | 300;

export const GPU_OPTIONS = ["A100", "H100", "L4", "G4", "T4"] as const;
export const TPU_OPTIONS = ["v6e1", "v5e1"] as const;
export const HIGH_MEM_ONLY = new Set(["L4", "V5E1", "V6E1", "v5e1", "v6e1"]);

export interface AcceleratorCandidate {
  gpu?: string;
  tpu?: string;
  cpu?: boolean;
  highMem?: boolean;
}

export interface UsageSnapshot {
  ok: boolean;
  balance?: number;
  rateHourly?: number;
  assignmentsCount?: number;
  estimatedHours?: number | null;
  eligibleGpus?: string[];
  eligibleTpus?: string[];
  sampledAt?: number;
  error?: string;
}

export interface CcuSample {
  timestamp: number;
  balance: number;
  rateHourly: number;
  assignmentsCount: number;
}

export interface GpuMetrics {
  name: string;
  vramUsedMb: number;
  vramTotalMb: number;
  utilPct: number;
  tempC: number;
}

export interface RamMetrics {
  usedMb: number;
  totalMb: number;
}

export interface DiskMetrics {
  path: string;
  usedGb: number;
  totalGb: number;
  freeGb: number;
}

export interface CpuMetrics {
  cores?: number | null;
}

export interface TpuMetrics {
  name: string;
  devices: number;
}

export interface VmMetrics {
  gpu: GpuMetrics | null;
  tpu?: TpuMetrics | null;
  cpu?: CpuMetrics | null;
  ram: RamMetrics | null;
  disk: DiskMetrics | null;
  loadAvg: number[] | null;
  uptimeSec: number | null;
  driveMounted: boolean;
  pythonVersion?: string;
}

export interface ProbeSnapshot {
  ok: boolean;
  skipped?: boolean;
  reason?: string;
  source?: "ssh" | "kernel";
  metrics?: VmMetrics;
  sshWarning?: string | null;
  sshErrorKind?: string | null;
  error?: string;
  sampledAt: number;
}

export interface KeepAliveState {
  enabled: boolean;
  mode: KeepAliveMode;
  intervalMin: number;
  maxHours: number;
  stopOnExpire: boolean;
  enabledAt?: number;
  expiresAt?: number;
  lastPingAt?: number;
  nextPingAt?: number;
  consecutiveFailures: number;
  lastResult?: string;
  lastError?: string;
  lastErrorKind?: string;
}

export interface NotebookBinding {
  location: "local" | "remote";
  path: string;
  hash: string;
  mtimeMs: number;
}

export interface SessionInfo {
  name: string;
  endpoint: string;
  variant: string;
  accelerator: string;
  hardwareLabel: string;
  machineShape: string;
  shapeLabel: string;
  status: "idle" | "busy";
  running?: string | null;
  activeRunId?: string | null;
  kernelId?: string | null;
  sessionId?: string | null;
  tokenExpiresAt?: string | null;
  lastExecution?: { file: string; cell?: string | null; time: string } | null;
  isOrphan: boolean;
  webUrl: string;
  probe?: ProbeSnapshot;
  keepAlive?: KeepAliveState;
  notebookBinding?: NotebookBinding;
}

export type CandidateStatus =
  | "pending"
  | "trying"
  | "skipped_400"
  | "skipped_ineligible"
  | "transient_failed"
  | "rate_limit_429"
  | "limit_412"
  | "allocated"
  | "cancelled"
  | "invalid";

export interface CandidateAttemptState {
  label: string;
  candidate: AcceleratorCandidate;
  status: CandidateStatus;
  attempts: number;
  attemptedAt?: number;
  durationMs?: number;
  httpStatus?: number;
  lastError?: string;
}

export interface QueueTask {
  queueId: string;
  name: string;
  mode: QueueMode;
  status: "queued" | "running" | "paused_412" | "succeeded" | "failed" | "cancelled";
  round: number;
  pollIntervalSec: number;
  maxWaitMin: number;
  createdAt: number;
  updatedAt: number;
  nextAttemptAt?: number;
  candidates: CandidateAttemptState[];
  allocatedSession?: SessionInfo;
  error?: string;
  warning?: string;
  boundJobId?: string;
  cancellingInFlight?: boolean;
}

export interface JobOutputSpec {
  remotePath: string;
  localPath: string;
  tarGz?: boolean;
}

export interface JobUploadSpec {
  localPath: string;
  remotePath: string;
}

export type JobStatus =
  | "queued"
  | "provisioning"
  | "uploading"
  | "executing"
  | "downloading"
  | "stopping"
  | "completed"
  | "failed"
  | "cancelled";

export interface HeadlessJob {
  jobId: string;
  sessionName: string;
  scriptPath: string;
  args: string[];
  candidates: AcceleratorCandidate[];
  queueMode: QueueMode;
  uploads: JobUploadSpec[];
  outputs: JobOutputSpec[];
  keep: boolean;
  keepOnError: boolean;
  status: JobStatus;
  queueId?: string;
  endpoint?: string;
  pendingCleanup?: boolean;
  createdAt: number;
  updatedAt: number;
  finishedAt?: number;
  runId?: string;
  exitCode?: number;
  downloadedFiles: string[];
  savedImages: string[];
  outputNotebook?: string | null;
  logTail: string[];
  error?: string;
}

export interface SlideProfile {
  id: string;
  name: string;
  description: string;
  candidates: AcceleratorCandidate[];
  mode: QueueMode;
  pollIntervalSec: number;
  maxWaitMin: number;
  keepAlive: {
    enabled: boolean;
    mode: KeepAliveMode;
    intervalMin: number;
    maxHours: number;
    stopOnExpire: boolean;
  };
  startupScript: string | null;
  webUrl?: string | null;
  args: string[];
  envVars: Record<string, string>;
  uploads: JobUploadSpec[];
  outputs: JobOutputSpec[];
  updatedAt: number;
}

export interface ExecOutputEntry {
  type: "stream" | "display_data" | "error";
  name?: string;
  text?: string;
  ename?: string;
  evalue?: string;
  traceback?: string[];
  imageMime?: string;
  imageData?: string;
  imageTruncated?: boolean;
  savedPath?: string;
}

export interface NotebookCell {
  id: string;
  type: "code" | "markdown" | "raw";
  source: string;
  metadata: Record<string, unknown>;
  collapsed?: boolean;
  executionCount?: number | null;
  lastDurationMs?: number | null;
  outputs?: ExecOutputEntry[];
}

export interface NotebookDoc {
  nbformat: number;
  nbformatMinor: number;
  metadata: Record<string, unknown>;
  cells: NotebookCell[];
}

export interface NotebookOpenResult {
  ok: boolean;
  location?: "local" | "remote";
  path?: string;
  hash?: string;
  mtimeMs?: number;
  notebook?: NotebookDoc;
  error?: string;
}

export interface NotebookSaveResult {
  ok: boolean;
  conflict?: boolean;
  location?: "local" | "remote";
  path?: string;
  hash?: string;
  mtimeMs?: number;
  diskHash?: string;
  diskMtimeMs?: number;
  diskNotebook?: NotebookDoc;
  error?: string;
}

export interface ConsoleItem {
  id: string;
  runId: string;
  sessionName: string;
  origin: ExecutionOrigin;
  cellId?: string | null;
  label: string;
  code?: string;
  filePath?: string;
  startedAt: number;
  endedAt?: number;
  status: "running" | "ok" | "error";
  exitCode?: number;
  outputs: ExecOutputEntry[];
  outputNotebook?: string | null;
  savedImages: string[];
  error?: string;
}

export interface RunResult {
  ok: boolean;
  sessionName: string;
  runId: string;
  origin: ExecutionOrigin;
  cellId?: string | null;
  executionCount?: number;
  exitCode: number;
  durationMs: number;
  stdout: string;
  stderr: string;
  errors: ExecOutputEntry[];
  outputs?: ExecOutputEntry[];
  savedImages: string[];
  outputNotebook?: string | null;
  error?: string;
}

export interface AuthDiagnostics {
  provider: AuthProvider;
  ok: boolean;
  email?: string | null;
  audience?: string | null;
  expiresInMin?: number | null;
  scopes: string[];
  error?: string | null;
  lastAuthError?: string | null;
  fixHint?: string | null;
}

export interface SshDiagnostics {
  sshBin?: string | null;
  keys: string[];
  rsaOnly: boolean;
  usable: boolean;
  warning?: string | null;
  maxConcurrent: number;
}

export interface DiagnosticsSnapshot {
  ok: boolean;
  pythonVersion?: string;
  colabCliVersion?: string;
  jkcVersion?: string;
  config?: {
    authProvider: AuthProvider;
    publicApi: boolean;
    publicApiOverride: boolean | null;
    configPath: string;
    colabBin: string;
  };
  auth?: AuthDiagnostics;
  ssh?: SshDiagnostics;
  checkedAt?: number;
  error?: string;
}

export interface MonitorSettings {
  authProvider: AuthProvider;
  publicApi: boolean | null;
  probeIntervalSec: ProbeIntervalSec;
  preferSshProbe: boolean;
  defaultKeepAliveMode: KeepAliveMode;
  defaultKeepAliveIntervalMin: number;
  defaultKeepAliveMaxHours: number;
  lowCcuWarnThreshold: number;
  lowCcuAutoStopEnabled: boolean;
  lowCcuAutoStopThreshold: number;
  defaultWebUrl?: string;
  downloadDir?: string;
  queueBuilder?: {
    mode: QueueMode;
    pollIntervalSec?: number;
    maxWaitMin?: number;
    candidates: AcceleratorCandidate[];
  };
}

export interface WebWatchState {
  id: string;
  status: "idle" | "watching" | "adopted" | "expired" | "cancelled";
  active: boolean;
  startedAt?: number;
  expiresAt?: number;
  timeoutSec?: number;
  preferredName?: string | null;
  profileId?: string | null;
  profileName?: string | null;
  webUrl?: string;
  adoptedSession?: SessionInfo | null;
  error?: string | null;
  updatedAt?: number;
}

export interface AlertNotice {
  id: string;
  level: "info" | "warning" | "error";
  code: string;
  message: string;
  timestamp: number;
}

export type ServerEventType =
  | "overview_updated"
  | "session_updated"
  | "session_removed"
  | "session_renamed"
  | "usage_updated"
  | "probe_updated"
  | "keepalive_updated"
  | "queue_updated"
  | "job_updated"
  | "profile_updated"
  | "settings_updated"
  | "diagnostics_updated"
  | "web_watch_updated"
  | "console_item"
  | "console_output"
  | "alert";

export interface ServerEvent {
  seq: number;
  type: ServerEventType;
  timestamp: number;
  payload: unknown;
}

export interface PollResponse {
  cursor: number;
  epoch?: string;
  reset: boolean;
  events: ServerEvent[];
  serverTime: number;
}

export interface OverviewPayload {
  usage: UsageSnapshot;
  ccuHistory: CcuSample[];
  sessions: SessionInfo[];
  orphans: SessionInfo[];
  queues: QueueTask[];
  jobs: HeadlessJob[];
  pendingCleanupJobs: HeadlessJob[];
  profiles: SlideProfile[];
  settings: MonitorSettings;
  diagnostics: DiagnosticsSnapshot | null;
  alerts: AlertNotice[];
  webWatch?: WebWatchState | null;
  eventCursor?: number;
  eventEpoch?: string;
  refreshing?: boolean;
  serverTime: number;
}

export function normalizeCandidates(raw: unknown): AcceleratorCandidate[] {
  if (!Array.isArray(raw)) return [];
  const out: AcceleratorCandidate[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object") continue;
    const o = item as Record<string, unknown>;
    const highMem = o.highMem === true ? true : undefined;
    if (typeof o.gpu === "string" && o.gpu.trim()) {
      out.push(highMem ? { gpu: o.gpu.trim().toUpperCase(), highMem } : { gpu: o.gpu.trim().toUpperCase() });
    } else if (typeof o.tpu === "string" && o.tpu.trim()) {
      out.push(highMem ? { tpu: o.tpu.trim().toLowerCase(), highMem } : { tpu: o.tpu.trim().toLowerCase() });
    } else if (o.cpu === true) {
      out.push(highMem ? { cpu: true, highMem } : { cpu: true });
    }
  }
  return out;
}

export function formatCandidateLabel(c: AcceleratorCandidate): string {
  if (c.cpu || (!c.gpu && !c.tpu)) {
    return c.highMem ? "CPU-HM" : "CPU";
  }
  const base = (c.tpu || c.gpu || "CPU").toUpperCase();
  if (c.highMem && !HIGH_MEM_ONLY.has(base)) {
    return `${base}-HM`;
  }
  return base;
}

export function normalizeCcuHistory(samples: readonly CcuSample[], limit?: number): CcuSample[] {
  const byTs = new Map<number, CcuSample>();
  for (const s of samples) {
    if (
      !s ||
      typeof s.timestamp !== "number" ||
      !Number.isFinite(s.timestamp) ||
      typeof s.balance !== "number" ||
      !Number.isFinite(s.balance) ||
      typeof s.rateHourly !== "number" ||
      !Number.isFinite(s.rateHourly)
    ) {
      continue;
    }
    byTs.set(s.timestamp, s);
  }
  const sorted = Array.from(byTs.values()).sort((a, b) => a.timestamp - b.timestamp);
  return typeof limit === "number" && limit > 0 ? sorted.slice(-limit) : sorted;
}

export const MAX_STREAM_TEXT_CHARS = 256 * 1024;
const STREAM_HEAD_CHARS = 64 * 1024;
const STREAM_TAIL_CHARS = 192 * 1024;

export function collapseCarriageReturns(text: string): string {
  if (!text.includes("\r")) return text;
  const normalized = text.replace(/\r\n/g, "\n");
  if (!normalized.includes("\r")) return normalized;
  const lines = normalized.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (!line.includes("\r")) continue;
    const endsWithCr = line.endsWith("\r");
    const core = endsWithCr ? line.slice(0, -1) : line;
    const lastCr = core.lastIndexOf("\r");
    const collapsed = lastCr >= 0 ? core.slice(lastCr + 1) : core;
    lines[i] = endsWithCr ? `${collapsed}\r` : collapsed;
  }
  return lines.join("\n");
}

function capStreamText(text: string): string {
  if (text.length <= MAX_STREAM_TEXT_CHARS) return text;
  return `${text.slice(0, STREAM_HEAD_CHARS)}\n... [truncated ${text.length - STREAM_HEAD_CHARS - STREAM_TAIL_CHARS} chars] ...\n${text.slice(-STREAM_TAIL_CHARS)}`;
}

export function appendExecOutput(
  outputs: ExecOutputEntry[],
  entry: ExecOutputEntry,
): { merged: boolean; entry: ExecOutputEntry } {
  if (entry.type === "stream") {
    const ch = entry.name || "stdout";
    const chunkText = entry.text || "";
    const prev = outputs.length > 0 ? outputs[outputs.length - 1] : undefined;
    if (prev && prev.type === "stream" && (prev.name || "stdout") === ch) {
      const merged: ExecOutputEntry = {
        ...prev,
        text: capStreamText(collapseCarriageReturns((prev.text || "") + chunkText)),
      };
      outputs[outputs.length - 1] = merged;
      return { merged: true, entry: merged };
    }
    const created: ExecOutputEntry = {
      ...entry,
      name: ch,
      text: capStreamText(collapseCarriageReturns(chunkText)),
    };
    outputs.push(created);
    return { merged: false, entry: created };
  }
  const cloned: ExecOutputEntry = { ...entry };
  outputs.push(cloned);
  return { merged: false, entry: cloned };
}
