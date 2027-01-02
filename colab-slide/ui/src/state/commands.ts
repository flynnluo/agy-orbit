import { openLink } from "../bridge";
import { fmtCountdown } from "../format";
import type { ConsoleItem, KeepAliveMode } from "../types";
import { buildHandoffSummary, runComposerCommand, saveNotebook } from "./notebook";
import { clearConsole, loadFiles, loadOverview } from "./overview";
import {
  callUiAction,
  consoleItemsSig,
  filesBySessionSig,
  overviewSig,
  showShortcutsSig,
  showToast,
} from "./signals";

export interface SlashCommandDef {
  cmd: string;
  args?: string;
  desc: string;
  group: "Runtime" | "Files" | "Control" | "AGY";
  requiresArgs?: boolean;
  requiresSession?: boolean;
  instantRun?: boolean;
}

export const SLASH_COMMANDS: ReadonlyArray<SlashCommandDef> = [
  { cmd: "/status", desc: "Refresh CCU, rate, runtime & orphan summary", group: "Runtime", instantRun: true },
  { cmd: "/gpu", desc: "Run nvidia-smi on active runtime", group: "Runtime", requiresSession: true, instantRun: true },
  { cmd: "/pip", args: "<pkg...>", desc: "Install packages with pip install -q", group: "Runtime", requiresArgs: true, requiresSession: true },
  { cmd: "/probe", desc: "Sample GPU / VRAM / RAM / Disk telemetry", group: "Runtime", requiresSession: true, instantRun: true },
  { cmd: "/ls", args: "[path]", desc: "List remote directory and open Files tab", group: "Files", requiresSession: true },
  { cmd: "/upload", args: "<local> [remote]", desc: "Upload local file to runtime", group: "Files", requiresArgs: true, requiresSession: true },
  { cmd: "/download", args: "<remote> [local]", desc: "Download remote file to download folder", group: "Files", requiresArgs: true, requiresSession: true },
  { cmd: "/save", desc: "Save currently bound .ipynb notebook", group: "Files", requiresSession: true, instantRun: true },
  { cmd: "/awake", args: "[on|off|kernel|ssh] [min]", desc: "Configure Keep-Alive for runtime", group: "Control", requiresSession: true },
  { cmd: "/web", desc: "Open active runtime in Colab Web", group: "Control", requiresSession: true, instantRun: true },
  { cmd: "/watch", args: "[name]", desc: "Watch 3 min for Colab Web runtime to adopt", group: "Control" },
  { cmd: "/adopt", args: "<endpoint> [name]", desc: "Adopt unassigned browser runtime", group: "Control", requiresArgs: true },
  { cmd: "/rename", args: "<new-name>", desc: "Rename active runtime session", group: "Control", requiresArgs: true, requiresSession: true },
  { cmd: "/restart", desc: "Restart active Jupyter kernel", group: "Control", requiresSession: true },
  { cmd: "/interrupt", desc: "Interrupt currently running execution", group: "Control", requiresSession: true },
  { cmd: "/stop", args: "--yes", desc: "Terminate active runtime (--yes required)", group: "Control", requiresArgs: true, requiresSession: true },
  { cmd: "/clear", desc: "Clear Log entries for this session", group: "Control", requiresSession: true, instantRun: true },
  { cmd: "/agy", args: "[note]", desc: "Send latest status & output to AGY chat", group: "AGY", requiresSession: true },
  { cmd: "/agy-new", args: "[note]", desc: "Start a new AGY chat with status", group: "AGY", requiresSession: true },
  { cmd: "/ctx", args: "[clear|note]", desc: "Attach or clear Colab context in AGY", group: "AGY", requiresSession: true },
  { cmd: "/keys", desc: "Show keyboard shortcuts reference", group: "Control", instantRun: true },
  { cmd: "/help", desc: "Show all slash commands in Log", group: "Control", instantRun: true },
];

const HISTORY_KEY = "cs-composer-history-v1";
const HISTORY_MAX = 50;

