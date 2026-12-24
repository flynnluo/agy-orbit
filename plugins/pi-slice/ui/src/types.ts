export type ThinkingLevel =
  | "off"
  | "minimal"
  | "low"
  | "medium"
  | "high"
  | "xhigh"
  | "max";

export const THINKING_LEVELS: readonly ThinkingLevel[] = [
  "off",
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
] as const;

export type SessionMode = "readonly" | "write";

export type SessionStatus =
  | "starting"
  | "idle"
  | "running"
  | "compacting"
  | "awaiting_ui"
  | "closed"
  | "error";

export type MessageOrigin = "agent" | "sidebar" | "system";

export interface ModelInfo {
  provider: string;
  id: string;
  fullId: string;
  name?: string;
  context?: string;
  contextWindow?: number;
  maxOut?: string;
  thinking: boolean;
  images: boolean;
  availableThinkingLevels?: ThinkingLevel[];
}

export interface UsageTotals {
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
  totalTokens: number;
  costTotal: number;
}

export interface SessionStats extends UsageTotals {
  turnCount: number;
  toolCount: number;
  toolErrors: number;
  lastDurationMs?: number;
  lastOutputTokens?: number;
  lastDecodeMs?: number;
  lastE2eMs?: number;
  lastDecodeTps?: number;
  lastE2eTps?: number;
  avgDecodeTps?: number;
  liveDecodeTps?: number;
  lastTtftMs?: number;
}

export interface AssistantBlock {
  type: "text" | "thinking" | "toolCall";
  contentIndex: number;
  text?: string;
  thinking?: string;
  toolCallId?: string;
  toolName?: string;
  argsText?: string;
  args?: unknown;
}

export interface ToolItem {
  toolCallId: string;
  toolName: string;
  args?: unknown;
  status: "running" | "done" | "error";
  outputText: string;
  truncated?: boolean;
  durationMs?: number;
  startedAt: number;
  endedAt?: number;
}

export interface ImageAttachment {
  data: string;
  mimeType: string;
}

export interface ChatItem {
  id: string;
  kind:
    | "user"
    | "assistant"
    | "tool"
    | "compaction"
    | "retry"
    | "notice"
    | "error";
  timestamp: number;
  origin?: MessageOrigin;
  streaming?: boolean;
  text?: string;
  images?: ImageAttachment[];
  blocks?: AssistantBlock[];
  tool?: ToolItem;
  model?: string;
  thinkingLevel?: string;
  stopReason?: string;
  usage?: Partial<UsageTotals>;
  errorMessage?: string;
  meta?: Record<string, unknown>;
}

export interface PendingUiDialog {
  id: string;
  method: "select" | "confirm" | "input" | "editor";
  title: string;
  message?: string;
  options?: string[];
  placeholder?: string;
  prefill?: string;
  timeout?: number;
  createdAt: number;
}

export interface NotificationEntry {
  id: string;
  message: string;
  notifyType: "info" | "warning" | "error";
  timestamp: number;
}

export interface WidgetEntry {
  key: string;
  lines: string[];
  placement: "aboveEditor" | "belowEditor";
}

export interface QueueState {
  steering: string[];
  followUp: string[];
}

export interface InterventionRecord {
  type:
    | "steer"
    | "follow_up"
    | "abort"
    | "clear_queue"
    | "set_model"
    | "set_thinking"
    | "dialog_auto_cancelled";
  timestamp: number;
  detail: string;
}

export interface ActiveRunSummary {
  runId: string;
  origin: "agent" | "sidebar";
  startedAt: number;
  promptPreview: string;
  interventionsCount: number;
}

export interface TouchedFile {
  path: string;
  action: "created" | "modified";
  toolName: string;
  timestamp: number;
  count: number;
}

export interface SessionSummary {
  sessionKey: string;
  sessionId: string;
  sessionFile?: string;
  sessionName?: string;
  title: string;
  cwd: string;
  mode?: SessionMode;
  model?: string;
  thinkingLevel?: string;
  status: SessionStatus;
  source: "agent" | "sidebar" | "resumed";
  createdAt: number;
  lastActivityAt: number;
  messageCount: number;
  pendingUiCount: number;
  autoCancelledDialogs: number;
  warnings?: string[];
  contextTokens: number;
  contextWindow?: number;
  droppedItemsCount: number;
  isBashRunning?: boolean;
  touchedFilesCount: number;
  interventionsCount: number;
  queue: QueueState;
  stats: SessionStats;
  activeRun?: ActiveRunSummary;
  lastError?: string;
}

export interface SessionDetail extends SessionSummary {
  items: ChatItem[];
  pendingDialogs: PendingUiDialog[];
  notifications: NotificationEntry[];
  statuses: Record<string, string>;
  widgets: WidgetEntry[];
  touchedFiles: TouchedFile[];
  interventions: InterventionRecord[];
  availableModels: ModelInfo[];
  availableThinkingLevels: ThinkingLevel[];
}

export interface HistoricalSessionInfo {
  filePath: string;
  sessionId: string;
  cwd: string;
  timestamp: number;
  mtimeMs: number;
  size: number;
  sessionName?: string;
  title: string;
  model?: string;
  thinkingLevel?: string;
  messageCount: number;
  activeSessionKey?: string;
}

export type ServerEventType =
  | "session_added"
  | "session_updated"
  | "session_removed"
  | "item_upsert"
  | "item_delta"
  | "tool_update"
  | "ui_request"
  | "ui_resolved"
  | "notify"
  | "status_bar"
  | "widget"
  | "editor_text"
  | "queue_update"
  | "files_updated"
  | "interventions_updated"
  | "session_reset"
  | "run_settled"
  | "models_updated";

export interface ServerEvent {
  seq: number;
  type: ServerEventType;
  sessionKey: string;
  timestamp: number;
  payload: unknown;
}

export interface PollResponse {
  cursor: number;
  reset: boolean;
  events: ServerEvent[];
  sessions?: SessionSummary[];
  sessionsSeq: number;
  serverTime: number;
}

export interface DraftState {
  text: string;
  images: ImageAttachment[];
}

export interface HistoricalPreviewState {
  filePath: string;
  title: string;
  cwd: string;
  model?: string;
  thinkingLevel?: string;
  items: ChatItem[];
  stats: SessionStats;
}

export interface AlertBannerState {
  message: string;
  tone: "warning" | "error";
  sessionKey: string;
}