export function loadComposerHistory(): string[] {
  try {
    const raw = window.localStorage.getItem(HISTORY_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string").slice(-HISTORY_MAX) : [];
  } catch {
    return [];
  }
}

export function pushComposerHistory(cmd: string): string[] {
  const clean = cmd.trim();
  const prev = loadComposerHistory().filter((x) => x !== clean);
  const next = clean ? [...prev, clean].slice(-HISTORY_MAX) : prev;
  try {
    window.localStorage.setItem(HISTORY_KEY, JSON.stringify(next));
  } catch {
    // ignore storage quota / privacy mode errors
  }
  return next;
}

export function appendLocalLog(
  sessionName: string,
  label: string,
  text: string,
  status: "ok" | "error" = "ok",
  code?: string,
): void {
  const now = Date.now();
  const id = `local-${now}-${Math.random().toString(36).slice(2, 6)}`;
  const entry: ConsoleItem = {
    id,
    runId: id,
    sessionName,
    origin: "sidebar",
    label,
    code,
    startedAt: now,
    endedAt: now,
    status,
    outputs: [
      status === "error"
        ? { type: "error", ename: "Command", evalue: text, traceback: [text] }
        : { type: "stream", name: "stdout", text },
    ],
    savedImages: [],
    error: status === "error" ? text : undefined,
  };
  const cur = consoleItemsSig.value[sessionName] || [];
  consoleItemsSig.value = {
    ...consoleItemsSig.value,
    [sessionName]: [...cur, entry].slice(-120),
  };
}

function splitArgs(raw: string): string[] {
  const out: string[] = [];
  const re = /"([^"]*)"|'([^']*)'|(\S+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(raw)) !== null) {
    out.push(m[1] ?? m[2] ?? m[3]);
  }
  return out;
}

function formatHelpText(): string {
  const groups: SlashCommandDef["group"][] = ["Runtime", "Files", "Control", "AGY"];
  const lines: string[] = ["Available commands (Python / !shell / %%bash also run directly):"];
  for (const g of groups) {
    lines.push("", `[${g}]`);
    for (const c of SLASH_COMMANDS.filter((x) => x.group === g)) {
      const sig = `${c.cmd}${c.args ? ` ${c.args}` : ""}`.padEnd(30);
      lines.push(`  ${sig} ${c.desc}`);
    }
  }
  return lines.join("\n");
}

function formatStatusSummary(sessionName: string | null): string {
  const ov = overviewSig.value;
  if (!ov) return "Overview unavailable.";
  const lines: string[] = [];
  if (ov.usage.ok) {
    const est = ov.usage.estimatedHours != null ? `${ov.usage.estimatedHours.toFixed(1)}h` : "∞";
    lines.push(`CCU: ${ov.usage.balance?.toFixed(2)}  |  Rate: ${(ov.usage.rateHourly || 0).toFixed(2)}/h  |  Runway: ${est}`);
  } else {
    lines.push(`CCU: unavailable (${ov.usage.error || "auth error"})`);
  }
  const sessions = ov.sessions || [];
  lines.push(`Sessions (${sessions.length}):`);
  for (const s of sessions) {
    const mark = s.name === sessionName ? "*" : " ";
    const ka = s.keepAlive?.enabled ? `awake ${s.keepAlive.mode}/${s.keepAlive.intervalMin}m` : "awake off";
    lines.push(`  ${mark} ${s.name}  ${s.hardwareLabel} (${s.shapeLabel})  ${s.status}  ${ka}`);
  }
  if (ov.orphans?.length) {
    lines.push(`Orphans (${ov.orphans.length}):`);
    for (const o of ov.orphans) {
      lines.push(`    ${o.hardwareLabel}  ${o.endpoint}`);
    }
  }
  if (ov.webWatch?.active) {
    lines.push(`Web Watch: active${ov.webWatch.expiresAt ? ` (${fmtCountdown(ov.webWatch.expiresAt, Date.now())} left)` : ""}`);
  }
  return lines.join("\n");
}

function formatProbeSummary(res: Record<string, unknown>, sessionName: string): string {
  const m = (res.metrics || {}) as {
    gpu?: { name: string; vramUsedMb: number; vramTotalMb: number; utilPct: number; tempC: number };
    tpu?: { name: string; devices: number };
    ram?: { usedMb: number; totalMb: number };
    cpu?: { cores?: number };
    disk?: { path: string; usedGb: number; totalGb: number; freeGb: number };
    loadAvg?: number[];
    driveMounted?: boolean;
    pythonVersion?: string;
  };
  const lines = [`Probe (${sessionName} · ${String(res.source || "unknown").toUpperCase()})`];
  if (m.gpu) {
    lines.push(`  GPU   ${m.gpu.name} · ${(m.gpu.vramUsedMb / 1024).toFixed(1)}/${(m.gpu.vramTotalMb / 1024).toFixed(1)} GB · ${Math.round(m.gpu.utilPct)}% · ${Math.round(m.gpu.tempC)}°C`);
  } else if (m.tpu) {
    lines.push(`  TPU   ${m.tpu.name} (${m.tpu.devices} dev)`);
  }
  if (m.ram) {
    lines.push(`  RAM   ${(m.ram.usedMb / 1024).toFixed(1)}/${(m.ram.totalMb / 1024).toFixed(1)} GB${m.cpu?.cores ? ` · ${m.cpu.cores} vCPU` : ""}`);
  }
  if (m.disk) {
    lines.push(`  Disk  ${m.disk.usedGb.toFixed(1)}/${m.disk.totalGb.toFixed(1)} GB (${m.disk.freeGb.toFixed(1)} GB free) ${m.disk.path}`);
  }
  if (m.loadAvg) lines.push(`  Load  ${m.loadAvg.map((v) => v.toFixed(2)).join(" / ")}`);
  lines.push(`  Drive ${m.driveMounted ? "mounted" : "not mounted"} · Python ${m.pythonVersion || "—"}`);
  if (res.sshWarning) lines.push(`  Note  ${String(res.sshWarning)}`);
  return lines.join("\n");
}

export async function executeEmptyComposerCommand(raw: string): Promise<string | null> {
  const text = raw.trim();
  if (!text) return null;
  if (!text.startsWith("/")) return "Connect a runtime first, or run /watch · /adopt · /status · /help.";
  const [cmdRaw, ...rest] = splitArgs(text);
  const cmd = cmdRaw.toLowerCase();
  if (cmd === "/watch") {
    const name = rest[0]?.trim();
    await callUiAction("web_watch_start", { ...(name ? { name } : {}), timeoutSec: 180 });
    return `Watching Colab Web${name ? ` for '${name}'` : ""} (3 min)…`;
  }
  if (cmd === "/adopt") {
    const endpoint = rest[0]?.trim();
    if (!endpoint) return "Usage: /adopt <endpoint> [name]";
    const name = rest[1]?.trim();
    await callUiAction("adopt_orphan", { endpoint, ...(name ? { name } : {}) });
    return `Adopted ${endpoint}.`;
  }
  if (cmd === "/status") {
    await loadOverview(true, false);
    return formatStatusSummary(null);
  }
  if (cmd === "/keys") {
    showShortcutsSig.value = true;
    return null;
  }
  if (cmd === "/help") {
    return formatHelpText();
  }
  return `No active runtime — try /watch [name], /adopt <endpoint>, /status, or /help.`;
}

export async function executeComposer(
  sessionName: string,
  raw: string,
): Promise<{ switchTab?: "notebook" | "files" | "log" }> {
  const text = raw.trim();
  if (!text) return {};
  if (!text.startsWith("/")) {
    await runComposerCommand(sessionName, text);
    return { switchTab: "log" };
  }

  const parts = splitArgs(text);
  const cmd = (parts[0] || "").toLowerCase();
  const args = parts.slice(1);
  const restRaw = text.slice(parts[0].length).trim();

  if (cmd === "/help") {
    appendLocalLog(sessionName, "/help", formatHelpText(), "ok", text);
    return { switchTab: "log" };
  }

  if (cmd === "/status") {
    await loadOverview(true, false);
    appendLocalLog(sessionName, "/status", formatStatusSummary(sessionName), "ok", text);
    return { switchTab: "log" };
  }

  if (cmd === "/gpu") {
    await callUiAction("execute", { sessionName, code: "!nvidia-smi" });
    return { switchTab: "log" };
  }

  if (cmd === "/pip") {
    if (!restRaw) {
      appendLocalLog(sessionName, "/pip", "Usage: /pip <package...>", "error", text);
      return { switchTab: "log" };
    }
    await callUiAction("execute", { sessionName, code: `!pip install -q ${restRaw}` });
    return { switchTab: "log" };
  }

  if (cmd === "/probe") {
    const res = await callUiAction<Record<string, unknown>>("probe_now", { sessionName });
    if (res.ok === false) {
      appendLocalLog(sessionName, "/probe", String(res.error || "Probe failed."), "error", text);
    } else {
      appendLocalLog(sessionName, "/probe", formatProbeSummary(res, sessionName), "ok", text);
    }
    return { switchTab: "log" };
  }

  if (cmd === "/ls") {
    const curPath = filesBySessionSig.value[sessionName]?.path || "content";
    const target = (args[0] || curPath).replace(/^\/+/, "") || "content";
    await loadFiles(sessionName, target);
    const items = filesBySessionSig.value[sessionName]?.items || [];
    const preview = items.slice(0, 30).map((it) => `${it.type === "directory" ? "d" : "-"}  ${it.name}`).join("\n");
    appendLocalLog(sessionName, `/ls /${target}`, items.length ? preview : "(empty directory)", "ok", text);
    return { switchTab: "files" };
  }

  if (cmd === "/upload") {
    if (!args[0]) {
      appendLocalLog(sessionName, "/upload", "Usage: /upload <localPath> [remotePath]", "error", text);
      return { switchTab: "log" };
    }
    const localPath = args[0];
    const base = localPath.split(/[\\/]/).filter(Boolean).pop() || "upload";
    const curDir = (filesBySessionSig.value[sessionName]?.path || "content").replace(/^\/+|\/+$/g, "") || "content";
    const remotePath = (args[1] || `${curDir}/${base}`).replace(/^\/+/, "");
    await callUiAction("files_op", { sessionName, fileAction: "upload", localPath, remotePath });
    appendLocalLog(sessionName, "/upload", `Uploaded ${localPath} -> /${remotePath}`, "ok", text);
    void loadFiles(sessionName, curDir);
    return { switchTab: "log" };
  }

  if (cmd === "/download") {
    if (!args[0]) {
      appendLocalLog(sessionName, "/download", "Usage: /download <remotePath> [localPath]", "error", text);
      return { switchTab: "log" };
    }
    const remotePath = args[0].replace(/^\/+/, "");
    const base = remotePath.split("/").filter(Boolean).pop() || "artifact";
    const dlDir = (overviewSig.value?.settings.downloadDir || "~/Downloads").replace(/\/+$/, "");
    const localPath = args[1] || `${dlDir}/${base}`;
    const res = await callUiAction<{ localPath: string }>("files_op", {
      sessionName,
      fileAction: "download",
      remotePath,
      localPath,
    });
    appendLocalLog(sessionName, "/download", `Downloaded /${remotePath} -> ${res.localPath}`, "ok", text);
    return { switchTab: "log" };
  }

  if (cmd === "/save") {
    const ok = await saveNotebook(sessionName);
    appendLocalLog(sessionName, "/save", ok ? "Notebook saved." : "Save failed or no bound path.", ok ? "ok" : "error", text);
    return {};
  }

  if (cmd === "/awake") {
    const sess = overviewSig.value?.sessions.find((s) => s.name === sessionName);
    const curKa = sess?.keepAlive;
    let enabled = Boolean(curKa?.enabled);
    let mode: KeepAliveMode = curKa?.mode || overviewSig.value?.settings.defaultKeepAliveMode || "kernel";
    let intervalMin = curKa?.intervalMin || overviewSig.value?.settings.defaultKeepAliveIntervalMin || 10;
    if (args.length === 0) {
      enabled = !enabled;
    } else {
      for (const a of args) {
        const low = a.toLowerCase();
        if (low === "on") enabled = true;
        else if (low === "off") enabled = false;
        else if (low === "kernel" || low === "ssh") {
          mode = low;
          enabled = true;
        } else if (/^\d+m?$/.test(low)) {
          intervalMin = Math.min(30, Math.max(2, parseInt(low, 10)));
        }
      }
    }
    await callUiAction("keepalive_update", {
      sessionName,
      enabled,
      mode,
      intervalMin,
      maxHours: curKa?.maxHours ?? overviewSig.value?.settings.defaultKeepAliveMaxHours ?? 4,
      stopOnExpire: Boolean(curKa?.stopOnExpire),
    });
    const msg = enabled ? `Awake ON (${mode} · every ${intervalMin}m)` : "Awake OFF";
    showToast(msg, "ok");
    appendLocalLog(sessionName, "/awake", msg, "ok", text);
    return {};
  }

  if (cmd === "/web") {
    const sess = overviewSig.value?.sessions.find((s) => s.name === sessionName);
    if (sess?.webUrl) {
      await openLink(sess.webUrl);
      showToast("Opened Colab Web.", "ok");
    } else {
      const res = await callUiAction<{ url: string }>("get_url", { sessionName });
      if (res.url) await openLink(res.url);
    }
    return {};
  }

  if (cmd === "/watch") {
    const name = args[0]?.trim();
    await callUiAction("web_watch_start", { ...(name ? { name } : {}), timeoutSec: 180 });
    const msg = `Watching Colab Web${name ? ` for '${name}'` : ""} (3 min)…`;
    showToast(msg, "info");
    appendLocalLog(sessionName, "/watch", msg, "ok", text);
    return { switchTab: "log" };
  }

  if (cmd === "/adopt") {
    if (!args[0]) {
      appendLocalLog(sessionName, "/adopt", "Usage: /adopt <endpoint> [name]", "error", text);
      return { switchTab: "log" };
    }
    await callUiAction("adopt_orphan", { endpoint: args[0], ...(args[1] ? { name: args[1] } : {}) });
    appendLocalLog(sessionName, "/adopt", `Adopted ${args[0]}.`, "ok", text);
    return { switchTab: "log" };
  }

  if (cmd === "/rename") {
    if (!args[0]) {
      appendLocalLog(sessionName, "/rename", "Usage: /rename <new-name>", "error", text);
      return { switchTab: "log" };
    }
    await callUiAction("rename_session", { oldName: sessionName, newName: args[0] });
    showToast(`Renamed to '${args[0]}'.`, "ok");
    return {};
  }

  if (cmd === "/restart") {
    await callUiAction("restart_kernel", { sessionName });
    appendLocalLog(sessionName, "/restart", "Kernel restarted.", "ok", text);
    showToast("Kernel restarted.", "ok");
    return { switchTab: "log" };
  }

  if (cmd === "/interrupt") {
    await callUiAction("interrupt", { sessionName });
    appendLocalLog(sessionName, "/interrupt", "Interrupt signal sent.", "ok", text);
    showToast("Interrupt sent.", "warn");
    return { switchTab: "log" };
  }

  if (cmd === "/stop") {
    if (args[0] !== "--yes") {
      appendLocalLog(
        sessionName,
        "/stop",
        `Safety guard: run '/stop --yes' to terminate '${sessionName}'.`,
        "error",
        text,
      );
      showToast("Add --yes to confirm /stop.", "warn");
      return { switchTab: "log" };
    }
    await callUiAction("stop", { sessionName });
    showToast(`Stopping '${sessionName}'…`, "warn");
    return {};
  }

  if (cmd === "/keys") {
    showShortcutsSig.value = true;
    return {};
  }

  if (cmd === "/clear") {
    await clearConsole(sessionName);
    showToast("Log cleared.", "ok");
    return {};
  }

  if (/^\/(agy|send|agy-new|ctx|attach)$/i.test(cmd)) {
    await runComposerCommand(sessionName, text);
    return {};
  }

  appendLocalLog(
    sessionName,
    cmd,
    `Unknown command '${cmd}'. Try /help or click >_ for the command palette.`,
    "error",
    text,
  );
  return { switchTab: "log" };
}
